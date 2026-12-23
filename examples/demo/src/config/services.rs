use laravel::config::Section;

#[derive(Debug, Clone, Section)]
pub struct Sentry {
    #[env("SENTRY_DSN")]
    pub dsn: Option<String>,
}

/// Ada's model. With no `ANTHROPIC_API_KEY`, Ada gives canned answers.
#[derive(Debug, Clone, Section)]
pub struct Anthropic {
    #[env("ANTHROPIC_API_KEY")]
    pub api_key: Option<String>,
    /// Which Claude model Ada uses.
    #[env("ADA_MODEL", default = "claude-opus-5-5")]
    pub model: String,
    /// How many of Ada's replies in an hour may come from Claude, across
    /// everyone, before she falls back to canned answers. `0` means no limit.
    /// A public demo sets one, so strangers can't run up the API bill.
    #[env("ADA_HOURLY_LIMIT", default = 0)]
    pub hourly_limit: u64,
}

/// Settings for running the demo in public.
#[derive(Debug, Clone, Section)]
pub struct Demo {
    /// Wipe the database and seed it again every day at 04:00 UTC, so a
    /// public demo starts fresh. Needs the scheduler running.
    #[env("DEMO_RESET_DAILY", default = false)]
    pub reset_daily: bool,
    /// Guards for a demo strangers can use: no real uploads (files become
    /// placeholders), profanity masked in what people write, and the rate
    /// limits below. Off locally.
    #[env("DEMO_PUBLIC", default = false)]
    pub public: bool,
    /// Messages sent or edited per person per minute, in a public demo.
    #[env("DEMO_MESSAGES_PER_MINUTE", default = 20)]
    pub messages_per_minute: u32,
    /// Typing events per person per minute, in a public demo. The chat
    /// screen sends at most one every 2.5 seconds, 24 a minute.
    #[env("DEMO_TYPING_PER_MINUTE", default = 30)]
    pub typing_per_minute: u32,
}

#[derive(Clone, Section)]
pub struct Firebase {
    #[env("FIREBASE_PROJECT", default = "")]
    pub project: String,
    /// The path of the service account's JSON key.
    #[env("FIREBASE_CREDENTIALS", default = "")]
    pub credentials: String,
}
