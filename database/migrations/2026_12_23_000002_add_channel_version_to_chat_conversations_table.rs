use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        tx.schema()
            .alter(prefixed!("conversations"), |table| {
                // Part of the names of the conversation's channels. It goes
                // up when someone leaves, so what is broadcast afterwards
                // goes to channels they never subscribed to.
                table.big_integer("channel_version").default(0);
            })
            .await
    })
    .await
}
