# Releasing

For maintainers. A version on crates.io can be yanked, but never replaced, so
everything is checked first, and the tag comes last.

1. **Set the version** in `Cargo.toml` and in `openapi.yaml` (`info.version`),
   and run `cargo check --features sqlite` so `Cargo.lock` follows. A new
   `laravel-rust` minor version, or a breaking change, needs a new minor
   version here.
2. **Date the changelog.** Move what is under Unreleased to
   `## [x.y.z] - YYYY-MM-DD`, with the day you publish.
3. **Merge that to `main`** in a pull request with the `full tests` label, once
   the full tests pass.
4. **Check the package** from a clean checkout of that commit:

   ```shell
   git switch main && git pull --ff-only && git status --short   # prints nothing
   cargo package --list
   cargo publish --dry-run --locked --features sqlite
   ```

   The list should hold only `src/`, `database/migrations/`, `build.rs`, the
   manifest files, `README.md`, `CHANGELOG.md`, `LICENSE` and `openapi.yaml`.
5. **Publish:** `cargo publish --locked --features sqlite`. The feature is
   only for the check build, which needs a database driver.
6. **Tag the published commit** and push the tag:

   ```shell
   git tag -a vx.y.z -m "musonza-chat x.y.z"
   git push origin vx.y.z
   ```

   Then make a GitHub release from the tag, with that version's changelog.
7. **Look at the result:** the README, its links and its picture on
   [crates.io](https://crates.io/crates/musonza-chat), the build on
   [docs.rs](https://docs.rs/musonza-chat), and `cargo add musonza-chat` in an
   app.
