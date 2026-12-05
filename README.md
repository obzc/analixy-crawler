# Analixy Crawler

A desktop SEO audit app written in Rust (egui) that runs entirely on your computer. There is no
account, telemetry or cloud integration. Apart from the site being crawled, the only request is the
version check: `https://obzc.github.io/analixy-crawler/latest.json` is read at startup. You can turn
it off with "Check for updates" in the sidebar.

Downloads: <https://obzc.github.io/analixy-crawler/>

## Running

```sh
cargo run --release
```

Data is stored in `~/Library/Application Support/AnalixyCrawler` (macOS),
`%APPDATA%\AnalixyCrawler` (Windows) or `~/.local/share/analixy-crawler` (Linux). Override it with
`ANALIXY_DATA_DIR`.

## Trying it out

```sh
cargo run --example test_site     # http://127.0.0.1:8765/
cargo run --release               # in another terminal; crawl that address
```

## Checks

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
ANALIXY_SHOTS=/tmp/shots cargo test --test ui     # UI screenshots (create the directory first)
cargo test --release --test perf -- --ignored --nocapture   # 100,000 URL measurement
```

## Layout

`src/crawler` (queue, HTTP, scope, robots, rate, sitemap) · `src/audit` (extraction and rules) ·
`src/storage` (migrations, writes, queries) · `src/export.rs` · `src/ui`. The core does not depend
on egui; `crawler::run` can be called without an interface.

## Behaviour notes and limits

- Only in-scope URLs are requested; external links are recorded but not checked.
- `nofollow` links are followed too (the `rel` value is recorded). JavaScript is not executed.
- Broken link, duplicate, depth, inlink, sitemap and orphan findings are computed when the crawl
  finishes (or is cancelled).
- Indexability is based only on the crawled response; it is not Google's index status.
- If robots.txt returns 5xx or a network error, the host is treated as blocked (RFC 9309).
  `Crawl-delay` is not applied.
- A cancelled crawl cannot be resumed; its partial results can be opened. Paused and interrupted
  crawls can be resumed.
- HTML positions are CSS-like element paths; there are no line numbers.
- URL details show at most 2000 inlinks and 2000 outlinks.

Plan: `docs/PLAN.md` · Later phases: `docs/BACKLOG.md`

## Releasing a new version

1. Bump `version` in `Cargo.toml`, run `cargo check` to update `Cargo.lock`, commit and push.
2. Push a tag with the same number: `git tag v0.2.0 && git push origin v0.2.0`.

`release.yml` builds the packages and uploads them to GitHub Releases, then `pages.yml` publishes
the `web/` folder together with `latest.json`. Pushing changes under `web/` also updates the site.

One-time setup: the repository must be public and Settings → Pages → Source must be
"GitHub Actions". The site is published at `https://obzc.github.io/analixy-crawler/`.

To try the update notice locally: `ANALIXY_UPDATE_URL=<manifest url> cargo run --release`.

## Packaging (run on macOS)

```sh
./packaging/macos.sh     # universal (Apple Silicon + Intel) DMG
./packaging/windows.sh   # Windows x64 installer + portable zip
```

Output goes to `dist/`. Requirements: `brew install mingw-w64 makensis`,
`rustup target add x86_64-apple-darwin x86_64-pc-windows-gnu`.

A notarized macOS package needs a "Developer ID Application" certificate and a `notarytool`
profile: `SIGN_IDENTITY="Developer ID Application: …" NOTARY_PROFILE=… ./packaging/macos.sh`.
The Windows package is unsigned.

## License

[GPL-3.0-or-later](LICENSE). The "Analixy" name and logo are not covered by this license; modified
versions must use a different name and logo.
