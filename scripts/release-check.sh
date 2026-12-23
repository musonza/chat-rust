#!/usr/bin/env bash
# Runs every check a release needs on the commit that is checked out, and
# writes the results to target/release-check/<commit>/summary.txt. The same
# checks as .github/workflows, plus the long fuzz and load runs, a secret
# scan of the whole history and an app that installs the package. See
# RELEASING.md.
#
#   scripts/release-check.sh                 everything (about 40 minutes on 4 cores)
#   scripts/release-check.sh tests package   only these parts
#
# Parts: tests variants rust package docs demo stress secrets consumer
#
# Needs Docker, Rust stable and the one in `rust-version`, Node.js 22,
# Python 3, mdbook 0.5.4 and gitleaks, about 40 GB of disk, and the ports
# below plus 8080 and 8123.
set -uo pipefail
cd "$(dirname "$0")/.." || exit

if [ -n "$(git status --porcelain)" ]; then
    echo "Commit or remove your changes first: the results are for one commit." >&2
    exit 1
fi

commit=$(git rev-parse HEAD)
out=$PWD/target/release-check/$commit
summary=$out/summary.txt
failed=0
mkdir -p "$out"

export CARGO_TERM_COLOR=never CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export RUSTFLAGS="-D warnings"
msrv=$(sed -n 's/^rust-version = "\(.*\)"/\1/p' Cargo.toml)
crate=target/package/tmp-crate/musonza-chat-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1).crate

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

postgres=postgres://postgres:postgres@127.0.0.1:55432
mysql=mysql://root:secret@127.0.0.1:53306/chat_test
mariadb=mariadb://root:secret@127.0.0.1:53307/chat_test

start_servers() {
    docker run -d --rm --name chat-check-postgres -p 55432:5432 --tmpfs /var/lib/postgresql/data \
        -e POSTGRES_PASSWORD=postgres -e POSTGRES_DB=chat_test postgres:17
    docker run -d --rm --name chat-check-mysql -p 53306:3306 --tmpfs /var/lib/mysql \
        -e MYSQL_ROOT_PASSWORD=secret -e MYSQL_DATABASE=chat_test mysql:8.4
    docker run -d --rm --name chat-check-mariadb -p 53307:3306 --tmpfs /var/lib/mysql \
        -e MARIADB_ROOT_PASSWORD=secret -e MARIADB_DATABASE=chat_test mariadb:11.8
    docker run -d --rm --name chat-check-meilisearch -p 57700:7700 getmeili/meilisearch:v1.60.2
    docker run -d --rm --name chat-check-typesense -p 8108:8108 \
        -e TYPESENSE_DATA_DIR=/tmp -e TYPESENSE_API_KEY=test typesense/typesense:29.0
    local try
    for try in $(seq 60); do
        docker exec chat-check-postgres psql -qU postgres -h 127.0.0.1 -c 'select 1' chat_test &&
            docker exec chat-check-mysql mysql -h127.0.0.1 -uroot -psecret -e 'select 1' chat_test &&
            docker exec chat-check-mariadb mariadb -h127.0.0.1 -uroot -psecret -e 'select 1' chat_test &&
            curl -sf http://127.0.0.1:57700/health && curl -sf http://127.0.0.1:8108/health && break
        sleep 2
    done
    [ "$try" -lt 60 ] || return 1
    # The suites run side by side, so those on Postgres get one each.
    local name
    for name in prefix connection stress; do
        docker exec chat-check-postgres psql -qU postgres -c "create database $name" || return 1
    done
}

stop_servers() {
    docker rm -f chat-check-{postgres,mysql,mariadb,meilisearch,typesense} >/dev/null 2>&1
}

suite=(cargo test --locked --no-fail-fast --features laravel-search)

tests() {
    check build "${suite[@]}" --no-run || { failed=1; return; }
    check sqlite "${suite[@]}" &
    check postgres env TEST_DATABASE_URL=$postgres/chat_test "${suite[@]}" &
    check mysql env TEST_DATABASE_URL=$mysql "${suite[@]}" &
    check mariadb env TEST_DATABASE_URL=$mariadb "${suite[@]}" &
    finish
    check search-engines env TEST_MEILISEARCH_HOST=http://127.0.0.1:57700 \
        TEST_TYPESENSE_HOST=127.0.0.1 TYPESENSE_API_KEY=test \
        "${suite[@]}" --test laravel_search || failed=1
}

