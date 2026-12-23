use laravel::auth::Authenticate;
use laravel::broadcast::Channels;
use laravel::cookie::EncryptCookies;
use laravel::http::middleware::Throttle;
use laravel::prelude::*;
use laravel::session::StartSession;

use crate::http::guards::ApiTokens;
use crate::http::handlers::devices;
use crate::http::middleware::PublicDemo;
use crate::models::User;

pub fn routes(route: &mut Router) {
    route.prefix("/mobile").group(|route| {
        // `auth.validate` needs a session, which API routes don't have.
        route
            .middleware((
                Throttle::per_minute(60).bucket("sign-in"),
                EncryptCookies::default(),
                StartSession,
            ))
            .group(|route| {
                route.post("/devices", devices::store);
            });

        route.middleware(Authenticate::via::<ApiTokens>()).group(|route| {
            route.put("/devices/current", devices::update);
            route.delete("/devices/current", devices::destroy);

            route.prefix("/chat").middleware(PublicDemo).group(|route| {
                musonza_chat::http::routes::<User>(route);
            });

            // Who may listen to which channel, for clients with a token.
            let mut channels = Channels::default();
            musonza_chat::broadcasting::channels::<User>(&mut channels);
            route.post("/broadcasting/auth", channels);
        });
    });
}
