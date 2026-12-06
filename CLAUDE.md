# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

Rowlens is a native database IDE written 100% in Rust: the UI uses GPUI through `gpui-kit`, and it supports PostgreSQL, MySQL/MariaDB and SQLite. The default branch is `master`.

## Commands

```sh
cargo run -p rowlens-app                            # run the app (binary: `rowlens`)
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings   # CI fails on any warning
cargo test --workspace                             # unit tests + SQLite; PG/MySQL tests skip themselves
cargo test -p rowlens-sql                           # one crate
cargo test -p rowlens-drivers --test postgres       # one integration test file
cargo test -p rowlens-sql split::tests::some_name   # one test by path filter
```

Integration tests for PostgreSQL and MySQL need Docker:

```sh
eval "$(scripts/test-db.sh up)"   # starts PG 17 (TLS on, self-signed) on :54329 and MySQL 8.4 on :33069, exports ROWLENS_TEST_PG_URL / ROWLENS_TEST_MYSQL_URL
scripts/test-db.sh down
cargo test -p rowlens-config -- --ignored   # tests against the real OS keychain
```

If `ROWLENS_TEST_PG_URL` / `ROWLENS_TEST_MYSQL_URL` are unset, those tests print "skipping" and pass. Shared test helpers are in `crates/*/tests/common/mod.rs`.

CI runs the PG/MySQL integration tests against these TLS-enabled databases. Before pushing, run fmt check, clippy and `cargo test --workspace` with `scripts/test-db.sh up` active, so those tests actually run and are not skipped.

Linux builds need `libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev libfontconfig-dev libfreetype-dev`. The Rust toolchain is pinned to 1.100 in `rust-toolchain.toml`, with edition 2024. In the dev profile, dependencies are built at `opt-level = 2` because GPUI is too slow in pure debug builds.

Packaging: `scripts/package.sh` builds Linux/macOS packages into `dist/`, `scripts/package-macos.sh --universal` builds universal macOS packages, and `scripts/package-windows.ps1` builds Windows packages. `.github/workflows/release.yml` builds releases on `v*` tags. `scripts/generate-manifests.sh [version]` generates Homebrew Cask, Scoop and Winget manifests from `dist/SHA256SUMS`, so run it after packaging. `scripts/install.sh` downloads assets from GitHub Releases.

Runtime env vars: `ROWLENS_DATABASE_URL` connects at startup without saving the connection; `ROWLENS_CONFIG_DIR` overrides the config directory.

## Architecture

The Cargo workspace is in `crates/`. Library crates hold the pure logic and have unit tests. `rowlens-app` (GPUI) only holds UI and wiring. New logic belongs in a library crate, not in `rowlens-app`.

- **`rowlens-core`** defines `ConnectionConfig` (including `SslMode`, `Environment`, `SshConfig`), `Value`, `Error`, and the async `Driver` / `Connection` / `CancelHandle` traits (`driver.rs`). Query results are a `QueryStream` of `QueryEvent`s (`Columns → Rows… → Done`), streamed in batches.
- **`rowlens-drivers`** implements those traits:
  - PostgreSQL uses tokio-postgres + rustls, MySQL uses mysql_async, and SQLite uses bundled rusqlite.
  - `driver_for(kind)` returns the driver for a connection kind.
  - SSH connections are wrapped in `ssh::Tunneled` (russh), which delegates every `Connection` method.
  - `registry.rs` lists planned driver families too, but only entries with `available` set may be offered in the UI.
- **Adding a server-side capability** means adding a method to the `Connection` trait, with a default `Unsupported` error where that makes sense. Then implement it for all three drivers **and** forward it in `Tunneled`.
- **`rowlens-sql`** holds the dialect-aware tooling:
  - lexer and script splitter (handles `$$` bodies, MySQL `DELIMITER`, `BEGIN…END`)
  - parser, statement classifier and completion
  - inspections, formatter and refactorings
  - `rewrite.rs`, which pushes grid filters, sorting and paging down to the server as SQL
  - the query builder model and AI prompt helpers
- **`rowlens-meta`** holds the schema object models, DDL generation and diffs. **`rowlens-introspect`** fills those models from each database.
- **`rowlens-compare`** (schema/data compare), **`rowlens-transfer`** (import/export/transfer, `DriverSource`/`DriverSink`), **`rowlens-export`** (streaming writers), **`rowlens-diagram`** (ER diagram and query canvas), **`rowlens-report`** (HTML/PDF) and **`rowlens-ai`** (Anthropic/Gemini/OpenAI clients) are feature crates that the app calls.
- **`rowlens-config`** owns the TOML stores under the config dir (`connections.toml` with mode 0600, `consoles.toml`, `settings.toml`, `snippets.toml`, `history.jsonl`) and the secret store (`secrets.rs`). Always get it through `shared_secret_store()`: on macOS it is `FileSecrets` (AES-GCM `secrets.enc`, key = `.secrets.key` mixed with the hardware id, both 0600), filled once per secret from the Keychain, because the Keychain asks for the login password after every update of an ad-hoc signed build; on Windows/Linux it is the OS credential store. Passwords, SSH passphrases and API keys never go to plain-text files or logs, and `Debug` impls must mask them.
- **`rowlens-app`**: `main.rs` declares the GPUI actions and keybindings, and `workspace.rs` is the root view. Each feature is in its own module (`console.rs`, `results.rs`/`grid.rs`, `explorer.rs`, `data_tools/`, …).

### Control sizes

Every `Button`, `Input`, `Select` and `Checkbox` uses `.small()`, so controls share one height across the app. The only exception is an icon-only button inside a dense row (a tab's close ×, a tree or grid row action), which uses `.xsmall()` so the row does not grow.

### Threading model

Drivers run on a dedicated Tokio runtime, and the UI runs on GPUI's main-thread executor. UI code must not block:

- Database and network I/O go through `runtime::run(future)` in `crates/rowlens-app/src/runtime.rs`.
- Blocking work, such as the keychain or file I/O, goes through `runtime::blocking`.
- CPU-heavy work uses `cx.background_spawn`.

### Data-safety conventions

Every write the app performs must produce SQL that the user can preview. It must run inside a transaction or savepoint where the database allows it, respect read-only connections, and ask for confirmation on Production connections.

## Project docs

`docs/SPEC-remaining-sprints.md`, written in Vietnamese, is the sprint roadmap (S7–S19) and defines the Definition of Done:

- fmt and clippy are clean;
- new logic has tests, including PG/MySQL integration tests;
- README usage and shortcuts are updated;
- each report states what was and was not manually verified in the running UI.

`docs/index.html` is the GitHub Pages landing site. `docs/LAUNCH_KIT.md`, written in Vietnamese, holds go-to-market and launch material such as the demo script and post copy. It does not describe the code.
