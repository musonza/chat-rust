use laravel::config::Config;
use laravel::config::app::Environment;
use laravel::foundation::ApplicationBuilder;
use laravel::{Application, inertia, model};
use musonza_chat::participants::by_anyone;
use musonza_chat::{
    ChatServiceProvider, RefreshParticipantMeta, RegistersBots, RegistersParticipantKinds, RegistersUnreadNotifier,
};

use crate::chat::{self, Ada};
use crate::config::services::Demo;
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
            app.chat_participants()
                .kind("user", chat::users)
                .kind("bot", chat::bots)
                // Not people from another visitor's copy of the demo.
                .addable("user", chat::addable_users)
                // Without this, users can only add other users. Every user
                // may see who Ada is, so anyone can start a chat with her or
                // add her to a group.
                .addable("bot", by_anyone());
            let ada = Ada::from_config(app.config());
            app.chat_bots().add(ada);
            app.chat_notify_unread(chat::notify);
        })
        .booted(|app| async move { refuse_unguarded_hosting(app.config()) })
        .with_schedule(|schedule, config| {
            // Keep the names and avatars stored with each membership fresh.
            schedule.job(RefreshParticipantMeta::default()).daily();
            // A public demo starts fresh every day (see DEPLOY.md).
            if config.get::<Demo>().is_some_and(|demo| demo.reset_daily) {
                schedule
                    .command("migrate:fresh --force --seed")
                    .name("reset demo")
                    .daily_at("04:00");
            }
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .api(routes::api::routes)
                .channels(routes::channels::routes)
                .health("/up");
        })
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
            });
        })
}

/// Anyone can sign in as anyone here, so the demo runs only on a developer's
/// machine, or with the guards for strangers on.
fn refuse_unguarded_hosting(config: &Config) -> laravel::Result<()> {
    let env = &config.app.env;
    if matches!(env, Environment::Local | Environment::Testing) || config.section::<Demo>().public {
        return Ok(());
    }

    Err(laravel::abort_with(
        500,
        format!(
            "This is a demo: anyone can sign in as anyone, without a password. It won't start with APP_ENV={env} \
             unless DEMO_PUBLIC=true. On your own machine, copy .env.example to .env, which sets APP_ENV=local. To \
             host it, see DEPLOY.md."
        ),
    ))
}

pub fn create() -> Application {
    configure().create()
}
