use musonza_chat::{ParticipantId, ParticipantRef, Resolved};
use serde_json::{Value, json};

use crate::chat::ada;
use crate::models::User;

const COLORS: [&str; 6] = ["#f43f5e", "#0ea5e9", "#10b981", "#f59e0b", "#8b5cf6", "#14b8a6"];

fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

pub(super) fn user_details(user: &User) -> Value {
    json!({
        "name": user.name,
        "initials": initials(&user.name),
        "color": COLORS[user.id as usize % COLORS.len()],
        "bot": false,
    })
}

/// The `addable` rule for `user` participants: people of the same copy of the
/// demo, or the shared ones for someone who is shared.
pub async fn addable_users(me: ParticipantRef, ids: Vec<ParticipantId>) -> laravel::Result<Vec<ParticipantId>> {
    let Some(me) = User::find(me.id.parse::<u64>()?).await? else {
        return Ok(Vec::new());
    };
    let ids: Vec<u64> = ids.iter().filter_map(|id| id.parse().ok()).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let users = User::query()
        .filter(User::id.is_in(ids) & User::in_copy(me.demo_copy_id))
        .get()
        .await?;

    Ok(users.iter().map(|user| ParticipantId::from(user.id)).collect())
}

/// The resolver for `user` participants: one query for every user id the
/// package asks about. Ids with no user aren't returned, so they can't be
/// added to conversations.
pub async fn users(ids: Vec<ParticipantId>) -> laravel::Result<Resolved> {
    let ids: Vec<u64> = ids.iter().filter_map(|id| id.parse().ok()).collect();
    let users = if ids.is_empty() {
        Vec::new()
    } else {
        User::query().filter(User::id.is_in(ids)).get().await?
    };

    Ok(users
        .into_iter()
        .map(|user| (ParticipantId::from(user.id), user_details(&user)))
        .collect())
}

/// The resolver for `bot` participants: Ada, who has no table.
pub async fn bots(ids: Vec<ParticipantId>) -> laravel::Result<Resolved> {
    Ok(ids
        .into_iter()
        .filter(|id| *id == ada().id)
        .map(|id| {
            let details = json!({ "name": "Ada", "initials": "A", "color": "#6366f1", "bot": true });
            (id, details)
        })
        .collect())
}
