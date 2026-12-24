use laravel::auth::Auth;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::json;

use crate::chat::sample::PEOPLE;
use crate::config::services::Demo;
use crate::models::{DemoCopy, User};

/// DEMO ONLY, don't copy: the sign-in page lists everyone, to pick a person
/// from. A real app uses the starter kit's login.
#[laravel::auth::page(login)]
pub async fn create(request: Request) -> laravel::Result<Page> {
    let private = laravel::config().section::<Demo>().has_private_copies();
    let copy = DemoCopy::of(&request).await?;

    let people: Vec<_> = if private && copy.is_none() {
        // Nobody to sign in as until the visitor picks someone, which makes
        // their copy, so bots that only look at the page don't make any.
        PEOPLE
            .iter()
            .map(|(name, email)| {
                let key = email.split('@').next();
                json!({ "name": name, "email": email, "sign_in": format!("/copies/{}", key.unwrap_or_default()) })
            })
            .collect()
    } else {
        User::query()
            .filter(User::in_copy(copy.as_ref().map(|copy| copy.id)))
            .order_by(User::id)
            .get()
            .await?
            .iter()
            .map(|user| {
                json!({
                    "name": user.name,
                    "email": user.shown_email(),
                    "sign_in": format!("/login/{}", user.id),
                })
            })
            .collect()
    };

    Ok(inertia::render(
        "Login",
        props! {
            users => people,
            // Whether visitors have copies of their own, and this one is in one.
            private => private,
            joined => copy.is_some(),
        },
    ))
}

/// DEMO ONLY, don't copy: signs the visitor in as whoever they picked, with no
/// password. It checks only that they pick from their own copy of the demo.
pub async fn store(auth: Auth<User>, Params(id): Params<u64>, request: Request) -> laravel::Result<Redirect> {
    let copy = DemoCopy::of(&request).await?;
    let user = User::query()
        .filter(User::id.eq(id) & User::in_copy(copy.map(|copy| copy.id)))
        .first()
        .await?;
    // The page may be from before the daily reset.
    let Some(user) = user else {
        return Ok(Redirect::to("/login"));
    };
    auth.login(&user).await?;

    Ok(Redirect::to("/chat"))
}

pub async fn destroy(auth: Auth<User>) -> laravel::Result<Redirect> {
    auth.logout().await?;

    Ok(Redirect::to("/login"))
}
