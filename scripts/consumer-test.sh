#!/usr/bin/env bash
# Installs a packaged crate in a new app made from the Laravel for Rust
# skeleton, with one database driver, as someone following the README would.
# Then runs the migrations, a first conversation in Rust, and one over the
# JSON routes and Reverb.
#
#   scripts/consumer-test.sh <file.crate> <commit> sqlite
#   scripts/consumer-test.sh <file.crate> <commit> postgres|mysql <url of an empty database>
#
# Stops when the crate wasn't packaged from <commit>, a full commit id.
#
# It proves the package is complete and builds against the newest versions of
# its dependencies. It is not an install from crates.io: Cargo takes the crate
# from the file, through [patch.crates-io]. Uses the ports 8080 and 8123.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
crate=$(realpath "$1")
commit=$2
driver=$3
work=$(mktemp -d)
pids=()

cleanup() {
    [ ${#pids[@]} = 0 ] || kill "${pids[@]}" 2>/dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT

case $driver in
    sqlite) url="sqlite://$work/app/storage/app/database.sqlite?mode=rwc" ;;
    postgres | mysql) url=$4 ;;
    *) echo "The driver is sqlite, postgres or mysql." >&2; exit 1 ;;
esac

git clone --quiet --depth 1 https://github.com/laravel/rust "$work/app"
echo "Skeleton: $(git -C "$work/app" rev-parse HEAD)"
mkdir "$work/crate"
tar xzf "$crate" -C "$work/crate" --strip-components 1
echo "Crate: $(sha256sum "$crate" | cut -d' ' -f1)"
python3 -I - "$work/crate/.cargo_vcs_info.json" "$commit" <<'PYTHON'
import json, sys

git = json.load(open(sys.argv[1]))["git"]
if git["sha1"] != sys.argv[2] or git.get("dirty"):
    sys.exit(f"The crate is from {git}, not from {sys.argv[2]}")
print("Packaged from", git["sha1"])
PYTHON

cd "$work/app"
python3 -I - "$driver" "$url" "$work/crate" <<'PYTHON'
import re, sys

driver, url, crate = sys.argv[1:]


def edit(path, *changes):
    text = open(path).read()
    for old, new in changes:
        if old not in text:
            sys.exit(f"The skeleton changed: {path} has no {old!r}")
        text = text.replace(old, new, 1)
    open(path, "w").write(text)


# Only the chat crate's feature turns a database driver on.
edit(
    "Cargo.toml",
    ('"database-postgres", ', '"reverb", '),
    ('[dependencies]\n', f'[dependencies]\nmusonza-chat = {{ version = "0", features = ["{driver}"] }}\n'),
)
with open("Cargo.toml", "a") as file:
    file.write(f'\n[patch.crates-io]\nmusonza-chat = {{ path = "{crate}" }}\n')

edit(
    "src/app.rs",
    ("        .with_routing(", """        .with_providers(|providers| {
            providers.add(musonza_chat::ChatServiceProvider);
        })
        .with_routing("""),
)
edit("src/console/mod.rs", ("mod inspire;", "mod chat_try;\nmod inspire;"))
with open("src/models/user.rs", "a") as file:
    file.write("""
use musonza_chat::{Messageable, ParticipantRef};

impl Messageable for User {
    fn participant_ref(&self) -> ParticipantRef {
        ParticipantRef::new("user", self.id)
    }
}
""")
with open("src/console/chat_try.rs", "w") as file:
    file.write("""use laravel::console::{Console, command};
use musonza_chat::{Conversation, MessagePage, NewConversation};

use crate::models::User;

/// Have a first conversation...
#[command("chat:try")]
async fn chat_try(console: &mut Console) -> laravel::Result<()> {
    let alice = User::factory().create().await?;
    let bob = User::factory().create().await?;
    let carol = User::factory().create().await?;

    let mut chat = Conversation::find_or_start_direct(&alice, &bob).await?;
    chat.send(&alice, "Hello, Bob!").await?;
    assert_eq!(chat.unread_count(&bob).await?, 1);
    let messages = chat.messages_for(&bob, MessagePage::latest(25)).await?;
    assert_eq!(messages.iter().next().map(|m| m.body.as_str()), Some("Hello, Bob!"));
    chat.mark_read(&bob).await?;
    assert_eq!(chat.unread_count(&bob).await?, 0);

    NewConversation::group([&alice, &bob, &carol])
        .name("Launch team")
        .created_by(&alice)
        .start()
        .await?;
    console.line("First conversation: ok");
    Ok(())
}
""")
with open("src/routes/channels.rs", "w") as file:
    file.write("""use laravel::broadcast::Channels;

use crate::models::User;

pub fn routes(channel: &mut Channels) {
    musonza_chat::broadcasting::channels::<User>(channel);
}
""")
# The sign-in route is for this test only: the skeleton has none.
with open("src/routes/web.rs", "w") as file:
    file.write("""use laravel::auth::{Auth, Authenticate};
use laravel::prelude::*;

use crate::models::User;

async fn sign_in(auth: Auth<User>, Params(id): Params<u64>) -> laravel::Result<String> {
    auth.login(&User::find_or_fail(id).await?).await?;
    Ok("ok".into())
}

pub fn routes(route: &mut Router) {
    route.get("/sign-in/{id}", sign_in);
    route.middleware(Authenticate).group(|route| {
        route.prefix("/api/chat").group(|route| {
            musonza_chat::http::routes::<User>(route);
        });
    });
}
""")

settings = {
    "DB_CONNECTION": driver,
    "DATABASE_URL": url,
    "BROADCAST_CONNECTION": "reverb",
    "REVERB_APP_ID": "test",
    "REVERB_APP_KEY": "test-key",
    "REVERB_APP_SECRET": "test-secret",
}
env = open(".env.example").read()
for key, value in settings.items():
    env, found = re.subn(rf"(?m)^{key}=.*$", lambda _: f"{key}={value}", env)
    if not found:
        sys.exit(f"The skeleton changed: .env.example has no {key}")
open(".env", "w").write(env)
PYTHON

# The skeleton is not held to this repository's lints.
unset RUSTFLAGS
export CARGO_TARGET_DIR=$work/target
cargo build
cargo tree --edges features --invert laravel-rust | grep -oE 'laravel-rust feature "database-[a-z]+"' | sort -u
app=$CARGO_TARGET_DIR/debug/laravel-rust-skeleton

"$app" key:generate
"$app" migrate
"$app" reverb:start --host 127.0.0.1 >"$work/reverb.log" 2>&1 & pids+=($!)
sleep 2
"$app" chat:try
"$app" serve --host 127.0.0.1 --port 8123 >"$work/serve.log" 2>&1 & pids+=($!)
"$app" queue:work >"$work/queue.log" 2>&1 & pids+=($!)
sleep 2
if ! node "$here/consumer-test.mjs" http://127.0.0.1:8123 ws://127.0.0.1:8080 test-key; then
    tail -n 50 "$work"/*.log
    exit 1
fi
