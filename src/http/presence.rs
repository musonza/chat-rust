//! Routes for typing indicators and online status.

use laravel::auth::{Authenticatable, Authenticated};
use laravel::http::NoContent;
use laravel::prelude::*;

use super::conversation_for;
use crate::presence::{self, PresenceStatus};
use crate::{Messageable, Participant};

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

/// `GET /conversations/{conversation}/presence`: the online status of each
/// member, the user included.
async fn members_presence<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<Json<Vec<PresenceStatus>>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    let members: Vec<_> = Participant::query()
        .filter(Participant::conversation_id.eq(conversation.id))
        .get()
        .await?
        .into_iter()
        .map(|member| member.who())
        .collect();

    // The user is a member too, so they may see everyone here.
    let mut statuses = presence::statuses(members).await?;
    let mut list: Vec<PresenceStatus> = statuses.drain().map(|(_, status)| status).collect();
    list.sort_by(|a, b| a.participant.cmp(&b.participant));

    Ok(Json(list))
}

/// `GET /presence`: everyone the user shares a conversation with, online
/// people first, then by most recently seen.
async fn contacts_presence<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
) -> laravel::Result<Json<Vec<PresenceStatus>>> {
    Ok(Json(presence::contacts_presence(&user).await?))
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
