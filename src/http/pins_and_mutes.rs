//! Routes for muting and pinning conversations, pinning messages, and the
//! mentions feed.

use laravel::auth::{Authenticatable, Authenticated};
use laravel::http::NoContent;
use laravel::prelude::*;
use laravel::time::SignedDuration;

use super::{MessageView, conversation_for, message_in, message_views};
use crate::{MessagePage, Messageable, Participant, mentions_of};

pub(super) fn register<U>(route: &mut Router)
where
    U: Authenticatable + Messageable,
{
    route.put("/conversations/{conversation}/mute", mute::<U>);
    route.delete("/conversations/{conversation}/mute", unmute::<U>);
    route.put("/conversations/{conversation}/pin", pin_conversation::<U>);
    route.delete("/conversations/{conversation}/pin", unpin_conversation::<U>);

    route.get("/conversations/{conversation}/pins", pinned_messages::<U>);
    route.post(
        "/conversations/{conversation}/messages/{message}/pin",
        pin_message::<U>,
    );
    route.delete(
        "/conversations/{conversation}/messages/{message}/pin",
        unpin_message::<U>,
    );

    route.get("/mentions", mentions::<U>);
}

#[laravel::input]
#[validate(anyone)]
struct Mute {
    /// How long to mute for. Leave it out to mute until unmuted.
    #[validate(min_value(1), max_value(525_600))]
    minutes: Option<u64>,
}

#[laravel::query]
struct PageQuery {
    before: Option<i64>,
    #[default = 25]
    #[validate(min_value(1), max_value(100))]
    limit: u64,
}

/// `PUT /conversations/{conversation}/mute`: mutes the conversation for the
/// user, for `minutes` or until they unmute. Returns their participant row.
async fn mute<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
    Valid(input): Valid<Mute>,
) -> laravel::Result<Json<Participant>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    let until = input
        .minutes
        .map(|minutes| laravel::now().timestamp() + SignedDuration::from_mins(minutes as i64));

    Ok(Json(conversation.mute(&me, until).await?))
}

/// `DELETE /conversations/{conversation}/mute`
async fn unmute<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<Json<Participant>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    Ok(Json(conversation.unmute(&me).await?))
}

/// `PUT /conversations/{conversation}/pin`: pins the conversation to the top
/// of the user's inbox.
async fn pin_conversation<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<Json<Participant>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    Ok(Json(conversation.pin_for(&me).await?))
}

/// `DELETE /conversations/{conversation}/pin`
async fn unpin_conversation<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<Json<Participant>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    Ok(Json(conversation.unpin_for(&me).await?))
}

/// `GET /conversations/{conversation}/pins?before=&limit=`: the pinned
/// messages, most recently pinned first. Pass the last id as `before` for
/// the next page.
async fn pinned_messages<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
    Query(query): Query<PageQuery>,
) -> laravel::Result<Json<Vec<MessageView>>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;
    let page = MessagePage {
        before: query.before,
        limit: query.limit,
    };
    let messages = conversation.pinned_messages(&me, page).await?;

    Ok(Json(message_views(messages, &me).await?))
}

/// `POST /conversations/{conversation}/messages/{message}/pin`: pins the
/// message for everyone in the conversation.
async fn pin_message<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, message_id)): Params<(i64, i64)>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;
    let message = message_in(&conversation, message_id).await?;

    message.pin(&me).await?;

    Ok(NoContent)
}

/// `DELETE /conversations/{conversation}/messages/{message}/pin`
async fn unpin_message<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, message_id)): Params<(i64, i64)>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;
    let message = message_in(&conversation, message_id).await?;

    message.unpin(&me).await?;

    Ok(NoContent)
}

/// `GET /mentions`: messages that mention the user, newest first, across
/// their conversations. Page back with `before`, a message id.
async fn mentions<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Query(query): Query<PageQuery>,
) -> laravel::Result<Json<Vec<MessageView>>> {
    let me = user.participant_ref();
    let page = MessagePage {
        before: query.before,
        limit: query.limit,
    };
    let messages = mentions_of(&me, page).await?;

    Ok(Json(message_views(messages, &me).await?))
}
