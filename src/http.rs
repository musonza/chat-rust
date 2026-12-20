//! JSON API routes, acting as the logged-in user.
//!
//! Mount them in the application's `api` (or `web`) routes, with whatever
//! prefix and authentication middleware it uses:
//!
//! ```ignore
//! .with_routing(|routing, _| {
//!     routing.api(|route| {
//!         route.prefix("/chat").middleware(Authenticate::via::<ApiTokens>()).group(|route| {
//!             musonza_chat::http::routes::<User>(route);
//!         });
//!     });
//! })
//! ```
//!
//! `User` must implement [`Messageable`]. Every route requires a logged-in
//! user, and conversation routes require that user to be a participant.
//! Participant ids in request bodies are ids of the same user type.

use laravel::auth::{Authenticatable, Authenticated};
use laravel::config::Section;
use laravel::http::{Created, Next, NoContent, Request, Response};
use laravel::model::update;
use laravel::prelude::*;
use serde::Serialize;

use crate::{
    ChatConfig, ChatError, Conversation, InboxEntry, InboxOptions, Message, MessagePage,
    Messageable, NewConversation, OutgoingMessage, Participant, ParticipantRef, ReactionSummary,
    Role, inbox,
};

/// Registers the chat routes for the user type `U`.
pub fn routes<U>(route: &mut Router)
where
    U: Authenticatable + Messageable,
{
    route.middleware(check_socket_id).group(|route| {
        register::<U>(route);
    });
}

fn register<U>(route: &mut Router)
where
    U: Authenticatable + Messageable,
{
    route.get("/conversations", index::<U>);
    route.post("/conversations", store::<U>);
    route.get("/conversations/{conversation}", show::<U>);
    route.patch("/conversations/{conversation}", update_conversation::<U>);

    route.post(
        "/conversations/{conversation}/participants",
        add_participants::<U>,
    );
    route.delete(
        "/conversations/{conversation}/participants/{participant}",
        remove_participant::<U>,
    );
    route.put(
        "/conversations/{conversation}/participants/{participant}/role",
        set_role::<U>,
    );

    route.get("/conversations/{conversation}/messages", messages::<U>);
    route.post("/conversations/{conversation}/messages", send::<U>);

    route.post("/conversations/{conversation}/read", mark_read::<U>);
    route.post("/conversations/{conversation}/clear", clear::<U>);
    route.post("/conversations/{conversation}/archive", archive::<U>);
    route.delete("/conversations/{conversation}/archive", unarchive::<U>);

    route.post(
        "/conversations/{conversation}/messages/{message}/reactions",
        react::<U>,
    );
    route.delete(
        "/conversations/{conversation}/messages/{message}/reactions/{reaction}",
        unreact::<U>,
    );

    route.delete(
        "/conversations/{conversation}/messages/{message}",
        delete_message::<U>,
    );
    route.post(
        "/conversations/{conversation}/messages/{message}/restore",
        restore_message::<U>,
    );
    route.post(
        "/conversations/{conversation}/messages/{message}/flag",
        flag::<U>,
    );
    route.delete(
        "/conversations/{conversation}/messages/{message}/flag",
        unflag::<U>,
    );
}

/// Refuses a malformed `X-Socket-ID` header with a 400 before the request
/// changes anything. Broadcasts leave out the tab that header names.
#[laravel::http::middleware]
async fn check_socket_id(request: Request, next: Next) -> laravel::Result<Response> {
    if let Some(socket) = request.header("x-socket-id")
        && !crate::broadcasting::valid_socket_id(socket)
    {
        return Err(laravel::abort_with(
            400,
            "X-Socket-ID must have the form `digits.digits`.",
        ));
    }

    Ok(next.run(request).await)
}

// ---------------------------------------------------------------- inputs

#[laravel::query]
pub struct InboxQuery {
    #[default]
    pub archived: bool,
    #[default = 25]
    #[validate(min_value(1), max_value(100))]
    pub limit: u64,
}

