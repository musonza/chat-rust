use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        let driver = tx.driver();
        tx.schema()
            .create(prefixed!("participants"), |table| {
                table.id();
                table
                    .foreign_id("conversation_id")
                    .references(prefixed!("conversations"))
                    .cascade_on_delete();
                tables::exact(table.string("messageable_type").length(100), driver);
                tables::exact(table.string("messageable_id").length(191), driver);
                // `member` or `admin`. Admins may remove members when the app's
                // removal rule is `admins`, and may change roles.
                table.string("role").length(20).default("member");
                // Read state is a watermark, not one row per message per reader.
                table.big_integer("last_read_message_id").nullable();
                // "Clear conversation" hides everything up to this message for this participant.
                table.big_integer("cleared_through_message_id").nullable();
                table.timestamp("archived_at").nullable();
                table.json("settings").nullable();
                // A snapshot of who the participant is (name, avatar), from the
                // resolver for their kind, so lists need no lookup to show them.
                table.json("meta").nullable();
                // When `meta` was last filled in, for the background refresh.
                table.timestamp("meta_refreshed_at").nullable();
                table.timestamps();

                table
                    .unique(["conversation_id", "messageable_type", "messageable_id"])
                    .name(prefixed!("participants_member_unique"));
                table
                    .index(["messageable_type", "messageable_id", "archived_at"])
                    .name(prefixed!("participants_inbox_index"));
            })
            .await
    })
    .await
}
