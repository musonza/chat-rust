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
//!
//! Participants in request bodies are ids of the same user type, or
//! `{ "kind": "contact", "id": "c_81f2" }` for anyone else. Users can only
//! add participants of another kind once the app allows it with
//! [`addable`](crate::ParticipantKinds::addable).
//!
//! `openapi.yaml`, at the root of the crate, describes every route as an
//! OpenAPI 3.1 spec.

use laravel::auth::{Authenticatable, Authenticated};
use laravel::config::Section;
use laravel::db;
use laravel::http::{Created, Next, NoContent, Request, Response, UploadedFile};
use laravel::prelude::*;
use laravel::storage::FileResponse;
use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

mod pins_and_mutes;
mod presence;

use crate::models::attachment::INLINE_IMAGES;
use crate::participants::check_addable;
use crate::tables::Sql;
use crate::{
    Attachment, ChatConfig, ChatError, Conversation, ConversationChanges, ConversationCursor,
    DetailsMap, InboxEntry, InboxOptions, Message, MessagePage, MessageSearch, Messageable,
    NewAttachment, NewConversation, OutgoingMessage, Participant, ParticipantId, ParticipantPage,
    ParticipantRef, ReactionSummary, ReplyPreview, Role, SavedFrom, inbox, participant_details,
    search_messages,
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

    route.get("/conversations/{conversation}/participants", members::<U>);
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

    route.get("/messages/search", search::<U>);
    route.get("/conversations/{conversation}/messages", messages::<U>);
    route.post("/conversations/{conversation}/messages", send::<U>);
    route.get(
        "/conversations/{conversation}/messages/{message}/replies",
        replies::<U>,
    );
    route.get(
        "/conversations/{conversation}/messages/{message}/attachments/{attachment}",
        download_attachment::<U>,
    );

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

    route.patch(
        "/conversations/{conversation}/messages/{message}",
        edit_message::<U>,
    );
    route.post(
        "/conversations/{conversation}/messages/{message}/unsend",
        unsend_message::<U>,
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
        "/conversations/{conversation}/messages/{message}/save",
        save_message::<U>,
    );
    route.post(
        "/conversations/{conversation}/messages/{message}/flag",
        flag::<U>,
    );
    route.delete(
        "/conversations/{conversation}/messages/{message}/flag",
        unflag::<U>,
    );
    pins_and_mutes::register::<U>(route);
    presence::register::<U>(route);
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
struct InboxQuery {
    #[default]
    archived: bool,
    /// The `cursor` of an entry from an earlier page.
    #[validate(max_length(100))]
    before: Option<String>,
    #[default = 25]
    #[validate(min_value(1), max_value(100))]
    limit: u64,
}

#[laravel::query]
struct MembersQuery {
    after: Option<i64>,
    #[default = 100]
    #[validate(min_value(1), max_value(500))]
    limit: u64,
}

#[laravel::input]
#[validate(anyone)]
struct StoreConversation {
    /// The other participants, each an id or a `{ kind, id }`; the logged-in
    /// user is always included. Their own id, with `direct`, starts a
    /// conversation with themselves.
    #[serde(default)]
    #[validate(max_items(500))]
    participant_ids: Vec<serde_json::Value>,
    #[serde(default)]
    direct: bool,
    #[serde(default)]
    public: bool,
    #[validate(max_length(255))]
    name: Option<String>,
    data: Option<serde_json::Value>,
}

#[laravel::input]
#[validate(anyone)]
struct UpdateConversation {
    #[validate(max_length(255))]
    name: Option<String>,
    data: Option<serde_json::Value>,
}

#[laravel::input]
#[validate(anyone)]
struct AddParticipants {
    /// Each an id of the logged-in user's kind, or a `{ kind, id }`.
    #[validate(required, max_items(500))]
    participant_ids: Vec<serde_json::Value>,
}

/// Whose membership a path names, together with the id in it.
#[laravel::query]
struct KindQuery {
    /// The participant's kind; the logged-in user's when left out.
    kind: Option<String>,
}

#[laravel::input]
#[validate(anyone)]
struct SetRole {
    role: Role,
}

#[laravel::query]
struct MessagesQuery {
    before: Option<i64>,
    #[default = 25]
    #[validate(min_value(1), max_value(100))]
    limit: u64,
}

#[laravel::query]
struct SearchQuery {
    #[validate(required, max_length(200))]
    q: String,
    conversation_id: Option<i64>,
    before: Option<i64>,
    #[default = 25]
    #[validate(min_value(1), max_value(100))]
    limit: u64,
}

/// Sent as JSON, or as `multipart/form-data` to attach `files[]`.
#[laravel::input]
#[validate(anyone)]
struct SendMessage {
    /// May be empty when files are attached. The framework reads an empty
    /// field as null.
    #[validate(max_length(65535))]
    body: Option<String>,
    #[serde(rename = "type")]
    #[validate(max_length(50))]
    kind: Option<String>,
    data: Option<serde_json::Value>,
    reply_to_id: Option<i64>,
    #[serde(default)]
    #[validate(max_items(10))]
    files: Vec<UploadedFile>,
    /// Members the message mentions, each an id of the logged-in user's kind
    /// or a `{ kind, id }`.
    #[serde(default)]
    #[validate(max_items(100))]
    mentions: Vec<serde_json::Value>,
}

#[laravel::input]
#[validate(anyone)]
struct EditMessage {
    #[validate(required, max_length(65535))]
    body: String,
}

#[laravel::input]
#[validate(anyone)]
struct StoreReaction {
    #[validate(required, max_length(50))]
    reaction: String,
}

#[laravel::input]
#[validate(anyone)]
struct FlagMessage {
    #[serde(default)]
    #[validate(max_length(500))]
    reason: Option<String>,
}

// ---------------------------------------------------------------- outputs

/// A participant with what the app's [`ParticipantDetails`](crate::ParticipantDetails)
/// hook says about them, or `null`.
#[derive(Serialize)]
struct ParticipantView {
    #[serde(flatten)]
    participant: Participant,
    details: Option<serde_json::Value>,
}

#[derive(Serialize)]
struct ConversationView {
    #[serde(flatten)]
    conversation: Conversation,
    /// The logged-in user's own membership.
    participant: Participant,
    /// The first members, at most [`MEMBERS_SHOWN`].
    participants: Vec<ParticipantView>,
    /// How many members there are.
    participant_count: u64,
    unread_count: u64,
}

/// How many members a conversation is shown with in the inbox and on the
/// conversation routes. The rest are on the members route.
const MEMBERS_SHOWN: usize = 10;

/// An inbox row, with the conversation's first members and their details,
/// so a client can show who a direct conversation is with.
#[derive(Serialize)]
struct InboxEntryView {
    #[serde(flatten)]
    entry: InboxEntry,
    /// The first members, at most [`MEMBERS_SHOWN`].
    participants: Vec<ParticipantView>,
    /// How many members there are.
    participant_count: u64,
    /// Pass the last entry's as `before` for the next page.
    cursor: ConversationCursor,
}

#[derive(Serialize)]
struct MessageView {
    #[serde(flatten)]
    message: Message,
    sender_details: Option<serde_json::Value>,
    reactions: Vec<ReactionSummary>,
    /// Whether the logged-in user has flagged this message.
    flagged: bool,
    attachments: Vec<AttachmentView>,
    /// How many replies the message has, leaving out unsent ones.
    reply_count: u64,
    /// The message this one replies to, when the user can see it.
    reply_to: Option<ReplyPreview>,
    /// Whether the message is pinned in the conversation.
    pinned: bool,
    /// Who the message mentions.
    mentions: Vec<ParticipantRef>,
    /// Details for who sent the original, when this is a copy saved to notes.
    saved_from_details: Option<serde_json::Value>,
}

/// An attachment with a signed link that expires after
/// `CHAT_ATTACHMENT_URL_MINUTES`.
#[derive(Serialize)]
struct AttachmentView {
    #[serde(flatten)]
    attachment: Attachment,
    url: String,
}

#[derive(Serialize)]
struct ReactionResult {
    added: bool,
    reactions: Vec<ReactionSummary>,
}

// ---------------------------------------------------------------- helpers

/// The conversation, if `me` is in it. Strangers get a 404 rather than a 403,
/// so conversation ids can't be probed.
async fn conversation_for(id: i64, me: &ParticipantRef) -> laravel::Result<Conversation> {
    Ok(conversation_and_me(id, me).await?.0)
}

/// [`conversation_for`] with `me`'s membership, for routes that need it.
async fn conversation_and_me(
    id: i64,
    me: &ParticipantRef,
) -> laravel::Result<(Conversation, Participant)> {
    let conversation = Conversation::find_or_fail(id).await?;

    match conversation.participation(me).await? {
        Some(participant) => Ok((conversation, participant)),
        None => Err(laravel::abort(404)),
    }
}

async fn message_in(conversation: &Conversation, id: i64) -> laravel::Result<Message> {
    Message::query()
        .filter(Message::id.eq(id) & Message::conversation_id.eq(conversation.id))
        .first_or_fail()
        .await
}

/// The participants a request names: each is a `{ kind, id }`, or just an id
/// (a string or an integer) of the logged-in user's kind.
fn named_participants(
    me: &ParticipantRef,
    named: &[serde_json::Value],
) -> laravel::Result<Vec<ParticipantRef>> {
    named
        .iter()
        .map(|value| {
            let parsed = if value.is_object() {
                ParticipantRef::deserialize(value)
            } else {
                ParticipantId::deserialize(value).map(|id| ParticipantRef::new(&me.kind, id))
            };

            parsed.map_err(|_| ChatError::InvalidParticipant(value.to_string()).into())
        })
        .collect()
}

/// The participant a path names by id, of the logged-in user's kind unless
/// the query gives another.
fn in_path(me: &ParticipantRef, id: String, query: KindQuery) -> ParticipantRef {
    ParticipantRef::new(query.kind.unwrap_or_else(|| me.kind.clone()), id)
}

/// Details for members: the snapshot stored with each membership when
/// there is one, and the resolvers or details hook for the rest, in one
/// call.
async fn member_details(participants: &[Participant]) -> laravel::Result<DetailsMap> {
    let missing = participants
        .iter()
        .filter(|p| p.meta.is_none())
        .map(Participant::who);
    let mut details = participant_details(missing).await?;

    for participant in participants {
        if let Some(meta) = &participant.meta {
            details.insert(participant.who(), meta.clone());
        }
    }

    Ok(details)
}

/// Details for the senders of `messages`, from their memberships'
/// snapshots where possible.
async fn sender_details(messages: &[Message]) -> laravel::Result<DetailsMap> {
    let mut conversation_ids: Vec<i64> = messages.iter().map(|m| m.conversation_id).collect();
    conversation_ids.sort_unstable();
    conversation_ids.dedup();

    let mut details = DetailsMap::new();
    if !conversation_ids.is_empty() {
        let senders: HashSet<ParticipantRef> = messages.iter().map(Message::sender).collect();
        let members = Participant::query()
            .filter(
                Participant::conversation_id.is_in(conversation_ids)
                    & Participant::of_any(&senders),
            )
            .get()
            .await?;
        for member in members {
            let who = member.who();
            if let Some(meta) = member.meta {
                details.insert(who, meta);
            }
        }
    }

    let missing: Vec<ParticipantRef> = messages
        .iter()
        .map(Message::sender)
        .filter(|who| !details.contains_key(who))
        .collect();
    details.extend(participant_details(missing).await?);

    Ok(details)
}

fn with_details(participants: Vec<Participant>, details: &DetailsMap) -> Vec<ParticipantView> {
    participants
        .into_iter()
        .map(|participant| {
            let details = details.get(&participant.who()).cloned();
            ParticipantView {
                participant,
                details,
            }
        })
        .collect()
}

#[derive(Debug, db::FromRow)]
struct MembersRow {
    conversation_id: i64,
    members: i64,
    last_shown: Option<i64>,
}

/// The first [`MEMBERS_SHOWN`] members of each of these conversations, and
/// how many there are in all, by conversation.
async fn first_members(
    conversation_ids: Vec<i64>,
) -> laravel::Result<HashMap<i64, (Vec<Participant>, u64)>> {
    if conversation_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let skip = MEMBERS_SHOWN as i64 - 1;
    let rows = Sql::new(
        "SELECT c.id AS conversation_id,
                (SELECT COUNT(*) FROM chat_participants p
                  WHERE p.conversation_id = c.id) AS members,
                (SELECT p.id FROM chat_participants p
                  WHERE p.conversation_id = c.id
                  ORDER BY p.conversation_id, p.id LIMIT 1 OFFSET {skip}) AS last_shown
         FROM chat_conversations c
         WHERE c.id IN ({...conversation_ids})",
    )
    .bind("skip", skip)
    .bind_list("conversation_ids", conversation_ids)
    .query()?
    .select_as::<MembersRow>()
    .await?;

    // Whole conversations where everyone is shown, and a part of the others.
    let (large, small): (Vec<_>, Vec<_>) = rows
        .iter()
        .partition(|row| row.members > MEMBERS_SHOWN as i64);
    let small: Vec<i64> = small.iter().map(|row| row.conversation_id).collect();
    let shown = large
        .iter()
        .fold(Participant::conversation_id.is_in(small), |shown, row| {
            shown
                | (Participant::conversation_id.eq(row.conversation_id)
                    & Participant::id.le(row.last_shown.unwrap_or(0)))
        });
    let participants = Participant::query()
        .filter(shown)
        .order_by(Participant::id)
        .get()
        .await?;

    let mut members: HashMap<i64, (Vec<Participant>, u64)> = rows
        .iter()
        .map(|row| (row.conversation_id, (Vec::new(), row.members as u64)))
        .collect();
    for participant in participants {
        if let Some((shown, _)) = members.get_mut(&participant.conversation_id) {
            shown.push(participant);
        }
    }

    Ok(members)
}

async fn view(
    conversation: Conversation,
    me: &ParticipantRef,
) -> laravel::Result<ConversationView> {
    let participant = conversation.require_participation(me).await?;
    let (participants, participant_count) = first_members(vec![conversation.id])
        .await?
        .remove(&conversation.id)
        .unwrap_or_default();
    let details = member_details(&participants).await?;
    let unread_count = conversation.unread_count_as(&participant).await?;

    Ok(ConversationView {
        conversation,
        participant,
        participants: with_details(participants, &details),
        participant_count,
        unread_count,
    })
}

async fn message_views(
    messages: Vec<Message>,
    me: &ParticipantRef,
) -> laravel::Result<Vec<MessageView>> {
    let ids: Vec<i64> = messages.iter().map(|m| m.id).collect();
    let mut reactions = Message::reaction_summaries(&ids, me).await?;
    let flagged = Message::flagged_by(&ids, me).await?;
    let pinned = Message::pinned_among(&ids).await?;
    let mut mentions = Message::mentions_among(&ids).await?;
    let details = sender_details(&messages).await?;
    // Who wrote a saved message is usually not in the conversation it is in.
    let authors: HashSet<ParticipantRef> = messages
        .iter()
        .filter_map(|m| m.saved_from.as_ref().map(SavedFrom::sender))
        .collect();
    let authors = participant_details(authors).await?;
    let mut attachments = Attachment::for_messages(&ids).await?;
    let reply_counts = Message::reply_counts(&ids).await?;
    // Search pages span conversations, so previews are found per conversation.
    let mut previews = HashMap::new();
    let mut conversation_ids: Vec<i64> = messages
        .iter()
        .filter(|m| m.reply_to_id.is_some())
        .map(|m| m.conversation_id)
        .collect();
    conversation_ids.sort_unstable();
    conversation_ids.dedup();
    for conversation_id in conversation_ids {
        let conversation = Conversation::find_or_fail(conversation_id).await?;
        let replies: Vec<Message> = messages
            .iter()
            .filter(|m| m.conversation_id == conversation_id)
            .cloned()
            .collect();
        previews.extend(conversation.reply_previews(me, &replies).await?);
    }

    let mut views = Vec::with_capacity(messages.len());
    for message in messages {
        let mut files = Vec::new();
        for attachment in attachments.remove(&message.id).unwrap_or_default() {
            let url = attachment.url().await?;
            files.push(AttachmentView { attachment, url });
        }

        let reply_to = message
            .reply_to_id
            .and_then(|id| previews.get(&id).cloned());
        views.push(MessageView {
            reactions: reactions.remove(&message.id).unwrap_or_default(),
            flagged: flagged.contains(&message.id),
            sender_details: details.get(&message.sender()).cloned(),
            attachments: files,
            reply_count: reply_counts.get(&message.id).copied().unwrap_or(0),
            reply_to,
            pinned: pinned.contains(&message.id),
            mentions: mentions.remove(&message.id).unwrap_or_default(),
            saved_from_details: message
                .saved_from
                .as_ref()
                .and_then(|from| authors.get(&from.sender()).cloned()),
            message,
        });
    }
    Ok(views)
}

// ---------------------------------------------------------------- handlers

/// `GET /conversations?archived=&before=&limit=`: the user's inbox. Pass the
/// last entry's `cursor` as `before` for the next page.
async fn index<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Query(query): Query<InboxQuery>,
) -> laravel::Result<Json<Vec<InboxEntryView>>> {
    let before = query
        .before
        .map(|cursor| cursor.parse::<ConversationCursor>())
        .transpose()
        .map_err(|error| laravel::abort_with(422, format!("`before` is {error}.")))?;
    let options = InboxOptions {
        archived: query.archived,
        limit: query.limit,
        before,
    };
    let entries = inbox(&user, options).await?;

    // The members of all the listed conversations together, and one call to
    // the details hook for all of them.
    let ids: Vec<i64> = entries.iter().map(|e| e.conversation.id).collect();
    let mut members = first_members(ids).await?;
    let all: Vec<Participant> = members
        .values()
        .flat_map(|(shown, _)| shown.iter().cloned())
        .collect();
    let details = member_details(&all).await?;

    Ok(Json(
        entries
            .into_iter()
            .map(|entry| {
                let (participants, participant_count) =
                    members.remove(&entry.conversation.id).unwrap_or_default();
                InboxEntryView {
                    cursor: entry.cursor(),
                    entry,
                    participants: with_details(participants, &details),
                    participant_count,
                }
            })
            .collect(),
    ))
}