#[laravel::input]
#[validate(anyone)]
pub struct StoreConversation {
    /// The other participants; the logged-in user is always included.
    #[serde(default)]
    #[validate(max_items(500))]
    pub participant_ids: Vec<i64>,
    #[serde(default)]
    pub direct: bool,
    #[serde(default)]
    pub public: bool,
    #[validate(max_length(255))]
    pub name: Option<String>,
    pub data: Option<serde_json::Value>,
}

#[laravel::input]
#[validate(anyone)]
pub struct UpdateConversation {
    #[validate(max_length(255))]
    pub name: Option<String>,
    pub data: Option<serde_json::Value>,
}

#[laravel::input]
#[validate(anyone)]
pub struct AddParticipants {
    #[validate(required, max_items(500))]
    pub participant_ids: Vec<i64>,
}

#[laravel::input]
#[validate(anyone)]
pub struct SetRole {
    pub role: Role,
}

#[laravel::query]
pub struct MessagesQuery {
    pub before: Option<i64>,
    #[default = 25]
    #[validate(min_value(1), max_value(100))]
    pub limit: u64,
}

#[laravel::input]
#[validate(anyone)]
pub struct SendMessage {
    #[validate(required, max_length(65535))]
    pub body: String,
    #[serde(rename = "type")]
    #[validate(max_length(50))]
    pub kind: Option<String>,
    pub data: Option<serde_json::Value>,
}

#[laravel::input]
#[validate(anyone)]
pub struct StoreReaction {
    #[validate(required, max_length(50))]
    pub reaction: String,
}

#[laravel::input]
#[validate(anyone)]
pub struct FlagMessage {
    #[serde(default)]
    #[validate(max_length(500))]
    pub reason: Option<String>,
}

// ---------------------------------------------------------------- outputs

#[derive(Serialize)]
pub struct ConversationView {
    #[serde(flatten)]
    pub conversation: Conversation,
    pub participants: Vec<Participant>,
    pub unread_count: u64,
}

#[derive(Serialize)]
pub struct MessageView {
    #[serde(flatten)]
    pub message: Message,
    pub reactions: Vec<ReactionSummary>,
    /// Whether the logged-in user has flagged this message.
    pub flagged: bool,
}

#[derive(Serialize)]
pub struct ReactionResult {
    pub added: bool,
    pub reactions: Vec<ReactionSummary>,
}

// ---------------------------------------------------------------- helpers

/// The conversation, if `me` is in it. Strangers get a 404 rather than a 403,
/// so conversation ids can't be probed.
async fn conversation_for(id: i64, me: &ParticipantRef) -> laravel::Result<Conversation> {
    let conversation = Conversation::find_or_fail(id).await?;

    if !conversation.has_participant(me).await? {
        return Err(laravel::abort(404));
    }

    Ok(conversation)
}

async fn message_in(conversation: &Conversation, id: i64) -> laravel::Result<Message> {
    Message::query()
        .filter(Message::id.eq(id) & Message::conversation_id.eq(conversation.id))
        .first_or_fail()
        .await
}

fn same_kind(me: &ParticipantRef, ids: &[i64]) -> Vec<ParticipantRef> {
    ids.iter()
        .map(|id| ParticipantRef::new(me.kind.clone(), *id))
        .collect()
}

async fn view(
    conversation: Conversation,
    me: &ParticipantRef,
) -> laravel::Result<ConversationView> {
    let participants = conversation.participants().await?;
    let unread_count = conversation.unread_count(me).await?;

    Ok(ConversationView {
        conversation,
        participants,
        unread_count,
    })
}

// ---------------------------------------------------------------- handlers

/// `GET /conversations`: the user's inbox.
pub async fn index<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Query(query): Query<InboxQuery>,
) -> laravel::Result<Json<Vec<InboxEntry>>> {
    let options = InboxOptions {
        archived: query.archived,
        limit: query.limit,
    };

    Ok(Json(inbox(&user, options).await?))
}

