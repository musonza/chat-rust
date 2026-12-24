use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("demo_copies", |table| {
            table.id();
            table.string("code").unique();
            table.timestamps();
        })
        .await?;

    tx.schema()
        .alter("users", |table| {
            // None for the people everyone shares.
            table
                .foreign_id("demo_copy_id")
                .nullable()
                .index()
                .constrained()
                .cascade_on_delete();
        })
        .await
}
