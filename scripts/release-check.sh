#!/usr/bin/env bash
# Runs every check a release needs on the commit that is checked out, and
# writes the results to a folder of their own for each run, under
# target/release-check/<commit>/. The same checks as .github/workflows, plus
# the long fuzz and load runs, a secret scan of the whole history and an app
# that installs the package. See RELEASING.md.
#
#   scripts/release-check.sh                 everything (about 40 minutes on 4 cores)
#   scripts/release-check.sh tests package   only these parts, which is never
#                                            enough for a release
#
# Parts: tests variants rust package docs demo stress secrets consumer
#
# Needs Docker, Rust stable and the one in `rust-version`, Node.js 22,
# Python 3, mdbook 0.5.4 and gitleaks, about 40 GB of disk, and the ports 8080
# and 8123.
set -uo pipefail
cd "$(dirname "$0")/.." || exit

if [ -n "$(git status --porcelain)" ]; then
    echo "Commit or remove your changes first: the results are for one commit." >&2
    exit 1
fi

every_part=(tests variants rust package docs demo stress secrets consumer)
parts=("$@")
[ $# -gt 0 ] || parts=("${every_part[@]}")
for part in "${parts[@]}"; do
    case " ${every_part[*]} " in
        *" $part "*) ;;
        *) echo "There is no part called $part." >&2; exit 1 ;;
    esac
done
kind=full
[ "${parts[*]}" = "${every_part[*]}" ] || kind=partial

# Two runs in one checkout would overwrite each other's builds.
mkdir -p target/release-check
exec 9>target/release-check/lock
flock --nonblock 9 || { echo "Another run is going in this checkout." >&2; exit 1; }

commit=$(git rev-parse HEAD)
run=$(date -u +%Y%m%dT%H%M%SZ)-$$
out=$PWD/target/release-check/$commit/$run-$kind
summary=$out/summary.txt
failed=0
mkdir -p "$out"

export CARGO_TERM_COLOR=never CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export RUSTFLAGS="-D warnings"
msrv=$(sed -n 's/^rust-version = "\(.*\)"/\1/p' Cargo.toml)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
crate=$out/musonza-chat-$version.crate

say() { echo "$*" | tee -a "$summary"; }

# check <name> <command..>: runs it, keeps its output in <name>.log, and adds
# a line with the result, and with how many tests passed, to the summary.
check() {
    local name=$1 start=$SECONDS result=ok tests
    shift
    "$@" >"$out/$name.log" 2>&1 || result=FAILED
    tests=$(awk '/^test result/ { p += $4; f += $6 } END { if (p + f) printf ", %d passed, %d failed", p, f }' "$out/$name.log")
    say "$result  $name$tests ($((SECONDS - start)) s)"
    [ $result = ok ]
}

# Runs the checks given as jobs at the same time, and waits for them.
finish() {
    local job
    for job in $(jobs -p); do wait "$job" || failed=1; done
}

containers=()

# server <name> <port> <docker arguments..>: starts a container with a name of
# its own, and prints the address Docker gave its port. The passwords are in
# this file, so only this machine can reach it.
server() {
    local name=chat-check-$run-$1 port=$2
    shift 2
    docker run -d --rm --name "$name" -p "127.0.0.1::$port" "$@" >/dev/null || return 1
    docker port "$name" "$port/tcp" | head -1
}

in_container() { docker exec "chat-check-$run-$1" "${@:2}"; }

start_servers() {
    local try name
    for try in $(seq 90); do
        in_container postgres psql -qU postgres -h 127.0.0.1 -c 'select 1' chat_test &&
            in_container mysql mysql -h127.0.0.1 -uroot -psecret -e 'select 1' chat_test &&
            in_container mariadb mariadb -h127.0.0.1 -uroot -psecret -e 'select 1' chat_test &&
            curl -sf "http://$meilisearch/health" && curl -sf "http://$typesense/health" && break
        sleep 2
    done
    [ "$try" -lt 90 ] || return 1
    # The suites run side by side, so those on Postgres get one each.
    for name in prefix connection stress consumer; do
        in_container postgres psql -qU postgres -c "create database $name" || return 1
    done
    in_container mysql mysql -uroot -psecret -e 'create database consumer'
}

# Only the containers of this run.
stop_servers() {
    local name
    for name in "${containers[@]}"; do docker rm -f "chat-check-$run-$name"; done >/dev/null 2>&1
}

suite=(cargo test --locked --no-fail-fast --features laravel-search)

