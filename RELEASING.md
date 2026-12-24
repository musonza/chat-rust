# Releasing

For maintainers. A version on crates.io can be yanked, but never replaced, so
everything is checked first, and the tag comes last.

## 1. Prepare

1. **Set the version** in `Cargo.toml` and in `openapi.yaml` (`info.version`),
   and run `cargo check --features sqlite` so `Cargo.lock` follows. A new
   `laravel-rust` minor version, or a breaking change, needs a new minor
   version here.
2. **Date the changelog.** Move what is under Unreleased to
   `## [x.y.z] - YYYY-MM-DD`, with the day you publish. If that day changes,
   change the date.
3. **Merge that to `main`** in a pull request.

## 2. Check the exact commit

Everything from here on is for one commit. If anything is merged after it,
start again.

```shell
git switch main && git pull --ff-only
scripts/release-check.sh
```

It needs Docker and a few tools, which the script lists, and runs:

- the tests on SQLite, PostgreSQL, MySQL and MariaDB, with another table
  prefix, with the chat tables on their own connection, and against
  Meilisearch and Typesense
- formatting, lints, the oldest supported Rust, and every combination of
  features
- the API docs, the docs site and its links, and the demo
- long fuzz and load runs
- a **secret scan** of the whole history: every branch, tag and pull request
  on GitHub
- `cargo publish --dry-run`
- the packaged `.crate` in a **fresh app**, three times, each with only one
  database driver: migrations, a first conversation, the JSON routes and live
  updates

Each run writes a `summary.txt` in a folder of its own, with the commit and the
checksum of the package. It must be a full run and end with
`== ok: every check passed on <commit>`. A run of only some parts says
`partial run`, and never counts. Attach the summary to the GitHub release. The full tests on GitHub (the `full tests` label) run most of the
same checks. When GitHub can't run them, say that, and point to the summary
instead. Never describe a check that didn't run as passed.

A dry run and a fresh app that installs the `.crate` file show that the
package is complete. They are not an install from crates.io. Only step 4 is.

Then look at what the script can't:

- `cargo package --list` holds only `src/`, `database/migrations/`,
  `build.rs`, the manifest files, `README.md`, `CHANGELOG.md`, `LICENSE` and
  `openapi.yaml`.
- The screenshots still look like the demo, and show nothing private.
- The mobile example passes its test against the demo. See
  [its README](examples/mobile/README.md#test-it). Write down the commit, the
  result and what it ran on, next to the summary: the script doesn't run it.

## 3. Check what people will see

The repository must be public by now. Signed out, or in a private window:

- **Private vulnerability reporting** is on: Settings → Advanced Security.
  [SECURITY.md](SECURITY.md) sends people there, and GitHub only offers it for
  public repositories. The "Report a vulnerability" button shows under
  Security.
- **The docs site** is on (Settings → Pages → Source: GitHub Actions), and the
  Docs site workflow has published this commit.
- **The links** in the README and the other pages open:

  ```shell
  python3 scripts/check-public-links.py --before-publish
  ```

## 4. Publish

1. `cargo publish --locked --features sqlite`, from the commit you checked and
   with nothing changed (`git status --short` prints nothing). The feature is
   only for the check build, which needs a database driver.
2. **Tag that commit:**

   ```shell
   git tag -a vx.y.z -m "musonza-chat x.y.z"
   git push origin vx.y.z
   ```

   Then make a GitHub release from the tag, with that version's changelog and
   the summary.
3. **Install it for real**, in an app with nothing patched:
   `cargo add musonza-chat --features sqlite`, then `cargo build`.
4. **Look at the result:** the README and its picture on
   [crates.io](https://crates.io/crates/musonza-chat), the build on
   [docs.rs](https://docs.rs/musonza-chat), and
   `python3 scripts/check-public-links.py`.
