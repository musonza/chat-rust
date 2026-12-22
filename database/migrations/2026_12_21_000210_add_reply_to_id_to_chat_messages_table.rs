use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        tx.schema()
            .alter(prefixed!("messages"), |table| {
                // The message this one replies to, in the same conversation.
                // Left in place when that message is unsent.
                table.big_integer("reply_to_id").nullable();
                // Reply counts and thread pages look replies up by their parent.
                table
                    .index(["reply_to_id", "id"])
                    .name(prefixed!("messages_reply_to_id_index"));
            })
            .await
    })
    .await
}
