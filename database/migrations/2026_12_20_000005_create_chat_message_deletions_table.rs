use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        tx.schema()
            .create(prefixed!("message_deletions"), |table| {
                table.id();
                table
                    .foreign_id("message_id")
                    .references(prefixed!("messages"))
                    .cascade_on_delete();
                // Who deleted the message for themselves. Everyone else still sees it.
                table.string("messageable_type").length(100);
                table.string("messageable_id").length(191);
                table.timestamps();

                // Leads with the participant, so "the messages I deleted" is one
                // index range when reading a conversation.
                table
                    .unique(["messageable_type", "messageable_id", "message_id"])
                    .name(prefixed!("message_deletions_once_unique"));
            })
            .await
    })
    .await
}
