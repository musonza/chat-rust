use laravel::db::{Driver, Transaction};
use crate::ChatConfig;
use crate::tables::{self, prefixed};

/// A full-text index on message bodies, for message search. PostgreSQL
/// builds it with `CHAT_SEARCH_LANGUAGE` as it is when this runs. SQLite
/// has no full-text index here; search falls back to matching words there.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        if matches!(tx.driver(), Driver::Sqlite) {
            return Ok(());
        }

        let config = laravel::config().section::<ChatConfig>().clone();
        let language = config.search_language()?.to_owned();

        tx.schema()
            .alter(prefixed!("messages"), |table| {
                table
                    .full_text("body")
                    .name(prefixed!("messages_body_fulltext"))
                    .language(language.as_str());
            })
            .await
    })
    .await
}
