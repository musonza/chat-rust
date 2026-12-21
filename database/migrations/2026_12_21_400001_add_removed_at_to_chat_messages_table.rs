use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("chat_messages", |table| {
            // When a moderator removed the message. Removed messages are
            // also unsent, so they are emptied and left out the same way.
            table.timestamp("removed_at").nullable();
        })
        .await
}
