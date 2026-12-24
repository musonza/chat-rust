use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use serde_json::json;

use crate::models::{SentEmail, User};

/// The demo's mailbox: the unread notification emails each person would
/// have been sent, newest first.
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let people = User::query()
        .filter(User::in_copy(user.demo_copy_id))
        .order_by(User::id)
        .get()
        .await?;
    let ids: Vec<u64> = people.iter().map(|person| person.id).collect();
    let emails = SentEmail::query()
        .filter(SentEmail::user_id.is_in(ids))
        .order_by(SentEmail::id.desc())
        .limit(200)
        .get()
        .await?;

    let people: Vec<_> = people
        .iter()
        .map(|person| json!({ "id": person.id, "name": person.name, "email": person.shown_email() }))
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
