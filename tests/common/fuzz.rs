//! Generated input for the fuzz tests.
//!
//! The tests draw a fixed number of cases from a seeded generator, so a run
//! is repeatable: set `FUZZ_SEED` to explore other input, and `FUZZ_CASES`
//! to draw more cases. A failing case names its seed and index.

use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};

/// The seed for this run: `FUZZ_SEED`, or a fixed default.
pub fn seed() -> u64 {
    std::env::var("FUZZ_SEED")
        .ok()
        .and_then(|seed| seed.parse().ok())
        .unwrap_or(20261221)
}

/// How many cases each test draws: `FUZZ_CASES`, or `default`.
pub fn cases(default: usize) -> usize {
    std::env::var("FUZZ_CASES")
        .ok()
        .and_then(|cases| cases.parse().ok())
        .unwrap_or(default)
}

/// `count` values drawn from `strategy` with this run's seed.
pub fn samples<S: Strategy>(strategy: S, count: usize) -> Vec<S::Value> {
    let mut bytes = [0u8; 32];
    bytes[..8].copy_from_slice(&seed().to_le_bytes());
    let rng = TestRng::from_seed(RngAlgorithm::ChaCha, &bytes);
    let mut runner = TestRunner::new_with_rng(Config::default(), rng);

    (0..count)
        .map(|_| strategy.new_tree(&mut runner).expect("a value").current())
        .collect()
}

/// Pieces that tend to break parsers, query languages, file names and
/// headers.
const TRICKY: &[&str] = &[
    "\0",
    "\u{1}",
    "\t",
    "\n",
    "\r\n",
    "\u{7f}",
    "\u{85}",
    "\u{200b}",
    "\u{200d}",
    "\u{202e}",
    "\u{2066}",
    "\u{feff}",
    "\u{fffd}",
    "\u{e000}",
    "\u{10ffff}",
    "\"",
    "'",
    "`",
    "\\",
    "/",
    "%",
    "%00",
    "%2F",
    "_",
    "*",
    ":*",
    "&",
    "|",
    "!",
    "<->",
    "(",
    ")",
    "-",
    "--",
    "or",
    "OR",
    "and",
    "not",
    "\"\"",
    "' or 1=1 --",
    ";",
    "<script>",
    "${x}",
    "..",
    ".",
    "~",
    "#",
    "?",
    "é",
    "e\u{301}",
    "ß",
    "İ",
    "ǅ",
    "日本語",
    "🎉",
    "👍🏽",
    "👨‍👩‍👧",
    "א",
    "ﷺ",
    "Ⅻ",
    " ",
    "\u{a0}",
    "\u{3000}",
    "a",
    "the",
    "word",
    "1",
    "-1",
    "9999999999999999999999",
    "NaN",
];

/// Text made of tricky pieces, ordinary words and arbitrary characters.
pub fn nasty_text(max_pieces: usize) -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        3 => proptest::sample::select(TRICKY).prop_map(str::to_owned),
        2 => "[a-zA-Z]{1,8}",
        1 => any::<char>().prop_map(String::from),
        1 => ".{0,8}",
    ];

    prop_oneof![
        8 => proptest::collection::vec(piece, 0..max_pieces).prop_map(|pieces| pieces.concat()),
        1 => ".{0,40}",
        // Long input, past every limit the routes set.
        1 => ("[a-z ]{1,4}", 100usize..600).prop_map(|(unit, times)| unit.repeat(times)),
    ]
}

/// Percent-encodes `value` for a query string.
pub fn encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len() * 3);
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}