/// `POST /conversations`: starts a conversation. A direct conversation that
/// already exists is returned with `200` instead of `201`.
async fn store<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Valid(input): Valid<StoreConversation>,
) -> laravel::Result<Response> {
    let me = user.participant_ref();
    let others = named_participants(&me, &input.participant_ids)?;

    if input.direct {
        let [other] = others.as_slice() else {
            return Err(ChatError::InvalidDirectParticipants.into());
        };

        if let Some(existing) = Conversation::between(&me, other).await? {
            return Ok(Json(view(existing, &me).await?).into_response());
        }

        check_addable(&me, &others).await?;
        let conversation = Conversation::find_or_start_direct(&me, other).await?;

        return Ok(Created(view(conversation, &me).await?).into_response());
    }

    check_addable(&me, &others).await?;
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
async fn show<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<Json<ConversationView>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    Ok(Json(view(conversation, &me).await?))
}

/// `PATCH /conversations/{conversation}`: renames it or replaces its data.
/// In a group, only admins may.
async fn update_conversation<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
    Valid(input): Valid<UpdateConversation>,
) -> laravel::Result<Json<ConversationView>> {
    let me = user.participant_ref();
    let mut conversation = conversation_for(id, &me).await?;

    let changes = ConversationChanges {
        name: input.name,
        data: input.data,
    };
    conversation.update_details_as(&me, changes).await?;

    Ok(Json(view(conversation, &me).await?))
}

