use laravel::db::Transaction;

/// Indexes for deleting messages and conversations, the public list and the
/// snapshot refresh.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("chat_message_deletions", |table| {
            // The unique index leads with the participant, so without this
            // one, deleting a message scans the table for its rows.
            table
                .index(["message_id"])
                .name("chat_message_deletions_message_id_index");
        })
        .await?;
    tx.schema()
        .alter("chat_mentions", |table| {
            // The same, for deleting a conversation.
            table
                .index(["conversation_id"])
                .name("chat_mentions_conversation_id_index");
        })
        .await?;
    tx.schema()
        .alter("chat_conversations", |table| {
            // Public conversations, newest activity first.
            table
                .index(["private", "last_message_at", "id"])
                .name("chat_conversations_public_index");
        })
        .await?;
    tx.schema()
        .alter("chat_participants", |table| {
            // Finds stale snapshots without reading every membership.
            table
                .index(["meta_refreshed_at"])
                .name("chat_participants_meta_refreshed_at_index");
        })
        .await
}
