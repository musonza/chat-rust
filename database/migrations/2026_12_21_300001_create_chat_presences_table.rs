use laravel::db::Transaction;

use crate::tables::prefixed;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create(prefixed!("presences"), |table| {
            table.id();
            // Who: one row per participant, across all conversations.
            table.string("messageable_type").length(100);
            table.string("messageable_id").length(191);
            // Their latest heartbeat, or when they went offline.
            table.timestamp("last_seen_at");
            // They count as online until this moment, unless a heartbeat
            // moves it on. Going offline sets it to the moment they left.
            table.timestamp("online_until");
            table.timestamps();

            table
                .unique(["messageable_type", "messageable_id"])
                .name(prefixed!("presences_participant_unique"));
        })
        .await
}
