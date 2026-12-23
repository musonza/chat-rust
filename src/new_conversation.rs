use crate::models::conversation::clean_name;
use crate::tables;
use laravel::db;
use laravel::model::create;

use crate::events::{ConversationStarted, ParticipantsJoined};
use crate::{
    ChatConfig, ChatError, Conversation, ConversationPage, Messageable, ParticipantRef, Role,
};

/// Starts a conversation:
///
/// ```ignore
/// let group = NewConversation::group([&alice, &bob, &carol]).name("Trip").start().await?;
/// let dm = NewConversation::direct(&alice, &bob).start().await?;
/// ```
#[derive(Clone, Debug)]
pub struct NewConversation {
    participants: Vec<ParticipantRef>,
    direct: bool,
    private: bool,
    name: Option<String>,
    data: Option<serde_json::Value>,
    creator: Option<ParticipantRef>,
}

impl NewConversation {
    /// A group conversation, which can gain and lose members later.
    pub fn group<I, M>(participants: I) -> Self
    where
        I: IntoIterator<Item = M>,
        M: Messageable,
    {
        Self {
            participants: participants
                .into_iter()
                .map(|p| p.participant_ref())
                .collect(),
            direct: false,
            private: true,
            name: None,
            data: None,
            creator: None,
        }
    }

    /// A direct conversation between two participants. There can be only one
    /// per pair, which the database enforces. Give the same participant twice
    /// for a conversation with themselves, to keep notes in: it has one
    /// member, and there is one per participant.
    pub fn direct(a: &impl Messageable, b: &impl Messageable) -> Self {
        Self {
            participants: vec![a.participant_ref(), b.participant_ref()],
            direct: true,
            private: true,
            name: None,
            data: None,
            creator: None,
        }
    }

    /// Who starts the conversation. They are added if missing, and become
    /// its first admin in a group.
    pub fn created_by(mut self, who: &impl Messageable) -> Self {
        let who = who.participant_ref();

        if !self.participants.contains(&who) {
            self.participants.insert(0, who.clone());
        }

        self.creator = Some(who);
        self
    }

    /// A display name, usually for a group.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Makes the conversation public, so it is listed by [`Conversation::public`].
    pub fn public(mut self) -> Self {
        self.private = false;
        self
    }

    /// Free-form JSON stored on the conversation, such as a topic or an icon.
    pub fn data(mut self, data: serde_json::Value) -> Self {
        self.data = Some(data);
        self
    }

    /// Creates the conversation and its participants in one transaction, then
    /// dispatches [`ConversationStarted`] and broadcasts [`ParticipantsJoined`].
    ///
    /// # Errors
    ///
    /// [`ChatError::NoParticipants`] with nobody to add,
    /// [`ChatError::InvalidDirectParticipants`] for a direct conversation
    /// [created by](Self::created_by) someone who isn't in it,
    /// [`ChatError::NameTooLong`] for a name of more than 255 characters, and
    /// [`ChatError::DirectConversationExists`] when that pair already has one.
    pub async fn start(self) -> laravel::Result<Conversation> {
        let mut people = self.participants.clone();
        people.sort();
        people.dedup();

        if people.is_empty() {
            return Err(ChatError::NoParticipants.into());
        }

        laravel::config()
            .section::<ChatConfig>()
            .check_data_size(self.data.as_ref())?;
        let name = clean_name(self.name)?;

        let found = crate::participants::check(&people).await?;

        let direct_key = if self.direct {
            // The pair as given, which is the same participant twice in a
            // conversation with themselves. `created_by` adds a third entry
            // for someone outside the pair.
            let [a, b] = self.participants.as_slice() else {
                return Err(ChatError::InvalidDirectParticipants.into());
            };

            let key = Conversation::direct_key_for(a, b);

            if let Some(existing) =
                Conversation::first_where(Conversation::direct_key.eq(&key)).await?
            {
                return Err(ChatError::DirectConversationExists {
                    conversation_id: existing.id,
                }
                .into());
            }

            Some(key)
        } else {
            None
        };

        let result = tables::transaction(async |_| {
            let conversation = create!(Conversation {
                name: name.clone(),
                private: self.private,
                direct_key: direct_key.clone(),
                data: self.data.clone(),
            })
            .await?;

            // Keep the order the caller gave, without duplicates.
            let mut ordered: Vec<ParticipantRef> = Vec::new();
            for who in &self.participants {
                if !ordered.contains(who) {
                    ordered.push(who.clone());
                }
            }

            conversation.insert_participants(&ordered, &found).await?;

            if let (Some(creator), false) = (&self.creator, self.direct) {
                conversation.write_role(creator, Role::Admin).await?;
            }

            Ok((conversation, ordered))
        })
        .await;

        let (conversation, added) = match result {
            Ok(done) => done,
            // Another request created the same direct conversation first.
            Err(error) if direct_key.is_some() && db::is_unique_violation(&error) => {
                let key = direct_key.unwrap();
                let existing = Conversation::first_where(Conversation::direct_key.eq(key)).await?;
                let conversation_id = existing.map(|c| c.id).unwrap_or_default();

                return Err(ChatError::DirectConversationExists { conversation_id }.into());
            }
            Err(error) => return Err(error),
        };

        ConversationStarted {
            conversation_id: conversation.id,
        }
        .dispatch()
        .await?;
        crate::broadcasting::dispatch_people(&added, |participants| ParticipantsJoined {
            conversation_id: conversation.id,
            participants,
            channel_version: conversation.channel_version,
            previous_channel_version: conversation.channel_version,
        })
        .await?;

        Ok(conversation)
    }
}

impl Conversation {
    /// The direct conversation between two participants, started if needed.
    /// Give the same participant twice for their conversation with themselves.
    pub async fn find_or_start_direct(
        a: &impl Messageable,
        b: &impl Messageable,
    ) -> laravel::Result<Conversation> {
        if let Some(existing) = Conversation::between(a, b).await? {
            return Ok(existing);
        }

        match NewConversation::direct(a, b).start().await {
            Ok(conversation) => Ok(conversation),
            Err(error) => match Conversation::between(a, b).await? {
                Some(existing) => Ok(existing),
                None => Err(error),
            },
        }
    }

    /// Public conversations, newest activity first, a page at a time.
    pub async fn public(page: ConversationPage) -> laravel::Result<Vec<Conversation>> {
        let mut listed = Conversation::private.eq(false);
        if let Some(cursor) = page.before {
            listed &= cursor.rest()?;
        }

        Conversation::query()
            .filter(listed)
            .order_by(Conversation::last_message_at.desc())
            .order_by(Conversation::id.desc())
            .limit(page.limit)
            .get()
            .await
    }
}
