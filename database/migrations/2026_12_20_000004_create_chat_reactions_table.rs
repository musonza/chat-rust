use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        let driver = tx.driver();
        tx.schema()
            .create(prefixed!("reactions"), |table| {
                table.id();
                table
                    .foreign_id("message_id")
                    .references(prefixed!("messages"))
                    .cascade_on_delete();
                tables::exact(table.string("messageable_type").length(100), driver);
                tables::exact(table.string("messageable_id").length(191), driver);
                // An emoji or a name such as `like`.
                tables::exact(table.string("reaction").length(50), driver);
                table.timestamps();

                // One of each reaction per person per message.
                table
                    .unique(["message_id", "messageable_type", "messageable_id", "reaction"])
                    .name(prefixed!("reactions_once_unique"));
            })
            .await
    })
    .await
}
