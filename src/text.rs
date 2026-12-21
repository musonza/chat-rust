//! Cleaning text from callers before it reaches the database.

/// `text` without NUL characters. PostgreSQL can't store them in text
/// columns, and SQLite stops matching text at them, so a message holding
/// one would fail to save on one database and drop out of search on the
/// other. Nothing a person types contains one.
pub(crate) fn without_nul(text: String) -> String {
    if text.contains('\0') {
        text.replace('\0', "")
    } else {
        text
    }
}

/// The SHA-256 digest of `bytes`, as 64 lowercase hex digits.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;

    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nul_characters_are_removed() {
        assert_eq!(without_nul("a\0b\0".into()), "ab");
        assert_eq!(without_nul("plain".into()), "plain");
    }
}
