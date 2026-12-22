use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        tx.schema()
            .alter(prefixed!("messages"), |table| {
                // When a moderator removed the message. Removed messages are
                // also unsent, so they are emptied and left out the same way.
                table.timestamp("removed_at").nullable();
            })
            .await
    })
    .await
}
