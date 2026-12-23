use laravel::model::create;
use musonza_chat::UnreadMessages;

use super::push;
use crate::models::{SentEmail, User};

/// The unread notifier. A real app would send `unread` with
/// `notification::to(&user).send(unread)`; the demo files the email it
/// would have sent, for the mailbox page, and sends a push notification to
/// their phones when Firebase is set up.
pub async fn notify(unread: UnreadMessages) -> laravel::Result<()> {
    if unread.recipient.kind != "user" {
        return Ok(());
    }
    let Some(user) = User::find(unread.recipient.id.parse::<u64>()?).await? else {
        return Ok(());
    };

    create!(SentEmail {
        user_id: user.id,
        conversation_id: unread.conversation.id,
        subject: unread.subject(),
        body: unread.text(),
    })
    .await?;

    push::notify(unread).await
}
