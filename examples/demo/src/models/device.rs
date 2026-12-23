use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct Device {
    pub id: u64,
    pub user_id: u64,
    pub name: String,
    #[serde(skip)]
    pub token_hash: String,
    #[serde(skip)]
    pub push_id: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
