use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        tx.schema()
            .create(prefixed!("messages"), |table| {
                table.id();
                table
                    .foreign_id("conversation_id")
                    .references(prefixed!("conversations"))
                    .cascade_on_delete();
                // The sender is stored directly, so a message keeps its author
                // after the author leaves the conversation.
                table.string("sender_type").length(100);
                table.string("sender_id").length(191);
                table.string("type").default("text");
                table.text("body");
                table.json("data").nullable();
                table.timestamps();

                table.index(["conversation_id", "id"]).name(prefixed!("messages_timeline_index"));
            })
            .await
    })
    .await
}
