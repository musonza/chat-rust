use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use serde_json::json;

use crate::chat::ada;
use crate::models::User;

/// The chat screen. Everything after the first paint comes from the
/// package's JSON routes and broadcasts.
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let users = User::query().order_by(User::id).get().await?;
    let people: Vec<_> = users
        .iter()
        .filter(|other| other.id != user.id)
        .map(|other| json!({ "kind": "user", "id": other.id.to_string(), "name": other.name }))
        .collect();

    Ok(inertia::render(
        "Chat",
        props! {
            me => json!({ "kind": "user", "id": user.id.to_string(), "name": user.name }),
            people => people,
            bot => json!({ "kind": ada().kind, "id": ada().id, "name": "Ada" }),
        },
    ))
}

/// `POST /demo/ada`: opens a direct conversation with Ada. The package's
/// routes only start conversations between users of one kind, so the demo
/// adds this for its bot.
pub async fn talk_to_ada(
    Authenticated(user): Authenticated<User>,
) -> laravel::Result<laravel::prelude::Json<serde_json::Value>> {
    let conversation = musonza_chat::Conversation::find_or_start_direct(&user, &ada()).await?;

    Ok(laravel::prelude::Json(json!({ "id": conversation.id })))
}
