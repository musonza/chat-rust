use laravel::auth::{Authenticate, RedirectIfAuthenticated};
use laravel::prelude::*;

use crate::http::handlers::{chat, copies, mailbox, sessions};
use crate::http::middleware::PublicDemo;
use crate::models::User;

pub fn routes(route: &mut Router) {
    route.get("/", async || Redirect::to("/chat"));

    // DEMO ONLY, don't copy: this signs anyone in as anyone, with no password.
    // A real app uses the starter kit's login.
    route.middleware(RedirectIfAuthenticated).group(|route| {
        route.get("/login", sessions::create);
        route.post("/login/{user}", sessions::store);
        route.post("/copies/{name}", copies::store);
    });

    // Not only for guests: someone signed in may open a link too.
    route.get("/join/{code}", copies::show);

    route.middleware(Authenticate).group(|route| {
        route.get("/chat", chat::show);
        route.get("/mailbox", mailbox::index);
        route.post("/logout", sessions::destroy);

        // The package's JSON API, acting as the logged-in user, behind the
        // session and its CSRF protection. `PublicDemo` adds the guards for
        // a demo strangers can use, when `DEMO_PUBLIC` is on.
        route.prefix("/api/chat").middleware(PublicDemo).group(|route| {
            musonza_chat::http::routes::<User>(route);
        });
    });

    route.fallback(async || laravel::abort(404));
}
