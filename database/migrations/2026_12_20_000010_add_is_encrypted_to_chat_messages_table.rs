use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("chat_messages", |table| {
            // Whether `body` holds ciphertext. Messages sent before encryption
            // was turned on stay plain text and remain readable.
            table.boolean("is_encrypted").default(false);
        })
        .await
}