/// `POST /conversations`: starts a conversation. A direct conversation that
/// already exists is returned with `200` instead of `201`.
pub async fn store<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Valid(input): Valid<StoreConversation>,
) -> laravel::Result<Response> {
    let me = user.participant_ref();
    let others = same_kind(&me, &input.participant_ids);

    if input.direct {
        let [other] = others.as_slice() else {
            return Err(ChatError::InvalidDirectParticipants.into());
        };

        if let Some(existing) = Conversation::between(&me, other).await? {
            return Ok(Json(view(existing, &me).await?).into_response());
        }

        let conversation = Conversation::find_or_start_direct(&me, other).await?;

        return Ok(Created(view(conversation, &me).await?).into_response());
    }

    let mut new = NewConversation::group(others).created_by(&me);
    if let Some(name) = input.name {
        new = new.name(name);
    }
    if input.public {
        new = new.public();
    }
    if let Some(data) = input.data {
        new = new.data(data);
    }

    let conversation = new.start().await?;

    Ok(Created(view(conversation, &me).await?).into_response())
}

/// `GET /conversations/{conversation}`
pub async fn show<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<Json<ConversationView>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    Ok(Json(view(conversation, &me).await?))
}

/// `PATCH /conversations/{conversation}`: renames it or replaces its data.
pub async fn update_conversation<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
    Valid(input): Valid<UpdateConversation>,
) -> laravel::Result<Json<ConversationView>> {
    let me = user.participant_ref();
    let mut conversation = conversation_for(id, &me).await?;

    if let Some(name) = input.name {
        update!(conversation { name }).await?;
    }
    if let Some(data) = input.data {
        update!(conversation { data }).await?;
    }

    Ok(Json(view(conversation, &me).await?))
}

/// `POST /conversations/{conversation}/participants`
pub async fn add_participants<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
    Valid(input): Valid<AddParticipants>,
) -> laravel::Result<Json<ConversationView>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    conversation
        .add_participants(&same_kind(&me, &input.participant_ids))
        .await?;

    Ok(Json(view(conversation, &me).await?))
}

/// `DELETE /conversations/{conversation}/participants/{participant}`: leaves
/// when it names the logged-in user. Removing someone else follows
/// `CHAT_MEMBER_REMOVAL`.
pub async fn remove_participant<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, participant_id)): Params<(i64, i64)>,
    config: Section<ChatConfig>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;
    let target = ParticipantRef::new(me.kind.clone(), participant_id);

    conversation
        .remove_participant_as(&me, &target, config.removal()?)
        .await?;

    Ok(NoContent)
}

/// `PUT /conversations/{conversation}/participants/{participant}/role`:
/// admins make others admins or members.
pub async fn set_role<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, participant_id)): Params<(i64, i64)>,
    Valid(input): Valid<SetRole>,
) -> laravel::Result<Json<Participant>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;
    let target = ParticipantRef::new(me.kind.clone(), participant_id);

    Ok(Json(
        conversation.set_role_as(&me, &target, input.role).await?,
    ))
}

/// `GET /conversations/{conversation}/messages?before=&limit=`: newest first,
/// each with its reactions and whether the user flagged it. Messages the user
/// deleted for themselves are left out. Pass the last id as `before` for the
/// next page.
pub async fn messages<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
    Query(query): Query<MessagesQuery>,
) -> laravel::Result<Json<Vec<MessageView>>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    let page = MessagePage {
        before: query.before,
        limit: query.limit,
    };
    let messages = conversation.messages_for(&me, page).await?;

    let ids: Vec<i64> = messages.iter().map(|m| m.id).collect();
    let mut reactions = Message::reaction_summaries(&ids, &me).await?;
    let flagged = Message::flagged_by(&ids, &me).await?;

    Ok(Json(
        messages
            .into_iter()
            .map(|message| {
                let reactions = reactions.remove(&message.id).unwrap_or_default();
                let flagged = flagged.contains(&message.id);
                MessageView {
                    message,
                    reactions,
                    flagged,
                }
            })
            .collect(),
    ))
}

