use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("chat_message_pins", |table| {
            table.id();
            table
                .foreign_id("conversation_id")
                .references("chat_conversations")
                .cascade_on_delete();
            table
                .foreign_id("message_id")
                .references("chat_messages")
                .cascade_on_delete();
            // Who pinned the message.
            table.string("pinned_by_type").length(100);
            table.string("pinned_by_id").length(191);
            table.timestamps();

            // A message is pinned once, for everyone in the conversation.
            table
                .unique(["message_id"])
                .name("chat_message_pins_message_unique");
            table
                .index(["conversation_id", "created_at"])
                .name("chat_message_pins_conversation_index");
        })
        .await
}
