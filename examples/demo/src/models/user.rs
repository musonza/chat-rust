use laravel::auth::{Authenticatable, RememberToken};
use laravel::db::Condition;
use laravel::hash::PasswordHash;
use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;
use musonza_chat::{Messageable, ParticipantRef};

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: u64,
    pub name: String,
    pub email: String,
    pub email_verified_at: Option<Timestamp>,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    /// The [`DemoCopy`](crate::models::DemoCopy) they belong to. `None` for
    /// the people everyone shares.
    #[serde(skip)]
    pub demo_copy_id: Option<u64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl User {
    /// The people of one copy of the demo, or with `None` the shared ones.
    pub fn in_copy(copy_id: Option<u64>) -> Condition {
        match copy_id {
            Some(id) => User::demo_copy_id.eq(id),
            None => User::demo_copy_id.is_null(),
        }
    }

    /// Their email as the demo shows it: `alice@example.com`, also for the
    /// Alice of copy 7, who is stored as `alice+7@example.com`.
    pub fn shown_email(&self) -> String {
        match (self.email.split_once('+'), self.email.split_once('@')) {
            (Some((name, _)), Some((_, domain))) => format!("{name}@{domain}"),
            _ => self.email.clone(),
        }
    }
}

/// Users take part in chats as `user:{id}`.
impl Messageable for User {
    fn participant_ref(&self) -> ParticipantRef {
        ParticipantRef::new("user", self.id)
    }
}

#[factory(User)]
pub struct UserFactory;

impl UserFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<User> {
        create!(User {
            name: fake.name(),
            email: fake.unique().email(),
            email_verified_at: laravel::now(),
            password: "password",
        })
    }
}
