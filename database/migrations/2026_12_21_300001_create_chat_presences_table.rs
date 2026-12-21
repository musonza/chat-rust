use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("chat_presences", |table| {
            table.id();
            // Who: one row per participant, across all conversations.
            table.string("messageable_type");
            table.big_integer("messageable_id");
            // Their latest heartbeat, or when they went offline.
            table.timestamp("last_seen_at");
            // They count as online until this moment, unless a heartbeat
            // moves it on. Going offline sets it to the moment they left.
            table.timestamp("online_until");
            table.timestamps();

            table
                .unique(["messageable_type", "messageable_id"])
                .name("chat_presences_participant_unique");
        })
        .await
}
