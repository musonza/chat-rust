//! The names of the package's tables, the database connection they are on,
//! and raw SQL that uses them. Every query of the package gets both from here.
//!
//! Both are fixed when the crate compiles, because the framework's
//! `#[model]` takes them as literals. `build.rs` reads `CHAT_TABLE_PREFIX`
//! and `CHAT_DATABASE_CONNECTION` and generates `with_table!`, which calls
//! another macro with the options to write into `#[model]`.
//!
//! `clippy.toml` refuses the framework's own `db::table`, `db::transaction`
//! and so on, which would use the app's default connection.

use std::borrow::Cow;

use laravel::db::schema::ColumnDefinition;
use laravel::db::{self, AssertSqlSafe, Connection, Driver, Query, Transaction, Value};

/// The full name of a table or index, such as `prefixed!("messages")`.
macro_rules! prefixed {
    ($name:literal) => {
        concat!(env!("MUSONZA_CHAT_TABLE_PREFIX"), $name)
    };
}

/// What the name of every table and index of the package starts with:
/// `chat_`, unless `CHAT_TABLE_PREFIX` was set when the app was built. Use it
/// for SQL of your own that reads the package's tables.
///
/// It is part of the compiled app, so set `CHAT_TABLE_PREFIX` where Cargo
/// sees it, such as `[env]` in `.cargo/config.toml`, and before the first
/// migration.
pub const TABLE_PREFIX: &str = env!("MUSONZA_CHAT_TABLE_PREFIX");

/// The database connection the package's tables are on, or `None` for the
/// app's default one. It is `CHAT_DATABASE_CONNECTION` as it was when the app
/// was built, and set in the same way as [`TABLE_PREFIX`].
pub const DATABASE_CONNECTION: Option<&str> = {
    let name = env!("MUSONZA_CHAT_CONNECTION");

    if name.is_empty() { None } else { Some(name) }
};

/// The connection the package's tables are on.
#[track_caller]
#[expect(clippy::disallowed_methods, reason = "the one place that chooses")]
pub(crate) fn connection() -> laravel::Result<Connection> {
    match DATABASE_CONNECTION {
        Some(name) => db::connection(name),
        None => db::default_connection(),
    }
}

/// `db::table`, on the package's connection. Takes a `prefixed!` name.
#[expect(clippy::disallowed_methods, reason = "the one place that chooses")]
pub(crate) fn table(name: &'static str) -> db::Builder {
    let query = db::table(name);

    match DATABASE_CONNECTION {
        Some(connection) => query.connection(connection),
        None => query,
    }
}

/// `db::transaction`, on the package's connection.
pub(crate) async fn transaction<T>(
    callback: impl AsyncFnOnce(&mut Transaction<'_>) -> laravel::Result<T>,
) -> laravel::Result<T> {
    connection()?.transaction(callback).await
}

/// Runs a migration of the package. `tx` is the framework's transaction, on
/// the connection being migrated. The tables may belong on another one, and
/// then the migration runs there and is recorded there too, in a table of the
/// package's own. So `migrate:fresh`, which empties only the app's database,
/// or a second app on the same chat database doesn't run it again.
#[expect(clippy::disallowed_methods, reason = "compares the two connections")]
pub(crate) async fn migrate(
    tx: &mut Transaction<'_>,
    file: &str,
    migration: impl AsyncFnOnce(&mut Transaction<'_>) -> laravel::Result<()>,
) -> laravel::Result<()> {
    let connection = connection()?;
    if connection.name() == db::default_connection()?.name() {
        return migration(tx).await;
    }

    let record = prefixed!("migrations");
    if !connection.schema().has_table(record).await? {
        connection
            .schema()
            .create(record, |table| {
                table.id();
                table.string("migration").unique();
            })
            .await?;
    }

    let name = std::path::Path::new(file)
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or(file)
        .to_owned();
    connection
        .transaction(async |tx| {
            let ran = table(record)
                .filter(db::col("migration").eq(name.as_str()))
                .exists()
                .await?;
            if ran {
                return Ok(());
            }

            migration(tx).await?;
            Sql::new("INSERT INTO chat_migrations (migration) VALUES ({name})")
                .bind("name", name.as_str())
                .query()?
                .insert()
                .await?;

            Ok(())
        })
        .await
}

/// Makes a text column compare exactly, for ids and other text where `a`,
/// `A` and `á` are different. PostgreSQL and SQLite always do, but MySQL and
/// MariaDB go by the database's collation, which usually takes those three
/// as equal, and MariaDB's may take any two emoji as equal.
pub(crate) fn exact(column: &mut ColumnDefinition, driver: Driver) {
    if matches!(driver, Driver::MySql | Driver::MariaDb) {
        column.collation("utf8mb4_bin");
    }
}

/// The prefix the package's SQL is written with.
const DEFAULT_PREFIX: &str = "chat_";

include!(concat!(env!("OUT_DIR"), "/with_table.rs"));

pub(crate) use {prefixed, with_table};

/// Replaces the default prefix in `sql`, wherever a name starts with it.
pub(crate) fn with_prefix(sql: &str) -> Cow<'_, str> {
    replace_prefix(sql, TABLE_PREFIX)
}

fn replace_prefix<'a>(sql: &'a str, prefix: &str) -> Cow<'a, str> {
    if prefix == DEFAULT_PREFIX {
        return Cow::Borrowed(sql);
    }

    let mut replaced = String::with_capacity(sql.len());
    let mut in_name = false;
    let mut rest = sql;
    while let Some(c) = rest.chars().next() {
        if !in_name && let Some(after) = rest.strip_prefix(DEFAULT_PREFIX) {
            replaced.push_str(prefix);
            rest = after;
            in_name = true;
            continue;
        }
        in_name = c.is_ascii_alphanumeric() || c == '_';
        replaced.push(c);
        rest = &rest[c.len_utf8()..];
    }

    Cow::Owned(replaced)
}