# The prefix and the connection are compiled in, so each has its own build.
variants() {
    check postgres-prefix env CARGO_TARGET_DIR=target/check-a CHAT_TABLE_PREFIX=support_chat_ \
        TEST_DATABASE_URL=$postgres/prefix "${suite[@]}" &
    check sqlite-chat-on-postgres env CARGO_TARGET_DIR=target/check-b CHAT_DATABASE_CONNECTION=chat \
        TEST_CHAT_DATABASE_URL=$postgres/connection "${suite[@]}" &
    check mysql-prefix-connection env CARGO_TARGET_DIR=target/check-c CHAT_TABLE_PREFIX=support_chat_ \
        CHAT_DATABASE_CONNECTION=chat TEST_DATABASE_URL=$mysql TEST_CHAT_DATABASE_URL=$mysql "${suite[@]}" &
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

package() {
    check api-docs env RUSTDOCFLAGS="-D warnings" \
        cargo doc --no-deps --locked --features sqlite,laravel-search,uuid || failed=1
    check publish-dry-run cargo publish --dry-run --locked --features sqlite || failed=1
    [ ! -f "$crate" ] || say "    $(sha256sum "$crate" | cut -d' ' -f1)  $(basename "$crate")"
    local version dated
    version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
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
    check fuzz-postgres env FUZZ_SEED="$seed" FUZZ_CASES=5000 TEST_DATABASE_URL=$postgres/stress \
        cargo test --locked --test fuzz_search --test fuzz_attachments &
    finish
    # Alone, because it measures how fast messages go out.
    check load-sqlite env CHAT_LOAD_SCALE=10 cargo test --locked --test load_broadcasting -- --nocapture || failed=1
    check load-postgres env CHAT_LOAD_SCALE=10 TEST_DATABASE_URL=$postgres/stress \
        cargo test --locked --test load_broadcasting -- --nocapture || failed=1
}

# Every branch, tag and pull request on GitHub, not only this commit's history.
secrets() {
    rm -rf target/check-mirror
    check secret-scan sh -c 'git clone --quiet --mirror "$(git remote get-url origin)" target/check-mirror &&
        git -C target/check-mirror show-ref &&
        gitleaks git target/check-mirror --config .gitleaks.toml --log-opts=--all --redact --no-banner &&
        gitleaks git . --config .gitleaks.toml --redact --no-banner' || failed=1
    rm -rf target/check-mirror
}

consumer() {
    [ -f "$crate" ] || check publish-dry-run cargo publish --dry-run --locked --features sqlite
    local package=$out/package.crate
    cp "$crate" "$package" || { failed=1; return; }
    check consumer-sqlite scripts/consumer-test.sh "$package" sqlite || failed=1
    check consumer-postgres scripts/consumer-test.sh "$package" postgres $postgres/consumer || failed=1
    check consumer-mysql scripts/consumer-test.sh "$package" mysql ${mysql%/*}/consumer || failed=1
}

parts=("$@")
[ $# -gt 0 ] || parts=(tests variants rust package docs demo stress secrets consumer)
for part in "${parts[@]}"; do
    case $part in
        tests | variants | rust | package | docs | demo | stress | secrets | consumer) ;;
        *) echo "There is no part called $part." >&2; exit 1 ;;
    esac
done

say "== $commit, $(date -u +%FT%TZ), $(rustc --version), parts: ${parts[*]}"
trap stop_servers EXIT
stop_servers
case " ${parts[*]} " in
    *" tests "* | *" variants "* | *" stress "* | *" consumer "*)
        check servers start_servers || { say "== FAILED"; exit 1; }
        docker exec chat-check-postgres psql -qU postgres -c 'create database consumer' &&
            docker exec chat-check-mysql mysql -uroot -psecret -e 'create database consumer' 2>/dev/null
        ;;
esac
for part in "${parts[@]}"; do "$part"; done

if [ -n "$(git status --porcelain)" ] || [ "$(git rev-parse HEAD)" != "$commit" ]; then
    say "FAILED  the checkout changed during the run"
    failed=1
fi
[ $failed = 0 ] && say "== ok" || say "== FAILED"
echo "$summary"
exit $failed
