//! Databases for tests on MySQL or MariaDB.
//!
//! `refresh_database` runs each test in a transaction that is never
//! committed. MySQL's full-text index only finds committed rows, so a search
//! would find nothing there, and `CREATE TABLE` commits the transaction. So
//! here each test gets a new database instead, and what it writes is
//! committed, as in an app.

use std::fs::{File, OpenOptions, TryLockError};

use laravel::config::database::ConnectionConfig;
use laravel::db::{self, AssertSqlSafe};
use laravel::foundation::ApplicationBuilder;

pub fn is_mysql(url: &str) -> bool {
    url.starts_with("mysql://") || url.starts_with("mariadb://")
}

/// A numbered copy of the database in a URL, such as `chat_test_1`, that no
/// other test uses until this is dropped.
pub struct Slot {
    pub url: String,
    server: String,
    name: String,
    _lock: File,
}

impl Slot {
    /// Takes the first copy that is free.
    pub fn take(url: &str) -> Self {
        let (base, options) = match url.split_once('?') {
            Some((base, options)) => (base, format!("?{options}")),
            None => (url, String::new()),
        };
        let (_, database) = base.rsplit_once('/').expect("the URL names a database");
        assert!(
            !database.is_empty()
                && database
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_'),
            "the URL must name a database in letters, digits and `_`"
        );

        for number in 1.. {
            let name = format!("{database}_{number}");
            let lock = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(std::env::temp_dir().join(format!("chat-mysql-{name}.lock")))
                .expect("the temporary directory is writable");
            match lock.try_lock() {
                Ok(()) => {
                    return Self {
                        url: format!("{base}_{number}{options}"),
                        server: url.to_owned(),
                        name,
                        _lock: lock,
                    };
                }
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(error)) => panic!("{error}"),
            }
        }
        unreachable!("some number is always free")
    }
}

/// Empties the databases and runs the migrations when the app boots, and
/// keeps the databases for as long as the app lives.
pub fn with_new_databases(app: ApplicationBuilder, slots: Vec<Slot>) -> ApplicationBuilder {
    // A connection to the database in each URL, to create the copy from.
    let servers: Vec<_> = slots
        .iter()
        .enumerate()
        .map(|(index, slot)| {
            let connection = format!("test_server_{index}");
            (connection, slot.server.clone(), slot.name.clone())
        })
        .collect();
    let connections = servers.clone();

    app.with_config(move |config, _| {
        for (connection, url, _) in connections {
            config
                .database
                .add_connection(connection, ConnectionConfig::new(url));
        }
    })
    .with_services(|app| {
        app.instance(slots);
    })
    .booted(async move |_| {
        for (connection, _, name) in servers {
            for sql in [
                format!("drop database if exists `{name}`"),
                format!("create database `{name}`"),
            ] {
                db::connection(&connection)?
                    .query(AssertSqlSafe(sql))
                    .statement()
                    .await?;
            }
        }

        db::migrate().await?;
        Ok::<_, laravel::Error>(())
    })
}
