use laravel::db::Transaction;

use crate::tables::prefixed;

/// Lists a conversation's members a page at a time, in the order they
/// joined, without reading and sorting all of them.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter(prefixed!("participants"), |table| {
            table
                .index(["conversation_id", "id"])
                .name(prefixed!("participants_joined_index"));
        })
        .await
}
