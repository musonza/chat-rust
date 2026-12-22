use laravel::db::Transaction;

use crate::tables::{self, prefixed};

/// Indexes for deleting messages and conversations, the public list and the
/// snapshot refresh.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        tx.schema()
            .alter(prefixed!("message_deletions"), |table| {
                // The unique index leads with the participant, so without this
                // one, deleting a message scans the table for its rows.
                table
                    .index(["message_id"])
                    .name(prefixed!("message_deletions_message_id_index"));
            })
            .await?;
        tx.schema()
            .alter(prefixed!("mentions"), |table| {
                // The same, for deleting a conversation.
                table
                    .index(["conversation_id"])
                    .name(prefixed!("mentions_conversation_id_index"));
            })
            .await?;
        tx.schema()
            .alter(prefixed!("conversations"), |table| {
                // Public conversations, newest activity first.
                table
                    .index(["private", "last_message_at", "id"])
                    .name(prefixed!("conversations_public_index"));
            })
            .await?;
        tx.schema()
            .alter(prefixed!("participants"), |table| {
                // Finds stale snapshots without reading every membership.
                table
                    .index(["meta_refreshed_at"])
                    .name(prefixed!("participants_meta_refreshed_at_index"));
            })
            .await
    })
    .await
}
