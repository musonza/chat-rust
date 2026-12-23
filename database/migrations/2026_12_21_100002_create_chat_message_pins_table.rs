use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        let driver = tx.driver();
        tx.schema()
            .create(prefixed!("message_pins"), |table| {
                table.id();
                table
                    .foreign_id("conversation_id")
                    .references(prefixed!("conversations"))
                    .cascade_on_delete();
                table
                    .foreign_id("message_id")
                    .references(prefixed!("messages"))
                    .cascade_on_delete();
                // Who pinned the message.
                tables::exact(table.string("pinned_by_type").length(100), driver);
                tables::exact(table.string("pinned_by_id").length(191), driver);
                table.timestamps();

                // A message is pinned once, for everyone in the conversation.
                table
                    .unique(["message_id"])
                    .name(prefixed!("message_pins_message_unique"));
                table
                    .index(["conversation_id", "created_at"])
                    .name(prefixed!("message_pins_conversation_index"));
            })
            .await
    })
    .await
}