/// `GET /conversations/{conversation}/participants?after=&limit=`: the
/// members in the order they joined. Pass the last id as `after` for the
/// next page.
async fn members<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
    Query(query): Query<MembersQuery>,
) -> laravel::Result<Json<Vec<ParticipantView>>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    let page = ParticipantPage {
        after: query.after,
        limit: query.limit,
    };
    let participants = conversation.participants_page(page).await?;
    let details = member_details(&participants).await?;

    Ok(Json(with_details(participants, &details)))
}

/// `POST /conversations/{conversation}/participants`: with
/// `CHAT_MEMBER_REMOVAL=admins`, only admins may add people. People of
/// another kind than the user's need an
/// [`addable`](crate::ParticipantKinds::addable) rule that allows them.
async fn add_participants<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
    config: Section<ChatConfig>,
    Valid(input): Valid<AddParticipants>,
) -> laravel::Result<Json<ConversationView>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;
    let people = named_participants(&me, &input.participant_ids)?;

    check_addable(&me, &people).await?;
    conversation
        .add_participants_as(&me, &people, config.removal()?)
        .await?;

    Ok(Json(view(conversation, &me).await?))
}

/// `DELETE /conversations/{conversation}/participants/{participant}?kind=`: leaves
/// when it names the logged-in user. Removing someone else follows
/// `CHAT_MEMBER_REMOVAL`.
async fn remove_participant<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, participant_id)): Params<(i64, String)>,
    Query(query): Query<KindQuery>,
    config: Section<ChatConfig>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;
    let target = in_path(&me, participant_id, query);

    conversation
        .remove_participant_as(&me, &target, config.removal()?)
        .await?;

    Ok(NoContent)
}

