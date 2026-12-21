use musonza_chat::{DetailsMap, ParticipantRef};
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

/// The participant details hook: one query for every user a response
/// mentions, plus Ada, who has no table.
pub async fn details(people: Vec<ParticipantRef>) -> laravel::Result<DetailsMap> {
    let ids: Vec<u64> = people
        .iter()
        .filter(|p| p.kind == "user")
        .map(|p| p.id as u64)
        .collect();
    let users = if ids.is_empty() {
        Vec::new()
    } else {
        User::query().filter(User::id.is_in(ids)).get().await?
    };

    let mut map: DetailsMap = users
        .into_iter()
        .map(|user| {
            let color = COLORS[user.id as usize % COLORS.len()];
            let details = json!({
                "name": user.name,
                "initials": initials(&user.name),
                "color": color,
                "bot": false,
            });
            (ParticipantRef::new("user", user.id as i64), details)
        })
        .collect();

    if people.contains(&ada()) {
        map.insert(
            ada(),
            json!({ "name": "Ada", "initials": "A", "color": "#6366f1", "bot": true }),
        );
    }

    Ok(map)
}
