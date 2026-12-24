use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use laravel::url;
use serde_json::json;

use crate::chat::ada;
use crate::models::{DemoCopy, User};

/// The chat screen. Everything after the first paint comes from the
/// package's JSON routes and broadcasts.
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let users = User::query()
        .filter(User::in_copy(user.demo_copy_id))
        .order_by(User::id)
        .get()
        .await?;
    let people: Vec<_> = users
        .iter()
        .filter(|other| other.id != user.id)
        .map(|other| json!({ "kind": "user", "id": other.id.to_string(), "name": other.name }))
        .collect();

    let copy = match user.demo_copy_id {
        Some(id) => DemoCopy::find(id).await?,
        None => None,
    };

    Ok(inertia::render(
        "Chat",
        props! {
            me => json!({ "kind": "user", "id": user.id.to_string(), "name": user.name }),
            people => people,
            // Opens this visitor's copy of the demo in another browser.
            join_url => copy.map(|copy| url::to(&format!("/join/{}", copy.code))),
            bot => json!({ "kind": ada().kind, "id": ada().id, "name": "Ada" }),
        },
    ))
}
