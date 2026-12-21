use laravel::foundation::ApplicationBuilder;
use laravel::{Application, inertia, model};
use musonza_chat::{ChatServiceProvider, ParticipantDetails, RegistersBots, RegistersUnreadNotifier, details_fn};

use crate::chat::{self, Ada};
use crate::http::middleware::HandleInertiaRequests;
use crate::models::User;
use crate::routes;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_schema(laravel::db::schema!("database/schema"))
        .with_providers(|providers| {
            providers.add(ChatServiceProvider);
        })
        .with_services(|app| {
            app.instance_as::<dyn ParticipantDetails>(details_fn(chat::details));
            let ada = Ada::from_config(app.config());
            app.chat_bots().add(ada);
            app.chat_notify_unread(chat::notify);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .channels(routes::channels::routes)
                .health("/up");
        })
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
            });
        })
}

pub fn create() -> Application {
    configure().create()
}
