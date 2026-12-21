use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use serde_json::json;

use crate::models::{SentEmail, User};

/// The demo's mailbox: the unread notification emails each person would
/// have been sent, newest first.
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let people = User::query().order_by(User::id).get().await?;
    let emails = SentEmail::query()
        .order_by(SentEmail::id.desc())
        .limit(200)
        .get()
        .await?;

    let people: Vec<_> = people
        .iter()
        .map(|person| json!({ "id": person.id, "name": person.name, "email": person.email }))
        .collect();

    Ok(inertia::render(
        "Mailbox",
        props! {
            me => json!({ "id": user.id, "name": user.name }),
            people => people,
            emails => emails,
        },
    ))
}