tests() {
    check build "${suite[@]}" --no-run || { failed=1; return; }
    check sqlite "${suite[@]}" &
    check postgres env TEST_DATABASE_URL="$postgres/chat_test" "${suite[@]}" &
    check mysql env TEST_DATABASE_URL="$mysql" "${suite[@]}" &
    check mariadb env TEST_DATABASE_URL="$mariadb" "${suite[@]}" &
    finish
    check search-engines env TEST_MEILISEARCH_HOST="http://$meilisearch" \
        TEST_TYPESENSE_HOST=127.0.0.1 TYPESENSE_PORT="${typesense##*:}" TYPESENSE_API_KEY=test \
        "${suite[@]}" --test laravel_search || failed=1
}

# The prefix and the connection are compiled in, so each has its own build.
variants() {
    local copy
    # Start from the build there is, for what doesn't change between them.
    for copy in a b c; do
        rm -rf "target/check-$copy" && mkdir "target/check-$copy"
        [ ! -d target/debug ] || cp -a --reflink=auto target/debug "target/check-$copy/"
    done
    check postgres-prefix env CARGO_TARGET_DIR=target/check-a CHAT_TABLE_PREFIX=support_chat_ \
        TEST_DATABASE_URL="$postgres/prefix" "${suite[@]}" &
    check sqlite-chat-on-postgres env CARGO_TARGET_DIR=target/check-b CHAT_DATABASE_CONNECTION=chat \
        TEST_CHAT_DATABASE_URL="$postgres/connection" "${suite[@]}" &
    check mysql-prefix-connection env CARGO_TARGET_DIR=target/check-c CHAT_TABLE_PREFIX=support_chat_ \
        CHAT_DATABASE_CONNECTION=chat TEST_DATABASE_URL="$mysql" TEST_CHAT_DATABASE_URL="$mysql" "${suite[@]}" &
    finish
    rm -rf target/check-{a,b,c}
}

rust() {
    check fmt cargo fmt --all --check || failed=1
    check clippy cargo clippy --all-targets --locked --all-features -- -D warnings || failed=1
    check "rust-$msrv" env CARGO_TARGET_DIR=target/check-msrv \
        cargo "+$msrv" check --all-targets --locked --all-features || failed=1
    local driver extra
    for driver in sqlite postgres mysql sqlite,postgres,mysql; do
        for extra in "" ,uuid ,laravel-search ,uuid,laravel-search; do
            check "features-$driver$extra" cargo check --lib --locked --features "$driver$extra" || failed=1
        done
    done
}

# Packages this commit into the folder of this run, never taking a package
# that was already there, and checks which commit Cargo says it is from.
package_crate() {
    local built=target/package/tmp-crate/musonza-chat-$version.crate from
    rm -rf target/package
    "$@" && cp "$built" "$crate" || return 1
    from=$(tar xzOf "$crate" "musonza-chat-$version/.cargo_vcs_info.json") || return 1
    echo "$from"
    python3 -I -c '
import json, sys
git = json.loads(sys.argv[1])["git"]
sys.exit(git["sha1"] != sys.argv[2] or git.get("dirty", False))' "$from" "$commit"
}

package() {
    check api-docs env RUSTDOCFLAGS="-D warnings" \
        cargo doc --no-deps --locked --features sqlite,laravel-search,uuid || failed=1
    if check publish-dry-run package_crate cargo publish --dry-run --locked --features sqlite; then
        say "    sha256 $(sha256sum "$crate" | cut -d' ' -f1), packaged from $commit"
    else
        rm -f "$crate"
        failed=1
    fi
    local dated
    dated=$(grep -F "## [$version] - " CHANGELOG.md) || { say "FAILED  CHANGELOG.md has no dated $version"; failed=1; }
    grep -qxF "  version: $version" openapi.yaml || { say "FAILED  openapi.yaml is not at $version"; failed=1; }
    # Not a failure: the check often runs before the day of the release.
    [[ $dated == *"$(date +%F)" ]] || say "    note: today is $(date +%F), and the changelog says $dated"
}

docs() {
    check docs-site sh -c 'mdbook build docs && python3 docs/llms.py docs/book && python3 docs/check-links.py docs/book' || failed=1
}

demo() {
    check demo-rust sh -c 'cd examples/demo && cargo fmt --check &&
        cargo clippy --all-targets --locked -- -D warnings && cargo test --locked' || failed=1
    check demo-front-end sh -c 'cd examples/demo && npm ci && npm run check && npm run build' || failed=1
}

