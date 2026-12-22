use laravel::db::Transaction;

use crate::tables::prefixed;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create(prefixed!("message_flags"), |table| {
            table.id();
            table
                .foreign_id("message_id")
                .references(prefixed!("messages"))
                .cascade_on_delete();
            // Who reported the message.
            table.string("messageable_type").length(100);
            table.string("messageable_id").length(191);
            table.string("reason").length(500).nullable();
            table.timestamps();

            // One report per person per message. Also serves lookups by message.
            table
                .unique(["message_id", "messageable_type", "messageable_id"])
                .name(prefixed!("message_flags_once_unique"));
        })
        .await
}
