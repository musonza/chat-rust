use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        let driver = tx.driver();
        tx.schema()
            .create(prefixed!("messages"), |table| {
                table.id();
                table
                    .foreign_id("conversation_id")
                    .references(prefixed!("conversations"))
                    .cascade_on_delete();
                // The sender is stored directly, so a message keeps its author
                // after the author leaves the conversation.
                tables::exact(table.string("sender_type").length(100), driver);
                tables::exact(table.string("sender_id").length(191), driver);
                table.string("type").default("text");
                // MySQL's TEXT holds 65,535 bytes. The routes allow that many
                // characters, of up to four bytes, and encryption adds to it.
                table.medium_text("body");
                table.json("data").nullable();
                table.timestamps();

                table.index(["conversation_id", "id"]).name(prefixed!("messages_timeline_index"));
            })
            .await
    })
    .await
}
