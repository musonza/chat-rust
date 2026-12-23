use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        let driver = tx.driver();
        tx.schema()
            .create(prefixed!("conversations"), |table| {
                table.id();
                table.string("name").nullable();
                table.boolean("private").default(true);
                // Set only for direct messages: the two participants' keys, sorted.
                // A unique index makes "one direct conversation per pair" a database
                // guarantee instead of a check-then-insert race.
                tables::exact(table.string("direct_key").nullable().unique(), driver);
                table.json("data").nullable();
                table.big_integer("last_message_id").nullable();
                table.timestamp("last_message_at").nullable();
                table.timestamps();

                table.index("last_message_at");
            })
            .await
    })
    .await
}
