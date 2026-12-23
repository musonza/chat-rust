use laravel::auth::RequestGuard;
use laravel::container::singleton;
use laravel::prelude::*;
use sha2::{Digest, Sha256};

use crate::models::{Device, User};

/// What is stored for a token, so a leaked database doesn't leak logins.
pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token))
}

#[singleton]
pub struct ApiTokens;

impl RequestGuard for ApiTokens {
    type User = User;

    async fn user(&self, request: &mut Request) -> laravel::Result<Option<User>> {
        let Some(token) = request.bearer_token() else {
            return Ok(None);
        };
        let Some(device) = Device::first_where(Device::token_hash.eq(hash_token(token))).await? else {
            return Ok(None);
        };
        let user = User::find(device.user_id).await?;
        request.extensions_mut().insert(device); // for the handlers below
        Ok(user)
    }
}
