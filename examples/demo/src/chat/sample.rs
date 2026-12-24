//! Writes a visitor's own copy of the sample chats (`DEMO_PRIVATE_COPIES`).
//!
//! The seeder in `database/seeders/mod.rs` makes the same chats through the
//! package's API, which is how an app should do it. Each send then
//! broadcasts, queues an unread email and may wake Ada, which with an API
//! key is a paid answer. For every visitor that is too much, so this writes
//! the rows as they are after all that. `tests/private_copies.rs` compares
//! the two.

use laravel::hash::PasswordHash;
use laravel::model::{self, create, row, update};
use laravel::{db, str};
use musonza_chat::{Conversation, Mention, Message, MessagePin, Messageable, Participant, ParticipantRef};
use serde_json::Value;

use super::ada::{HELP, ada};
use super::details::user_details;
use crate::models::{DemoCopy, User};

/// The sample people: name and email.
pub const PEOPLE: [(&str, &str); 4] = [
    ("Alice Moyo", "alice@example.com"),
    ("Bob Ncube", "bob@example.com"),
    ("Carol Dube", "carol@example.com"),
    ("Dan Sibanda", "dan@example.com"),
];

/// Someone in a sample chat, with the details stored with their membership,
/// which the package keeps for people but not for bots.
type Member = (ParticipantRef, Option<Value>);

/// Makes a new copy, and returns it with its people, in the order of
/// [`PEOPLE`].
// The repository's clippy.toml refuses it for the package's own tables, which
// can be on another connection. The demo keeps everything on one.
#[allow(clippy::disallowed_methods)]
pub async fn make_copy() -> laravel::Result<(DemoCopy, Vec<User>)> {
    model::without_events(db::transaction(async |_| {
        let copy = create!(DemoCopy { code: str::random(40) }).await?;

        let mut people = Vec::new();
        for (name, email) in PEOPLE {
            let user = create!(User {
                name: name,
                email: email.replace('@', &format!("+{}@", copy.id)),
                // Stored as it is, not hashed, so no password matches it. The
                // mobile sign-in takes an email and a password, and must not
                // get into a visitor's copy.
                password: PasswordHash::from("!"),
                demo_copy_id: Some(copy.id),
            })
            .await?;
            people.push(user);
        }
        write_chats(&people).await?;

        Ok((copy, people))
    }))
    .await
}

async fn write_chats(people: &[User]) -> laravel::Result<()> {
    let members: Vec<Member> = people
        .iter()
        .map(|user| (user.participant_ref(), Some(user_details(user))))
        .collect();
    let [alice, bob, carol, dan] = &members[..] else {
        unreachable!()
    };
    let ada = &(ada(), None);

    let mut team = Chat::start(Some("Launch team"), &[alice, bob, carol, dan, ada]).await?;
    Participant::query()
        .filter(Participant::conversation_id.eq(team.conversation.id) & Participant::of(&alice.0))
        .update()
        .role("admin")
        .await?;
    let live = team.say(alice, "Morning all! The chat demo is live.", None).await?;
    create!(MessagePin {
        conversation_id: live.conversation_id,
        message_id: live.id,
        pinned_by_type: alice.0.kind.as_str(),
        pinned_by_id: alice.0.id.to_string(),
    })
    .await?;
    let question = team.say(bob, "Nice. Can I edit messages now?", None).await?;
    team.say(
        carol,
        "Yes, hover one of yours, or tap the ⋯ beside it. You can unsend too.",
        Some(question.id),
    )
    .await?;
    team.say(bob, "Found it, thanks!", Some(question.id)).await?;
    let request = team
        .say(carol, "@Alice can you share the launch checklist?", None)
        .await?;
    create!(Mention {
        conversation_id: request.conversation_id,
        message_id: request.id,
        messageable_type: alice.0.kind.as_str(),
        messageable_id: alice.0.id.to_string(),
    })
    .await?;
    team.say(dan, "@ada what can you do?", None).await?;
    team.say(ada, HELP, None).await?;
    team.finish().await?;

    let mut dm = Chat::start(None, &[alice, bob]).await?;
    dm.say(bob, "Lunch at 1?", None).await?;
    dm.say(alice, "Sounds good 👍", None).await?;
    dm.finish().await?;

    Chat::start(None, &[alice, ada]).await?;

    Ok(())
}

struct Chat {
    conversation: Conversation,
    /// The last message, and the last one of each sender.
    last: Option<Message>,
    read: Vec<(ParticipantRef, i64)>,
}

impl Chat {
    /// A group with a name, or without one a direct conversation.
    async fn start(name: Option<&str>, members: &[&Member]) -> laravel::Result<Self> {
        let direct_key = match (name, members) {
            (None, [(a, _), (b, _)]) => Some(Conversation::direct_key_for(a, b)),
            _ => None,
        };
        let conversation = create!(Conversation {
            name: name.map(str::to_owned),
            private: true,
            direct_key: direct_key,
        })
        .await?;

        let now = laravel::now().timestamp();
        Participant::insert(members.iter().map(|(who, details)| {
            row!(Participant {
                conversation_id: conversation.id,
                messageable_type: who.kind.as_str(),
                messageable_id: who.id.to_string(),
                meta: details.clone(),
                meta_refreshed_at: details.as_ref().map(|_| now),
            })
        }))
        .await?;

        Ok(Self {
            conversation,
            last: None,
            read: Vec::new(),
        })
    }

    async fn say(&mut self, (who, _): &Member, body: &str, reply_to: Option<i64>) -> laravel::Result<Message> {
        let message = create!(Message {
            conversation_id: self.conversation.id,
            sender_type: who.kind.as_str(),
            sender_id: who.id.to_string(),
            kind: "text",
            body: body,
            reply_to_id: reply_to,
        })
        .await?;
        self.read.retain(|(reader, _)| reader != who);
        self.read.push((who.clone(), message.id));
        self.last = Some(message.clone());

        Ok(message)
    }

    /// Moves the conversation to its last message, and each sender's reading
    /// position to theirs.
    async fn finish(mut self) -> laravel::Result<()> {
        let conversation = &mut self.conversation;
        if let Some(last) = &self.last {
            update!(conversation {
                last_message_id: last.id,
                last_message_at: last.created_at,
            })
            .await?;
        }
        for (who, message_id) in &self.read {
            Participant::query()
                .filter(Participant::conversation_id.eq(conversation.id) & Participant::of(who))
                .update()
                .last_read_message_id(Some(*message_id))
                .await?;
        }

        Ok(())
    }
}
