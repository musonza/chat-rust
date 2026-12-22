use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        tx.schema()
            .alter(prefixed!("participants"), |table| {
                // When the participant muted the conversation, and until when.
                // Muted with no end time means muted until they unmute.
                table.timestamp("muted_at").nullable();
                table.timestamp("muted_until").nullable();
                // When the participant pinned the conversation to the top of
                // their inbox.
                table.timestamp("pinned_at").nullable();
                // The newest message an unread notification has covered, so a
                // burst of messages leads to one notification, not one each.
                table.big_integer("notified_through_message_id").nullable();
            })
            .await
    })
    .await
}
