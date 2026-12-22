use std::fmt::Write as _;
use std::path::Path;

/// Every table of the package, without the prefix.
const TABLES: [&str; 10] = [
    "attachments",
    "conversations",
    "mentions",
    "message_deletions",
    "message_flags",
    "message_pins",
    "messages",
    "participants",
    "presences",
    "reactions",
];

/// PostgreSQL cuts names off at 63 bytes, and the longest index name takes 36
/// after the prefix.
const MAX_PREFIX: usize = 24;

fn main() {
    println!("cargo::rerun-if-env-changed=CHAT_DATABASE_CONNECTION");
    println!("cargo::rerun-if-changed=database/migrations");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=CHAT_TABLE_PREFIX");

    let prefix = std::env::var("CHAT_TABLE_PREFIX").unwrap_or_default();
    let prefix = match prefix.trim() {
        "" => "chat_",
        prefix => prefix,
    };
    if !is_valid(prefix) {
        println!(
            "cargo::error=CHAT_TABLE_PREFIX must be lowercase letters, digits and `_`, start with \
             a letter or `_`, and be at most {MAX_PREFIX} characters, not `{prefix}`"
        );
        return;
    }

    let connection = std::env::var("CHAT_DATABASE_CONNECTION").unwrap_or_default();
    let connection = connection.trim();
    if !connection
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        println!(
            "cargo::error=CHAT_DATABASE_CONNECTION must be the name of a database connection, in \
             letters, digits, `_` and `-`, not `{connection}`"
        );
        return;
    }

    println!("cargo::rustc-env=MUSONZA_CHAT_TABLE_PREFIX={prefix}");
    println!("cargo::rustc-env=MUSONZA_CHAT_CONNECTION={connection}");
    let out = std::env::var("OUT_DIR").expect("Cargo sets OUT_DIR");
    std::fs::write(
        Path::new(&out).join("with_table.rs"),
        with_table(prefix, connection),
    )
    .expect("OUT_DIR is writable");
}

/// Lowercase only, since PostgreSQL lowercases the names in SQL that doesn't
/// quote them.
fn is_valid(prefix: &str) -> bool {
    prefix.len() <= MAX_PREFIX
        && prefix.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && prefix
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// The `with_table!` macro. `#[model]` only takes a table and a connection
/// that are written out, so `with_table!("messages", define)` calls `define!`
/// with both, as `#[model]` takes them. The struct has to be written in
/// `define!` itself: `#[model]` doesn't compile when it and the fields come
/// from different macros.
fn with_table(prefix: &str, connection: &str) -> String {
    let connection = match connection {
        "" => String::new(),
        name => format!(", connection = \"{name}\""),
    };

    let mut code = String::from("macro_rules! with_table {\n");
    for table in TABLES {
        writeln!(
            code,
            "    ({table:?}, $define:ident) => {{ $define! {{ table = \"{prefix}{table}\"{connection} }} }};"
        )
        .expect("writing to a String cannot fail");
    }
    code.push_str("}\n");
    code
}
