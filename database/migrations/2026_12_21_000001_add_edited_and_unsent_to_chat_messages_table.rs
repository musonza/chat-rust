use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        tx.schema()
            .alter(prefixed!("messages"), |table| {
                // When the sender last edited the message, if ever.
                table.timestamp("edited_at").nullable();
                // When the sender unsent it for everyone. The row stays, with its
                // body and data emptied, so the timeline keeps its place.
                table.timestamp("unsent_at").nullable();
            })
            .await
    })
    .await
}