/// `PUT /conversations/{conversation}/participants/{participant}/role?kind=`:
/// admins make others admins or members.
async fn set_role<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, participant_id)): Params<(i64, String)>,
    Query(query): Query<KindQuery>,
    Valid(input): Valid<SetRole>,
) -> laravel::Result<Json<ParticipantView>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;
    let target = in_path(&me, participant_id, query);

    let participant = conversation.set_role_as(&me, &target, input.role).await?;
    let mut details = member_details(std::slice::from_ref(&participant)).await?;
    let details = details.remove(&participant.who());

    Ok(Json(ParticipantView {
        participant,
        details,
    }))
}

/// `GET /conversations/{conversation}/messages?before=&limit=`: newest first,
/// each with its reactions and whether the user flagged it. Messages the user
/// deleted for themselves are left out. Pass the last id as `before` for the
/// next page.
async fn messages<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
    Query(query): Query<MessagesQuery>,
) -> laravel::Result<Json<Vec<MessageView>>> {
    let me = user.participant_ref();
    let (conversation, participant) = conversation_and_me(id, &me).await?;

    let page = MessagePage {
        before: query.before,
        limit: query.limit,
    };
    let messages = conversation.messages_as(&participant, page).await?;

    Ok(Json(message_views(messages, &me).await?))
}

