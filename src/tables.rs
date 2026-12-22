//! The names of the package's tables, and raw SQL that uses them.
//!
//! Table names are fixed when the crate compiles, because the framework's
//! `#[model]` takes them as literals. `build.rs` reads `CHAT_TABLE_PREFIX`
//! and generates `with_table_name!`, which calls another macro with the full
//! name of a table, for that macro to write into `#[model]`.

use std::borrow::Cow;

use laravel::db::{self, AssertSqlSafe, Driver, Query, Value};

/// What the name of every table and index of the package starts with:
/// `chat_`, unless `CHAT_TABLE_PREFIX` was set when the app was built. Use it
/// for SQL of your own that reads the package's tables.
///
/// It is part of the compiled app, so set `CHAT_TABLE_PREFIX` where Cargo
/// sees it, such as `[env]` in `.cargo/config.toml`, and before the first
/// migration.
pub const TABLE_PREFIX: &str = env!("MUSONZA_CHAT_TABLE_PREFIX");

/// The prefix the package's SQL is written with.
const DEFAULT_PREFIX: &str = "chat_";

include!(concat!(env!("OUT_DIR"), "/table_names.rs"));

/// The full name of a table or index, such as `prefixed!("messages")`.
macro_rules! prefixed {
    ($name:literal) => {
        concat!(env!("MUSONZA_CHAT_TABLE_PREFIX"), $name)
    };
}

pub(crate) use {prefixed, with_table_name};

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

    /// The query, on the default connection.
    #[track_caller]
    pub(crate) fn query(self) -> laravel::Result<Query<'static>> {
        let connection = db::default_connection()?;
        let numbered = connection.driver() == Driver::Postgres;
        let (sql, values) = self.compile(numbered)?;

        Ok(values
            .into_iter()
            .fold(connection.query(AssertSqlSafe(sql)), Query::bind))
    }

    /// The SQL with a placeholder for each value, and the values in order.
    fn compile(&self, numbered: bool) -> laravel::Result<(String, Vec<Value<'a>>)> {
        let template = with_prefix(self.template);
        let mut sql = String::with_capacity(template.len());
        let mut bound = Vec::new();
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

        Ok((sql, bound))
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
        let sql = Sql::new("a = {id} AND b IN ({...ids}) AND c = {id}")
            .bind("id", 7_i64)
            .bind_list("ids", [1_i64, 2]);

        let (numbered, values) = sql.compile(true).unwrap();
        assert_eq!(numbered, "a = $1 AND b IN ($2, $3) AND c = $4");
        assert_eq!(values.len(), 4);

        let (plain, _) = sql.compile(false).unwrap();
        assert_eq!(plain, "a = ? AND b IN (?, ?) AND c = ?");
    }

    #[test]
    fn missing_values_and_empty_lists_are_errors() {
        assert!(Sql::new("a = {id}").compile(true).is_err());
        let empty = Sql::new("a IN ({...ids})").bind_list("ids", Vec::<i64>::new());
        assert!(empty.compile(true).is_err());
    }
}
