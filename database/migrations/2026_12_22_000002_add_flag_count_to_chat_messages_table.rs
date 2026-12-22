use laravel::db::{Driver, Transaction};

/// Keeps each message's number of flags on the message, so the moderation
/// queue reads an index instead of grouping every flag ever made.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("chat_messages", |table| {
            // Both follow `chat_message_flags`; `Message::flag` and
            // `Message::unflag` keep them current. They aren't fields of
            // `Message`, whose JSON goes to every member.
            table.big_integer("flag_count").default(0);
            // The newest flag, which orders messages flagged equally often.
            table.big_integer("last_flag_id").nullable();
        })
        .await?;

    tx.query(
        "update chat_messages set
           flag_count = (select count(*) from chat_message_flags f
                         where f.message_id = chat_messages.id),
           last_flag_id = (select max(f.id) from chat_message_flags f
                           where f.message_id = chat_messages.id)
         where id in (select message_id from chat_message_flags)",
    )
    .statement()
    .await?;

    // Hardly any message is flagged, so where the database can, index only
    // those and leave sending untouched.
    let only_flagged = match tx.driver() {
        Driver::Postgres | Driver::Sqlite => " where flag_count > 0 and removed_at is null",
        _ => "",
    };
    tx.query(laravel::db::AssertSqlSafe(format!(
        "create index chat_messages_flagged_index \
         on chat_messages (flag_count, last_flag_id){only_flagged}"
    )))
    .statement()
    .await?;

    Ok(())
}
