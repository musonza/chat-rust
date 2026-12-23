use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::http::NoContent;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::str;
use laravel::validation::{ValidRequest, invalid};
use serde_json::{Value, json};

use crate::http::guards::hash_token;
use crate::models::{Device, User};

#[laravel::input]
#[validate(anyone)]
pub struct SignIn {
    #[validate(required, email)]
    email: String,
    #[validate(required)]
    password: Password,
    #[validate(required, max_length(255))]
    device_name: String,
}

/// Checks the password and answers with a token, shown only this once.
pub async fn store(auth: Auth<User>, form: ValidRequest<SignIn>) -> laravel::Result<Json<Value>> {
    // By email too, since a mobile network can put thousands of people behind
    // one address.
    let key = format!("sign-in:{}|{}", form.email.to_lowercase(), form.request().ip());
    rate_limit::attempt(&key, Limit::per_minute(5)).await??;

    let Some(user) = auth.validate(&form.email, &form.password).await? else {
        invalid!(email => "These credentials do not match our records.");
    };

    let token = str::random(40);
    create!(Device {
        user_id: user.id,
        name: &form.device_name,
        token_hash: hash_token(&token),
    })
    .await?;

    Ok(Json(json!({ "token": token, "user_id": user.id.to_string() })))
}

#[laravel::input]
#[validate(authenticated)]
pub struct PushId {
    #[validate(required, max_length(4096))]
    push_id: String,
}

/// Remembers where to send this phone's push notifications.
pub async fn update(form: ValidRequest<PushId>) -> laravel::Result<NoContent> {
    let mut device = current(form.request())?;

    // A phone keeps its id when someone else signs in on it.
    Device::query()
        .filter(Device::push_id.eq(&form.push_id) & Device::id.ne(device.id))
        .update()
        .push_id(None::<String>)
        .await?;
    update!(device {
        push_id: Some(form.push_id.clone())
    })
    .await?;

    Ok(NoContent)
}

/// Signs this phone out. Its token stops working and it gets no more pushes.
pub async fn destroy(request: Request) -> laravel::Result<NoContent> {
    current(&request)?.delete().await?;

    Ok(NoContent)
}

/// The device whose token the request carries, from the guard.
fn current(request: &Request) -> laravel::Result<Device> {
    request
        .extension::<Device>()
        .cloned()
        .ok_or_else(|| laravel::abort(401))
}
