use musonza_chat::{ParticipantId, Resolved};
use serde_json::json;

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
        .map(|user| {
            let color = COLORS[user.id as usize % COLORS.len()];
            let details = json!({
                "name": user.name,
                "initials": initials(&user.name),
                "color": color,
                "bot": false,
            });
            (ParticipantId::from(user.id), details)
        })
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
