use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("chat_message_deletions", |table| {
            table.id();
            table
                .foreign_id("message_id")
                .references("chat_messages")
                .cascade_on_delete();
            // Who deleted the message for themselves. Everyone else still sees it.
            table.string("messageable_type").length(100);
            table.string("messageable_id").length(191);
            table.timestamps();

            // Leads with the participant, so "the messages I deleted" is one
            // index range when reading a conversation.
            table
                .unique(["messageable_type", "messageable_id", "message_id"])
                .name("chat_message_deletions_once_unique");
        })
        .await
}
