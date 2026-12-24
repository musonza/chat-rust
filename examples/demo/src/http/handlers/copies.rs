use laravel::auth::Auth;
use laravel::cookie::Cookie;
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};

use crate::chat::sample::{self, PEOPLE};
use crate::config::services::Demo;
use crate::models::{DemoCopy, User};

/// DEMO ONLY, don't copy: signs the visitor in as one of the sample people,
/// such as `alice`, in a copy of the demo of their own. Makes the copy if
/// their browser isn't in one yet.
pub async fn store(auth: Auth<User>, Params(name): Params<String>, request: Request) -> laravel::Result<Response> {
    let config = laravel::config();
    let demo = config.section::<Demo>();
    let Some(index) = PEOPLE
        .iter()
        .position(|(_, email)| email.split('@').next() == Some(name.as_str()))
        .filter(|_| demo.has_private_copies())
    else {
        return Err(laravel::abort(404));
    };

    let (copy, people) = match DemoCopy::of(&request).await? {
        Some(copy) => {
            let people = people_of(Some(copy.id)).await?;
            (Some(copy), people)
        }
        None if may_make_copy(demo, &request).await? => {
            let (copy, people) = sample::make_copy().await?;
            (Some(copy), people)
        }
        None => (None, people_of(None).await?),
    };
    let Some(user) = people.get(index) else {
        return Err(laravel::abort_with(503, "The demo has no sample people yet."));
    };
    auth.login(user).await?;

    Ok(match copy {
        Some(copy) => Redirect::to("/chat").with_cookie(cookie(copy)).into_response(),
        None => Redirect::to("/chat")
            .with(
                "status",
                "The demo is busy, so you're sharing these chats with other visitors for now.",
            )
            .into_response(),
    })
}

/// The link to a copy, for a second browser or a friend: puts the browser in
/// that copy, to pick someone to be.
pub async fn show(auth: Auth<User>, Params(code): Params<String>) -> laravel::Result<Response> {
    let me = auth.user().await?;
    let Some(copy) = DemoCopy::with_code(&code).await? else {
        return Ok(Redirect::to("/login")
            .with(
                "status",
                "That link no longer works, because the demo starts fresh every day. Pick someone to start again.",
            )
            .into_response());
    };

    if let Some(me) = me {
        if me.demo_copy_id == Some(copy.id) {
            return Ok(Redirect::to("/chat")
                .with(
                    "status",
                    format!(
                        "You're already {} in this browser. Open the link in an incognito window or another browser \
                         to be someone else.",
                        me.name
                    ),
                )
                .into_response());
        }
        auth.logout().await?;
    }

    Ok(Redirect::to("/login").with_cookie(cookie(copy)).into_response())
}

fn cookie(copy: DemoCopy) -> Cookie {
    Cookie::new(DemoCopy::COOKIE, copy.code).max_age(1.days())
}

async fn people_of(copy_id: Option<u64>) -> laravel::Result<Vec<User>> {
    User::query()
        .filter(User::in_copy(copy_id))
        .order_by(User::id)
        .get()
        .await
}

async fn may_make_copy(demo: &Demo, request: &Request) -> laravel::Result<bool> {
    if DemoCopy::query().count().await? >= demo.max_copies {
        return Ok(false);
    }

    let key = format!("demo-copies:{}", request.ip_network());
    let limit = Limit::per_hour(demo.copies_per_hour.max(1));
    Ok(rate_limit::attempt(&key, limit).await?.is_ok())
}
