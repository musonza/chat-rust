//! The names of the package's tables. CI also runs every test with
//! `CHAT_TABLE_PREFIX` set, since the prefix is compiled in.

mod common;

use laravel::db;
use laravel::testing::prelude::*;
use musonza_chat::TABLE_PREFIX;

#[laravel::test(app = common::create)]
async fn every_table_and_index_has_the_prefix(_app: Application) -> laravel::Result<()> {
    let connection = db::default_connection()?;
    // These two are the framework's: the migrations that ran, and on
    // PostgreSQL its note about the test database.
    let tables: Vec<String> = connection
        .schema()
        .tables()
        .await?
        .into_iter()
        .map(|table| table.name)
        .filter(|name| name != "migrations" && name != "refreshed_database")
        .collect();
    assert_eq!(tables.len(), 10, "{tables:?}");

    for table in tables {
        assert!(table.starts_with(TABLE_PREFIX), "{table}");

        for index in connection.schema().indexes(table.as_str()).await? {
            assert!(
                index.primary || index.name.starts_with(TABLE_PREFIX),
                "{} on {table}",
                index.name
            );
        }
        for key in connection.schema().foreign_keys(table.as_str()).await? {
            assert!(key.foreign_table.starts_with(TABLE_PREFIX), "{table}");
        }
    }

    Ok(())
}

#[laravel::test]
async fn a_prefix_other_than_the_compiled_one_refuses_to_boot() {
    let app = common::configure()
        .with_env("CHAT_TABLE_PREFIX", "another_")
        .create();

    let error = app
        .boot()
        .await
        .expect_err("boot should fail with a prefix the tables don't have")
        .to_string();
    assert!(error.contains("CHAT_TABLE_PREFIX is `another_`"), "{error}");
}

#[laravel::test]
async fn the_compiled_prefix_may_be_set_at_run_time_too() -> laravel::Result<()> {
    common::configure()
        .with_env("CHAT_TABLE_PREFIX", TABLE_PREFIX)
        .create()
        .boot()
        .await?;

    Ok(())
}
