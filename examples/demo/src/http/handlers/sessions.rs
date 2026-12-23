use laravel::auth::Auth;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::json;

use crate::models::User;

/// DEMO ONLY, don't copy: the sign-in page lists everyone, to pick a person
/// from. A real app uses the starter kit's login.
#[laravel::auth::page(login)]
pub async fn create() -> laravel::Result<Page> {
    let users = User::query().order_by(User::id).get().await?;
    let people: Vec<_> = users
        .iter()
        .map(|user| json!({ "id": user.id, "name": user.name, "email": user.email }))
        .collect();

    Ok(inertia::render("Login", props! { users => people }))
}

/// DEMO ONLY, don't copy: signs the visitor in as whoever they picked, with no
/// password or any other check.
pub async fn store(auth: Auth<User>, Params(id): Params<u64>) -> laravel::Result<Redirect> {
    let user = User::find_or_fail(id).await?;
    auth.login(&user).await?;

    Ok(Redirect::to("/chat"))
}

pub async fn destroy(auth: Auth<User>) -> laravel::Result<Redirect> {
    auth.logout().await?;

    Ok(Redirect::to("/login"))
}
