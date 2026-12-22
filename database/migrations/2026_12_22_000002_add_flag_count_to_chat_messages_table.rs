use laravel::db::{AssertSqlSafe, Driver, Transaction};

use crate::tables::{self, prefixed, with_prefix};

/// Keeps each message's number of flags on the message, so the moderation
/// queue reads an index instead of grouping every flag ever made.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        tx.schema()
            .alter(prefixed!("messages"), |table| {
                // Both follow `chat_message_flags`; `Message::flag` and
                // `Message::unflag` keep them current. They aren't fields of
                // `Message`, whose JSON goes to every member.
                table.big_integer("flag_count").default(0);
                // The newest flag, which orders messages flagged equally often.
                table.big_integer("last_flag_id").nullable();
            })
            .await?;

        let count = with_prefix(
            "update chat_messages set
               flag_count = (select count(*) from chat_message_flags f
                             where f.message_id = chat_messages.id),
               last_flag_id = (select max(f.id) from chat_message_flags f
                               where f.message_id = chat_messages.id)
             where id in (select message_id from chat_message_flags)",
        );
        tx.query(AssertSqlSafe(count.into_owned()))
            .statement()
            .await?;

        // Hardly any message is flagged, so where the database can, index only
        // those and leave sending untouched.
        let only_flagged = match tx.driver() {
            Driver::Postgres | Driver::Sqlite => " where flag_count > 0 and removed_at is null",
            _ => "",
        };
        let index = prefixed!("messages_flagged_index");
        let messages = prefixed!("messages");
        tx.query(AssertSqlSafe(format!(
            "create index {index} \
             on {messages} (flag_count, last_flag_id){only_flagged}"
        )))
        .statement()
        .await?;

        Ok(())
    })
    .await
}
