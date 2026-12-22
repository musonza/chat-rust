//! Routes for typing indicators and online status.

use laravel::auth::{Authenticatable, Authenticated};
use laravel::http::NoContent;
use laravel::prelude::*;

use super::conversation_for;
use crate::Messageable;
use crate::presence::{self, PresenceStatus};

pub(super) fn register<U>(route: &mut Router)
where
    U: Authenticatable + Messageable,
{
    route.post("/conversations/{conversation}/typing", typing::<U>);
    route.get(
        "/conversations/{conversation}/presence",
        members_presence::<U>,
    );

    route.get("/presence", contacts_presence::<U>);
    route.post("/presence", heartbeat::<U>);
    route.delete("/presence", go_offline::<U>);
}

#[laravel::input]
#[validate(anyone)]
struct Typing {
    /// `false` once they stop typing. Defaults to `true`.
    typing: Option<bool>,
}

/// `POST /conversations/{conversation}/typing`: tells the other members
/// the user is typing, or has stopped.
async fn typing<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
    Valid(input): Valid<Typing>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    conversation
        .typing(&me, input.typing.unwrap_or(true))
        .await?;

    Ok(NoContent)
}

#[laravel::query]
struct PresenceQuery {
    #[default = 100]
    #[validate(min_value(1), max_value(500))]
    limit: u64,
}

/// `GET /conversations/{conversation}/presence?limit=`: the online status of
/// members, the user included, online people first, then by most recently
/// seen.
async fn members_presence<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
    Query(query): Query<PresenceQuery>,
) -> laravel::Result<Json<Vec<PresenceStatus>>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    // The user is a member too, so they may see everyone here.
    let list = presence::members_presence(vec![conversation.id], None, query.limit).await?;

    Ok(Json(list))
}

/// `GET /presence?limit=`: the people the user shares a conversation with,
/// online people first, then by most recently seen.
async fn contacts_presence<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Query(query): Query<PresenceQuery>,
) -> laravel::Result<Json<Vec<PresenceStatus>>> {
    Ok(Json(presence::contacts_presence(&user, query.limit).await?))
}

/// `POST /presence`: a heartbeat. Keeps the user online for another
/// `CHAT_ONLINE_SECONDS` and returns their status.
async fn heartbeat<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
) -> laravel::Result<Json<PresenceStatus>> {
    Ok(Json(presence::heartbeat(&user).await?))
}

/// `DELETE /presence`: marks the user offline now, such as when they close
/// the app or sign out.
async fn go_offline<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
) -> laravel::Result<NoContent> {
    presence::go_offline(&user).await?;

    Ok(NoContent)
}
