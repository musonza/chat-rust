use laravel::db::{AssertSqlSafe, Driver, Transaction};

use crate::ChatConfig;
use crate::tables::{self, prefixed};

/// Rebuilds the PostgreSQL search index over the body with `<` and `>` read
/// as spaces. PostgreSQL's text parser treats `<script>` and `<style>` in
/// plain text as HTML and drops every word after them, so a message such as
/// "use the `<script>` tag to load app.js" could only be found by "use".
/// The expression must stay the same as the one `src/search.rs` searches.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        if !matches!(tx.driver(), Driver::Postgres) {
            return Ok(());
        }

        let config = laravel::config().section::<ChatConfig>().clone();
        // Checked to be letters, digits and underscores.
        let language = config.search_language()?.to_owned();

        let index = prefixed!("messages_body_fulltext");
        let messages = prefixed!("messages");

        tx.query(AssertSqlSafe(format!("drop index if exists {index}")))
            .statement()
            .await?;
        tx.query(AssertSqlSafe(format!(
            "create index {index} on {messages} using gin \
             ((to_tsvector('{language}', coalesce(translate(\"body\", '<>', '  '), ''))))"
        )))
        .statement()
        .await?;

        Ok(())
    })
    .await
}