/// `POST /conversations/{conversation}/messages`
pub async fn send<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
    Valid(input): Valid<SendMessage>,
) -> laravel::Result<Created<MessageView>> {
    let me = user.participant_ref();
    let mut conversation = conversation_for(id, &me).await?;

    let mut outgoing = OutgoingMessage::text(input.body);
    if let Some(kind) = input.kind {
        outgoing = outgoing.kind(kind);
    }
    if let Some(data) = input.data {
        outgoing = outgoing.data(data);
    }

    let message = conversation.send(&me, outgoing).await?;

    Ok(Created(MessageView {
        message,
        reactions: Vec::new(),
        flagged: false,
    }))
}

/// `POST /conversations/{conversation}/read`
pub async fn mark_read<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    conversation_for(id, &me).await?.mark_read(&me).await?;

    Ok(NoContent)
}

/// `POST /conversations/{conversation}/clear`
pub async fn clear<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    conversation_for(id, &me).await?.clear(&me).await?;

    Ok(NoContent)
}

/// `POST /conversations/{conversation}/archive`
pub async fn archive<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    conversation_for(id, &me).await?.archive(&me).await?;

    Ok(NoContent)
}

/// `DELETE /conversations/{conversation}/archive`
pub async fn unarchive<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    conversation_for(id, &me).await?.unarchive(&me).await?;

    Ok(NoContent)
}

/// `POST /conversations/{conversation}/messages/{message}/reactions`
pub async fn react<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, message_id)): Params<(i64, i64)>,
    Valid(input): Valid<StoreReaction>,
) -> laravel::Result<Json<ReactionResult>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;
    let message = message_in(&conversation, message_id).await?;

    let added = message.react(&me, &input.reaction).await?;
    let reactions = message.reaction_summary(&me).await?;

    Ok(Json(ReactionResult { added, reactions }))
}

/// `DELETE /conversations/{conversation}/messages/{message}/reactions/{reaction}`
pub async fn unreact<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, message_id, reaction)): Params<(i64, i64, String)>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;
    let message = message_in(&conversation, message_id).await?;

    message.unreact(&me, &reaction).await?;

    Ok(NoContent)
}

/// `DELETE /conversations/{conversation}/messages/{message}`: deletes the
/// message for the logged-in user only. Everyone else still sees it.
pub async fn delete_message<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, message_id)): Params<(i64, i64)>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    message_in(&conversation, message_id)
        .await?
        .delete_for(&me)
        .await?;

    Ok(NoContent)
}

/// `POST /conversations/{conversation}/messages/{message}/restore`: undoes a
/// delete for the logged-in user.
pub async fn restore_message<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, message_id)): Params<(i64, i64)>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    message_in(&conversation, message_id)
        .await?
        .restore_for(&me)
        .await?;

    Ok(NoContent)
}

/// `POST /conversations/{conversation}/messages/{message}/flag`, with an
/// optional `reason`: reports the message. Flagging twice keeps the first
/// report; flagging your own message is a `422`.
pub async fn flag<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, message_id)): Params<(i64, i64)>,
    Valid(input): Valid<FlagMessage>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    message_in(&conversation, message_id)
        .await?
        .flag(&me, input.reason.as_deref())
        .await?;

    Ok(NoContent)
}

/// `DELETE /conversations/{conversation}/messages/{message}/flag`: withdraws
/// the logged-in user's report.
pub async fn unflag<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, message_id)): Params<(i64, i64)>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    message_in(&conversation, message_id)
        .await?
        .unflag(&me)
        .await?;

    Ok(NoContent)
}
