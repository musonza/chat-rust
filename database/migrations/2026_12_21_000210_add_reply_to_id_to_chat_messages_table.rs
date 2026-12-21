use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("chat_messages", |table| {
            // The message this one replies to, in the same conversation.
            // Left in place when that message is unsent.
            table.big_integer("reply_to_id").nullable();
            // Reply counts and thread pages look replies up by their parent.
            table
                .index(["reply_to_id", "id"])
                .name("chat_messages_reply_to_id_index");
        })
        .await
}
