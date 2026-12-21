use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("chat_messages", |table| {
            // When the sender last edited the message, if ever.
            table.timestamp("edited_at").nullable();
            // When the sender unsent it for everyone. The row stays, with its
            // body and data emptied, so the timeline keeps its place.
            table.timestamp("unsent_at").nullable();
        })
        .await
}
