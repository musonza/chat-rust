use laravel::db::Transaction;

use crate::tables::prefixed;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create(prefixed!("reactions"), |table| {
            table.id();
            table
                .foreign_id("message_id")
                .references(prefixed!("messages"))
                .cascade_on_delete();
            table.string("messageable_type").length(100);
            table.string("messageable_id").length(191);
            // An emoji or a name such as `like`.
            table.string("reaction").length(50);
            table.timestamps();

            // One of each reaction per person per message.
            table
                .unique(["message_id", "messageable_type", "messageable_id", "reaction"])
                .name(prefixed!("reactions_once_unique"));
        })
        .await
}