stress() {
    local seed=${FUZZ_SEED:-$(date +%s)}
    say "    fuzz seed $seed"
    check fuzz-sqlite env FUZZ_SEED="$seed" FUZZ_CASES=5000 \
        cargo test --locked --test fuzz_search --test fuzz_attachments &
    check fuzz-postgres env FUZZ_SEED="$seed" FUZZ_CASES=5000 TEST_DATABASE_URL="$postgres/stress" \
        cargo test --locked --test fuzz_search --test fuzz_attachments &
    finish
    # Alone, because it measures how fast messages go out.
    check load-sqlite env CHAT_LOAD_SCALE=10 cargo test --locked --test load_broadcasting -- --nocapture || failed=1
    check load-postgres env CHAT_LOAD_SCALE=10 TEST_DATABASE_URL="$postgres/stress" \
        cargo test --locked --test load_broadcasting -- --nocapture || failed=1
}

# Every branch, tag and pull request on GitHub, not only this commit's history.
secrets() {
    rm -rf target/check-mirror
    if check secret-scan sh -c 'git clone --quiet --mirror "$(git remote get-url origin)" target/check-mirror &&
        git -C target/check-mirror show-ref &&
        gitleaks git target/check-mirror --config .gitleaks.toml --log-opts=--all --redact --no-banner &&
        gitleaks git . --config .gitleaks.toml --redact --no-banner'; then
        say "    scanned the history of $commit, and $(git -C target/check-mirror rev-list --all --count) commits on GitHub, in:"
        git -C target/check-mirror for-each-ref --format='    %(objectname:short=9) %(refname)' | tee -a "$summary"
    else
        failed=1
    fi
    rm -rf target/check-mirror
}

consumer() {
    # Without the package part there is no package from this run yet.
    if [ ! -f "$crate" ]; then
        if ! check package package_crate cargo package --no-verify --locked --features sqlite; then
            rm -f "$crate"
            failed=1
            return
        fi
        say "    sha256 $(sha256sum "$crate" | cut -d' ' -f1), packaged from $commit"
    fi
    check consumer-sqlite scripts/consumer-test.sh "$crate" "$commit" sqlite || failed=1
    check consumer-postgres scripts/consumer-test.sh "$crate" "$commit" postgres "$postgres/consumer" || failed=1
    check consumer-mysql scripts/consumer-test.sh "$crate" "$commit" mysql "${mysql%/*}/consumer" || failed=1
}

say "== $kind local run on $commit, by scripts/release-check.sh, not GitHub Actions"
say "   $(date -u +%FT%TZ), $(rustc --version), parts: ${parts[*]}"
case " ${parts[*]} " in
    *" tests "* | *" variants "* | *" stress "* | *" consumer "*)
        containers=(postgres mysql mariadb meilisearch typesense)
        trap stop_servers EXIT
        postgres=postgres://postgres:postgres@$(server postgres 5432 --tmpfs /var/lib/postgresql/data \
            -e POSTGRES_PASSWORD=postgres -e POSTGRES_DB=chat_test postgres:17)
        mysql=mysql://root:secret@$(server mysql 3306 --tmpfs /var/lib/mysql \
            -e MYSQL_ROOT_PASSWORD=secret -e MYSQL_DATABASE=chat_test mysql:8.4)/chat_test
        mariadb=mariadb://root:secret@$(server mariadb 3306 --tmpfs /var/lib/mysql \
            -e MARIADB_ROOT_PASSWORD=secret -e MARIADB_DATABASE=chat_test mariadb:11.8)/chat_test
        meilisearch=$(server meilisearch 7700 getmeili/meilisearch:v1.60.2)
        typesense=$(server typesense 8108 -e TYPESENSE_DATA_DIR=/tmp -e TYPESENSE_API_KEY=test \
            typesense/typesense:29.0)
        check servers start_servers || { say "== FAILED: the servers didn't start"; exit 1; }
        ;;
esac
for part in "${parts[@]}"; do "$part"; done

if [ -n "$(git status --porcelain)" ] || [ "$(git rev-parse HEAD)" != "$commit" ]; then
    say "FAILED  the checkout changed during the run"
    failed=1
fi
if [ $failed != 0 ]; then
    say "== FAILED ($kind run)"
elif [ $kind = full ]; then
    say "== ok: every check passed on $commit"
else
    say "== partial run: these parts passed, but it is not a release check"
fi
echo "$summary"
exit $failed