/// Raw SQL on the package's tables, for queries the builder can't express.
/// Write the tables with their default names, such as `chat_messages`, and
/// values as in `db::query!`: `{name}`, or `{...name}` for a list. Give each
/// a value with [`bind`](Self::bind) or [`bind_list`](Self::bind_list).
///
/// `db::query!` itself takes only a literal, which can't hold a table name
/// that depends on the prefix.
pub(crate) struct Sql<'a> {
    template: &'static str,
    values: Vec<(&'static str, Vec<Value<'a>>)>,
}

impl<'a> Sql<'a> {
    pub(crate) fn new(template: &'static str) -> Self {
        Self {
            template,
            values: Vec::new(),
        }
    }

    /// Sets the value of `{name}`, however often the SQL uses it.
    pub(crate) fn bind(self, name: &'static str, value: impl Into<Value<'a>>) -> Self {
        self.bind_list(name, [value])
    }

    /// Sets the values of `{...name}`. An empty list isn't valid SQL.
    pub(crate) fn bind_list<T: Into<Value<'a>>>(
        mut self,
        name: &'static str,
        values: impl IntoIterator<Item = T>,
    ) -> Self {
        let values = values.into_iter().map(Into::into).collect();
        self.values.push((name, values));
        self
    }

    /// The query, on the package's connection.
    #[track_caller]
    pub(crate) fn query(self) -> laravel::Result<Query<'static>> {
        Self::union_all([self])
    }

    /// One query for the rows of all of these, on the package's connection.
    #[track_caller]
    pub(crate) fn union_all(
        selects: impl IntoIterator<Item = Self>,
    ) -> laravel::Result<Query<'static>> {
        let connection = connection()?;
        let numbered = connection.driver() == Driver::Postgres;
        let (sql, values) = Self::compile_all(selects, numbered)?;

        Ok(values
            .into_iter()
            .fold(connection.query(AssertSqlSafe(sql)), Query::bind))
    }

    /// The SQL with a placeholder for each value, and the values in order.
    fn compile_all(
        selects: impl IntoIterator<Item = Self>,
        numbered: bool,
    ) -> laravel::Result<(String, Vec<Value<'a>>)> {
        let mut sql = String::new();
        let mut bound = Vec::new();

        for select in selects {
            if !sql.is_empty() {
                sql.push_str(" UNION ALL ");
            }
            select.compile(numbered, &mut sql, &mut bound)?;
        }

        Ok((sql, bound))
    }

    fn compile(
        &self,
        numbered: bool,
        sql: &mut String,
        bound: &mut Vec<Value<'a>>,
    ) -> laravel::Result<()> {
        let template = with_prefix(self.template);
        let mut rest = &*template;

        while let Some((before, after)) = rest.split_once('{') {
            let (hole, after) = after
                .split_once('}')
                .ok_or_else(|| laravel::abort_with(500, "unclosed `{` in the chat SQL"))?;
            let name = hole.strip_prefix("...").unwrap_or(hole);
            let values = self
                .values
                .iter()
                .find_map(|(given, values)| (*given == name).then_some(values))
                .filter(|values| !values.is_empty())
                .ok_or_else(|| {
                    laravel::abort_with(500, format!("no value for `{name}` in the chat SQL"))
                })?;

            sql.push_str(before);
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    sql.push_str(", ");
                }
                bound.push(value.clone());
                if numbered {
                    sql.push_str(&format!("${}", bound.len()));
                } else {
                    sql.push('?');
                }
            }
            rest = after;
        }
        sql.push_str(rest);

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_that_start_with_the_default_prefix_change() {
        let sql = "SELECT chat_messages.id, my_chat_id FROM chat_messages m, (chat_mentions)";

        assert_eq!(
            replace_prefix(sql, "help_"),
            "SELECT help_messages.id, my_chat_id FROM help_messages m, (help_mentions)"
        );
        assert_eq!(replace_prefix(sql, "chat_"), sql);
        // A prefix that holds the default one isn't replaced again.
        assert_eq!(
            replace_prefix("chat_messages", "my_chat_"),
            "my_chat_messages"
        );
    }

    #[test]
    fn values_become_placeholders_in_order() {
        let sql = || {
            Sql::new("a = {id} AND b IN ({...ids}) AND c = {id}")
                .bind("id", 7_i64)
                .bind_list("ids", [1_i64, 2])
        };

        let (numbered, values) = Sql::compile_all([sql()], true).unwrap();
        assert_eq!(numbered, "a = $1 AND b IN ($2, $3) AND c = $4");
        assert_eq!(values.len(), 4);

        let (plain, _) = Sql::compile_all([sql()], false).unwrap();
        assert_eq!(plain, "a = ? AND b IN (?, ?) AND c = ?");
    }

    #[test]
    fn a_union_keeps_counting_its_placeholders() {
        let select = |id: i64| Sql::new("SELECT {id}").bind("id", id);

        let (sql, values) = Sql::compile_all([select(1), select(2)], true).unwrap();
        assert_eq!(sql, "SELECT $1 UNION ALL SELECT $2");
        assert_eq!(values.len(), 2);
    }

    #[test]
    fn missing_values_and_empty_lists_are_errors() {
        assert!(Sql::compile_all([Sql::new("a = {id}")], true).is_err());
        let empty = Sql::new("a IN ({...ids})").bind_list("ids", Vec::<i64>::new());
        assert!(Sql::compile_all([empty], true).is_err());
    }
}
