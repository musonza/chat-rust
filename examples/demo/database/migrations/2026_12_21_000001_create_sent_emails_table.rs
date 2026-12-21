use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("sent_emails", |table| {
            table.id();
            table.foreign_id("user_id").references("users").cascade_on_delete();
            table.big_integer("conversation_id");
            table.string("subject");
            table.text("body");
            table.timestamps();

            table.index(["user_id", "id"]);
        })
        .await
}
