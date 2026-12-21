# The musonza-chat guide

The source of the docs site: getting started, guides, recipes and reference, built with [mdBook](https://rust-lang.github.io/mdBook/).

```shell
cargo install mdbook --version 0.5.4 --locked
mdbook serve docs --open        # live preview at http://localhost:3000
```

- Pages live in `src/`, and `src/SUMMARY.md` is the table of contents.
- CI builds the book and runs `python3 docs/check-links.py docs/book`, which fails on links or `#anchors` that lead nowhere.
- Pushes to `main` that touch `docs/` publish the site to GitHub Pages (`.github/workflows/docs.yml`).
- The Rust in the recipes targets the current API. When you change a public API, update the pages that use it, as you would the README.
