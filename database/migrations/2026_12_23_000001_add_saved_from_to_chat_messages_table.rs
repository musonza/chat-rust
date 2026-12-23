use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        tx.schema()
            .alter(prefixed!("messages"), |table| {
                // On a copy someone saved to their notes: which message it
                // was, in which conversation, who sent it and when.
                table.json("saved_from").nullable();
            })
            .await
    })
    .await
}
