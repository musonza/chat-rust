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
}
