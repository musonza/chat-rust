use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        let driver = tx.driver();
        tx.schema()
            .create(prefixed!("mentions"), |table| {
                table.id();
                table
                    .foreign_id("conversation_id")
                    .references(prefixed!("conversations"))
                    .cascade_on_delete();
                table
                    .foreign_id("message_id")
                    .references(prefixed!("messages"))
                    .cascade_on_delete();
                // Who the message mentions.
                tables::exact(table.string("messageable_type").length(100), driver);
                tables::exact(table.string("messageable_id").length(191), driver);
                table.timestamps();

                // One row per person per message. Also serves lookups by message.
                table
                    .unique(["message_id", "messageable_type", "messageable_id"])
                    .name(prefixed!("mentions_once_unique"));
                // A participant's mentions, newest first, per conversation.
                table
                    .index(["messageable_type", "messageable_id", "conversation_id", "message_id"])
                    .name(prefixed!("mentions_participant_index"));
            })
            .await
    })
    .await
}
