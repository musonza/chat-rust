use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        tx.schema()
            .alter(prefixed!("messages"), |table| {
                // Whether `body` holds ciphertext. Messages sent before encryption
                // was turned on stay plain text and remain readable.
                table.boolean("is_encrypted").default(false);
            })
            .await
    })
    .await
}