/// `GET /conversations/{conversation}/messages/{message}/replies?before=&limit=`:
/// the replies to a message, newest first, paged like the messages route.
async fn replies<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, message_id)): Params<(i64, i64)>,
    Query(query): Query<MessagesQuery>,
) -> laravel::Result<Json<Vec<MessageView>>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    if conversation
        .visible_message(&me, message_id)
        .await?
        .is_none()
    {
        return Err(laravel::abort(404));
    }

    let page = MessagePage {
        before: query.before,
        limit: query.limit,
    };
    let replies = conversation.replies_for(&me, message_id, page).await?;

    Ok(Json(message_views(replies, &me).await?))
}

/// `GET /conversations/{conversation}/messages/{message}/attachments/{attachment}`:
/// sends the file to a member who can see the message: inline for images,
/// as a download otherwise. Use it when a signed link has expired.
async fn download_attachment<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, message_id, attachment_id)): Params<(i64, i64, i64)>,
) -> laravel::Result<FileResponse> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    if conversation
        .visible_message(&me, message_id)
        .await?
        .is_none()
    {
        return Err(laravel::abort(404));
    }

    Attachment::query()
        .filter(Attachment::id.eq(attachment_id) & Attachment::message_id.eq(message_id))
        .first_or_fail()
        .await?
        .response()
}

