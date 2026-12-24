use laravel::http::Request;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::config::services::Demo;

/// A visitor's own copy of the sample people and chats, when
/// [`Demo::has_private_copies`] says so. `chat::sample` makes them.
#[model]
pub struct DemoCopy {
    pub id: u64,
    /// Whoever has this can join the copy. Long and random, unlike the id,
    /// which the daily reset starts again from 1.
    #[serde(skip)]
    pub code: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl DemoCopy {
    /// The cookie that keeps the code of the copy a browser is in.
    pub const COOKIE: &str = "demo_copy";

    /// The copy with this code, unless private copies are off.
    pub async fn with_code(code: &str) -> laravel::Result<Option<Self>> {
        if !laravel::config().section::<Demo>().has_private_copies() {
            return Ok(None);
        }

        Self::first_where(Self::code.eq(code)).await
    }

    /// The copy the visitor's browser is in, if it still exists.
    pub async fn of(request: &Request) -> laravel::Result<Option<Self>> {
        match request.cookie(Self::COOKIE) {
            Some(code) => Self::with_code(&code).await,
            None => Ok(None),
        }
    }
}
