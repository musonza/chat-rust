# musonza-chat demo

A full-stack Laravel for Rust application with an Inertia + React + TypeScript + Tailwind frontend, built to demonstrate the `musonza-chat` crate in the repository root (a path dependency). It is its own Cargo workspace. See README.md for what it shows and how to run it.

## Project Layout

- `src/app.rs` — Application configuration (`Application::configure()`), migrations, auth, routing, and middleware. Refuses to boot outside `local` and `testing` unless `DEMO_PUBLIC` is on, because sign-in has no password.
- `src/routes/` — Route definitions (`web.rs`, `channels.rs`, and `api.rs` for the app in `examples/mobile`, behind the token guard in `src/http/guards.rs`).
- `src/http/handlers/` — Request handlers organized by resource.
- `src/http/middleware/` — Application middleware (including `HandleInertiaRequests`, and `PublicDemo`, the `DEMO_PUBLIC` guards on the chat API: no uploads, masked profanity, rate limits).
- `src/models/` — Database models and factories.
- `src/chat/` — The chat setup: Ada the bot (canned, or Claude in `claude.rs` when `ANTHROPIC_API_KEY` is set) and her tools in `tools.rs`, which read as the asker, the participant details hook, the private copies of the sample chats (`sample.rs`, which must match the seeder), and the unread notifier, which files emails as `SentEmail` rows for the mailbox page and sends push notifications (`push.rs`) when Firebase is set up. The mobile files also appear in `docs/src/getting-started/mobile-apps.md`; change both.
- `src/config/` — Application configuration structs (`services.rs` has Ada's `ADA_*` settings, `DEMO_RESET_DAILY`, which `app.rs` schedules, and the `DEMO_PUBLIC` and `DEMO_PRIVATE_COPIES` settings).
- `DEPLOY.md` — Hosting steps; the app builds with both SQLite (local) and Postgres (hosted) drivers.
- `src/console/` — Console commands.
- `src/events/` & `src/listeners/` — Application events and listeners.
- `database/migrations/` — Database migrations.
- `resources/js/pages/` — Inertia React page components; `resources/js/components/` — the chat UI's parts.
- `tests/` — Feature and direct component tests (`#[laravel::test]`).

## Commands

- Run tests: `cargo test` (filter by name, e.g. `cargo test posts`)
- Run app commands: `laravel <command>` (e.g. `laravel route:list`, `laravel list`, `laravel migrate`), or `cargo run -- <command>` if the `laravel` CLI is not installed
- Lint Rust: `cargo clippy --all-targets`
- Format Rust: `cargo fmt`
- Typecheck frontend: `npm run types:check`
- Lint/format frontend: `npm run check` / `npm run check:fix`
- Build frontend assets: `npm run build` (or `npm run build:ssr` for SSR)

## Conventions

- People belong to a private copy of the demo (`User::demo_copy_id`) or are shared (`None`). Anything that lists people, or lets someone reach a person by id, must filter with `User::in_copy`.
- Check the installed framework docs first. Never guess Laravel for Rust APIs from Laravel PHP or other Rust frameworks—read the `laravel-rust` source in `~/.cargo/registry` for the installed version.
- Check sibling files before adding new code and match the application's existing patterns. Be disciplined about creating new folders—organize cleanly by domain, keep a model's factory and policy in the same file as the model, and group small sets of events or listeners together rather than splitting every type into its own file.
- Keep handlers lean and resource-oriented, using standard CRUD actions (`index`, `show`, `create`, `store`, `edit`, `update`, `destroy`). When an operation doesn't fit those verbs, create a focused sub-resource handler module rather than adding custom verb functions to an existing resource.
- Write expressive, direct, idiomatic Rust. Favor clear domain names, short cohesive functions, and shallow structure over layers of indirection (no speculative repositories or abstract wrappers). Use comments sparingly—only for a non-obvious *why*, never to narrate what the code does.
- Keep tests straightforward and focused on app behavior. Write HTTP feature tests (`app.get`, `app.post`, etc.) with subsystem fakes (`queue::fake`, `mail::fake`, etc.), and test jobs, listeners, and scheduled logic directly in their own test files. Verify changes with real tests rather than throwaway scripts, and do not test framework behavior itself.