/// `GET /messages/search?q=&conversation_id=&before=&limit=`: messages the
/// user can see whose body matches `q`, newest first, across their
/// conversations or in one. Pass the last id as `before` for the next page.
/// A conversation the user is not in is a 404, as elsewhere.
async fn search<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Query(query): Query<SearchQuery>,
) -> laravel::Result<Json<Vec<MessageView>>> {
    let me = user.participant_ref();
    let mut search = MessageSearch::new(query.q).limit(query.limit);

    if let Some(id) = query.conversation_id {
        conversation_for(id, &me).await?;
        search = search.in_conversation(id);
    }
    if let Some(before) = query.before {
        search = search.before(before);
    }

    let messages = search_messages(&me, search).await?;

    Ok(Json(message_views(messages, &me).await?))
}

/// `POST /conversations/{conversation}/messages`
async fn send<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
    Valid(input): Valid<SendMessage>,
) -> laravel::Result<Created<MessageView>> {
    let me = user.participant_ref();
    let mut conversation = conversation_for(id, &me).await?;

    let mut outgoing = OutgoingMessage::text(input.body.unwrap_or_default());
    if let Some(kind) = input.kind {
        outgoing = outgoing.kind(kind);
    } else if !input.files.is_empty() {
        // Without a type, files make an `image` message when every one is
        // an image, and a `file` message otherwise.
        let all_images = input.files.iter().all(|file| {
            file.extension()
                .is_some_and(|found| INLINE_IMAGES.contains(&found))
        });
        outgoing = outgoing.kind(if all_images { "image" } else { "file" });
    }
    if let Some(data) = input.data {
        outgoing = outgoing.data(data);
    }
    if let Some(reply_to_id) = input.reply_to_id {
        outgoing = outgoing.reply_to(reply_to_id);
    }
    for file in &input.files {
        outgoing = outgoing.attach(NewAttachment::upload(file));
    }
    outgoing = outgoing.mentions(named_participants(&me, &input.mentions)?);

    let message = conversation.send(&me, outgoing).await?;
    let mut views = message_views(vec![message], &me).await?;

    Ok(Created(views.remove(0)))
}

