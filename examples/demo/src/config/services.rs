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
    /// A public demo sets one, so strangers can't run up the API bill. The
    /// allowance refills evenly, so a busy first hour can use up to twice it.
    #[env("ADA_HOURLY_LIMIT", default = 0)]
    pub hourly_limit: u32,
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
    /// Gives each visitor their own copy of the sample people and chats, so
    /// strangers don't meet in them. They get a link to open their copy in
    /// another browser. Unless set, on when `public` is. See
    /// [`has_private_copies`](Self::has_private_copies).
    #[env("DEMO_PRIVATE_COPIES")]
    pub private_copies: Option<bool>,
    /// New copies per hour from one network. Past it, or past `max_copies`,
    /// visitors get the shared people.
    #[env("DEMO_COPIES_PER_HOUR", default = 10)]
    pub copies_per_hour: u32,
    /// How many copies there may be until the next reset.
    #[env("DEMO_MAX_COPIES", default = 2000)]
    pub max_copies: u64,
    /// How many of Ada's replies in a day may come from Claude in each copy,
    /// so that one visitor can't use up `ADA_HOURLY_LIMIT`. `0` means no
    /// limit.
    #[env("DEMO_CLAUDE_PER_COPY", default = 5)]
    pub claude_per_copy: u32,
}

impl Demo {
    /// Whether each visitor gets their own copy of the sample chats.
    pub fn has_private_copies(&self) -> bool {
        self.private_copies.unwrap_or(self.public)
    }
}

#[derive(Clone, Section)]
pub struct Firebase {
    #[env("FIREBASE_PROJECT", default = "")]
    pub project: String,
    /// The path of the service account's JSON key.
    #[env("FIREBASE_CREDENTIALS", default = "")]
    pub credentials: String,
}
