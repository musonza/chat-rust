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
}