/// `POST /conversations/{conversation}/read`
async fn mark_read<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    let (conversation, participant) = conversation_and_me(id, &me).await?;
    conversation.mark_read_as(&participant).await?;

    Ok(NoContent)
}

/// `POST /conversations/{conversation}/clear`
async fn clear<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    conversation_for(id, &me).await?.clear(&me).await?;

    Ok(NoContent)
}

/// `POST /conversations/{conversation}/archive`
async fn archive<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    conversation_for(id, &me).await?.archive(&me).await?;

    Ok(NoContent)
}

/// `DELETE /conversations/{conversation}/archive`
async fn unarchive<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    conversation_for(id, &me).await?.unarchive(&me).await?;

    Ok(NoContent)
}

/// `POST /conversations/{conversation}/messages/{message}/reactions`
async fn react<U: Authenticatable + Messageable>(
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
async fn unreact<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, message_id, reaction)): Params<(i64, i64, String)>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;
    let message = message_in(&conversation, message_id).await?;

    message.unreact(&me, &reaction).await?;

    Ok(NoContent)
}

/// `PATCH /conversations/{conversation}/messages/{message}`: the sender
/// replaces the message's `body`.
async fn edit_message<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, message_id)): Params<(i64, i64)>,
    Valid(input): Valid<EditMessage>,
) -> laravel::Result<Json<MessageView>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;
    let mut message = message_in(&conversation, message_id).await?;
    message.decrypt()?;

    message.edit(&me, input.body).await?;
    let mut views = message_views(vec![message], &me).await?;

    Ok(Json(views.remove(0)))
}

/// `POST /conversations/{conversation}/messages/{message}/unsend`: the
/// sender unsends the message for everyone.
async fn unsend_message<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, message_id)): Params<(i64, i64)>,
) -> laravel::Result<NoContent> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    message_in(&conversation, message_id)
        .await?
        .unsend(&me)
        .await?;

    Ok(NoContent)
}

/// `DELETE /conversations/{conversation}/messages/{message}`: deletes the
/// message for the logged-in user only. Everyone else still sees it.
async fn delete_message<U: Authenticatable + Messageable>(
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
async fn restore_message<U: Authenticatable + Messageable>(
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

/// `POST /conversations/{conversation}/messages/{message}/save`: copies the
/// message to the logged-in user's conversation with themselves, and returns
/// the copy.
async fn save_message<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, message_id)): Params<(i64, i64)>,
) -> laravel::Result<Created<MessageView>> {
    let me = user.participant_ref();
    let conversation = conversation_for(id, &me).await?;

    let copy = message_in(&conversation, message_id)
        .await?
        .save_to_notes(&me)
        .await?;
    let mut views = message_views(vec![copy], &me).await?;

    Ok(Created(views.remove(0)))
}

/// `POST /conversations/{conversation}/messages/{message}/flag`, with an
/// optional `reason`: reports the message. Flagging twice keeps the first
/// report; flagging your own message is a `422`.
async fn flag<U: Authenticatable + Messageable>(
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
async fn unflag<U: Authenticatable + Messageable>(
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
