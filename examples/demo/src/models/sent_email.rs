use laravel::model::model;
use laravel::time::Timestamp;

/// An unread notification email, kept in the database instead of sent, so
/// the demo's mailbox page can show what offline people would get.
#[model]
pub struct SentEmail {
    pub id: u64,
    pub user_id: u64,
    pub conversation_id: i64,
    pub subject: String,
    pub body: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
