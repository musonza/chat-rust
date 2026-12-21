use laravel::inertia::{self, Props, props};
use laravel::prelude::*;

use crate::config::services::Demo;

pub struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        Ok(props! {
            name => laravel::config().app.name.clone(),
            // The chat screen sends placeholders instead of files when on.
            public_demo => laravel::config().get::<Demo>().is_some_and(|demo| demo.public),
            status => request.session().ok().and_then(|session| session.get::<String>("status")),
        })
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}
