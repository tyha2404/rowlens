# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

Rowlens is a native database IDE written 100% in Rust: the UI uses GPUI through `gpui-kit`, and it supports PostgreSQL, MySQL/MariaDB, SQL Server, SQLite, MongoDB and Redis, plus PostgreSQL/MySQL-compatible servers (CockroachDB, YugabyteDB, TimescaleDB, Supabase, Neon, TiDB, PlanetScale). The default branch is `master`.

## Commands

```sh
cargo run -p rowlens-app                            # run the app (binary: `rowlens`)
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings   # CI fails on any warning
cargo test --workspace                             # unit tests + SQLite; tests of other databases skip themselves
cargo test -p rowlens-sql                           # one crate
cargo test -p rowlens-drivers --test postgres       # one integration test file
cargo test -p rowlens-sql split::tests::some_name   # one test by path filter
```

Integration tests for every database except SQLite need Docker:

```sh
eval "$(scripts/test-db.sh up)"   # starts PG 17 (TLS on, self-signed) on :54329 and MySQL 8.4 on :33069, exports ROWLENS_TEST_PG_URL / ROWLENS_TEST_MYSQL_URL
eval "$(scripts/test-db.sh compat)" # + CockroachDB :26258 and TiDB :4001 (ROWLENS_TEST_COCKROACH_URL / ROWLENS_TEST_TIDB_URL)
eval "$(scripts/test-db.sh mssql)"   # + SQL Server :14334 (ROWLENS_TEST_MSSQL_URL); Azure SQL Edge on arm64, because the SQL Server image crashes under qemu
eval "$(scripts/test-db.sh nosql)"   # + MongoDB :27018 and Redis :63799 (ROWLENS_TEST_MONGO_URL / ROWLENS_TEST_REDIS_URL)
scripts/test-db.sh down
```

When a `ROWLENS_TEST_*_URL` is unset, its tests skip themselves and still pass. Shared test helpers are in `crates/*/tests/common/mod.rs`.

On Linux, CI starts all four database groups; on macOS it runs clippy and the tests without databases. Before pushing, run `scripts/tdd gate --no-feature`: it runs the same checks as CI (fmt, clippy, the two scripts below) and every test with all databases up.

- `scripts/third-party-licenses.py --check` fails when dependencies changed: run it without `--check` and commit `THIRD_PARTY_LICENSES.txt`.
- `scripts/spec-coverage.py` fails when a requirement of `SPEC.md` is missing from `docs/test-coverage.md`.

Linux builds need `libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev libfontconfig-dev libfreetype-dev`. The Rust toolchain is pinned to 1.100 in `rust-toolchain.toml`, with edition 2024. In the dev profile, dependencies are built at `opt-level = 2` because GPUI is too slow in pure debug builds. `cargo build --profile fast-release` is a release-like build without LTO, much faster to build.

Packaging: `scripts/package.sh` builds Linux/macOS packages into `dist/`, `scripts/package-macos.sh --universal` builds universal macOS packages, and `scripts/package-windows.ps1` builds Windows packages. `.github/workflows/release.yml` builds releases on `v*` tags. `scripts/generate-manifests.sh [version]` generates Homebrew Cask, Scoop and Winget manifests from `dist/SHA256SUMS`, so run it after packaging. `scripts/install.sh` downloads assets from GitHub Releases.

Runtime env vars: `ROWLENS_DATABASE_URL` connects at startup without saving the connection; `ROWLENS_CONFIG_DIR` overrides the config directory; `ROWLENS_EXTRA_DATABASE_URLS` offers extra connections in the data tools; `ROWLENS_BACKEND=x11` keeps X11 in a Wayland session.

## Tests and specs in Rowlens

The workflow itself is in the last section of this file and in `docs/sdd-tdd.md` (in Vietnamese). What is special here:

- `scripts/tdd` takes the arguments of `cargo test`: `scripts/tdd red T004 -p rowlens-sql my_test`. `scripts/tdd gate` also starts every test database; stop them with `scripts/test-db.sh down`.
- **unit** tests are in the library crate, next to the logic; **integration** tests in `crates/*/tests/`, on every real database the behavior is for; **e2e** tests in `crates/rowlens-app/src/*_ui_tests.rs`: a real view in a GPUI test window, driven by clicks and keys, on a real connection.
- Features older than this workflow have no `specs/` folder: `SPEC.md` is their spec and `docs/test-coverage.md` lists the tests and gaps of each requirement (`scripts/spec-coverage.py` checks it, and CI runs it). Before changing one, write `Characterize:` tests for the gaps you are about to touch, and update its row.
- The Rowlens rules for the `speckit-*` steps and templates are in `.specify/project/`. After changing them, or to update the workflow, run `sdd-tdd init` (`uv tool install git+https://github.com/tyha2404/sdd-tdd`).

## Architecture

The Cargo workspace is in `crates/`. Library crates hold the pure logic and have unit tests. `rowlens-app` (GPUI) only holds UI and wiring. New logic belongs in a library crate, not in `rowlens-app`.

- **`rowlens-core`** defines `Product` (what the user picks in the connection dialog; each maps to a `DriverKind` with its own port, TLS default and URL scheme, so compatible servers need no new driver), `ConnectionConfig` (including `SslMode`, `Environment`, `SshConfig`), `Value`, `Error`, and the async `Driver` / `Connection` / `CancelHandle` traits (`driver.rs`). Query results are a `QueryStream` of `QueryEvent`s (`Columns → Rows… → Done`), streamed in batches.
- **`rowlens-drivers`** implements those traits:
  - PostgreSQL uses tokio-postgres + rustls, MySQL uses mysql_async, SQL Server uses tiberius (TDS, rustls; cancel is a TDS attention, `terminate` is `KILL spid`), and SQLite uses bundled rusqlite. MongoDB (`mongodb` crate) and Redis (`redis` crate) are not SQL (`DriverKind::is_sql()` is false): statements are JSON command documents / redis-cli commands, split and classified by `rowlens_sql::commands` instead of the SQL tooling, and they have no transactions (every command applies at once).
  - `driver_for(kind)` returns the driver for a connection kind.
  - SSH connections are wrapped in `ssh::Tunneled` (russh), which delegates every `Connection` method.
  - `registry.rs` lists planned driver families too, but only entries with `available` set may be offered in the UI.
- **Adding a server-side capability** means adding a method to the `Connection` trait, with a default `Unsupported` error where that makes sense. Then implement it for every driver it applies to **and** forward it in `ssh::Tunneled`: a method with a default that is not forwarded compiles, but silently uses the default over SSH.
- **`rowlens-sql`** holds the dialect-aware tooling:
  - lexer and script splitter (handles `$$` bodies, MySQL `DELIMITER`, `BEGIN…END`)
  - parser, statement classifier and completion
  - inspections, formatter and refactorings
  - `rewrite.rs`, which pushes grid filters, sorting and paging down to the server as SQL
  - the query builder model and AI prompt helpers
- **`rowlens-meta`** holds the schema object models, DDL generation and diffs. **`rowlens-introspect`** fills those models from each database.
- **`rowlens-compare`** (schema/data compare), **`rowlens-transfer`** (import/export/transfer, `DriverSource`/`DriverSink`), **`rowlens-export`** (streaming writers), **`rowlens-diagram`** (ER diagram and query canvas), **`rowlens-report`** (HTML/PDF) and **`rowlens-ai`** (Anthropic/Gemini/OpenAI clients) are feature crates that the app calls.
- **`rowlens-import`** reads connections saved by other tools (DataGrip, DBeaver, pgAdmin, …; `docs/importing-connections.md`). It only reads files: the app shows the result and saves what the user picks.
- **`rowlens-updater`** checks GitHub Releases and replaces the app. Verification fails closed (`SHA256SUMS`, a minisign signature when `ROWLENS_UPDATE_PUBKEY` is embedded at build time, the macOS Team ID); keep it that way.
- **`rowlens-config`** owns the TOML stores under the config dir (`connections.toml` with mode 0600, `consoles.toml`, `settings.toml`, `snippets.toml`, `history.jsonl`) and the secret store (`secrets.rs`). Always get it through `shared_secret_store()`: on every platform it is `FileSecrets` (AES-GCM `secrets.enc`, key = `.secrets.key` mixed with the machine id, both 0600). The OS keychain is never used, because the macOS Keychain asks for the login password after every update of an ad-hoc signed build. Passwords, SSH passphrases and API keys never go to plain-text files or logs, and `Debug` impls must mask them.
- **`rowlens-app`**: `main.rs` declares the GPUI actions and keybindings, and `workspace.rs` is the root view. Each feature is in its own module (`console.rs`, `results.rs`/`grid.rs`, `explorer.rs`, `data_tools/`, …).

### Patched gpui-component

`vendor/gpui-component` is a local copy of gpui-component 0.12.0, used through `[patch.crates-io]`. Mark every change there with a `Rowlens patch:` comment that says why, so the patches can be found and carried over on an upgrade.

### Theme

`DESIGN.md` has the color roles and rules. Colors come from `cx.theme()`, never from literals in view code. `design/tokens.json` holds the shared tokens and `design/theme-map.json` maps them to keys of `crates/rowlens-app/assets/theme.json`; after changing a token, run `scripts/den-vang check --fix` to write it into the theme.

### Control sizes

Every `Button`, `Input`, `Select` and `Checkbox` uses `.small()`, so controls share one height across the app. The exceptions are inside dense rows, which must not grow: an icon-only button there (a tab's close ×, a tree or grid row action) uses `.xsmall()`, and so does the cell editor of a Compact grid when the UI font is too large for `.small()`.

### Tool tab layout

Tool tabs that take settings and then run something (transfer, import, export, compare, dump, restore) are built from `tool_ui.rs`: heading, `sides` (from → to), `options`, content, and a `footer` with the status on the left and the main button last on the right. Do not restyle these parts in a single tool. Views that are mostly an editor or a canvas (DDL, SQL Diff, ER diagram, table designer) keep a toolbar on top instead.

### Threading model

Drivers run on a dedicated Tokio runtime, and the UI runs on GPUI's main-thread executor. UI code must not block:

- Database and network I/O go through `runtime::run(future)` in `crates/rowlens-app/src/runtime.rs`.
- Blocking work, such as the secret store or file I/O, goes through `runtime::blocking`.
- CPU-heavy work uses `cx.background_spawn`.

### Data-safety conventions

Every write the app performs must produce SQL that the user can preview. It must run inside a transaction or savepoint where the database allows it, respect read-only connections, and ask for confirmation on Production connections.

## Project docs

`docs/SPEC-remaining-sprints.md`, written in Vietnamese, is the sprint roadmap (S7–S19) and defines the Definition of Done:

- fmt and clippy are clean;
- new logic has tests, including integration tests on the real databases it is for;
- README usage and shortcuts are updated;
- each report states what was and was not manually verified in the running UI.

`docs/index.html` is the GitHub Pages landing site. `docs/LAUNCH_KIT.md`, written in Vietnamese, holds go-to-market and launch material such as the demo script and post copy. It does not describe the code.

<!-- sdd-tdd:start -->
## Workflow: spec first, test first

New features and changes to what the user sees go through Spec Kit, with TDD inside it (`docs/sdd-tdd.md`):
`/speckit-specify` → `/speckit-plan` → `/speckit-tasks` → `/speckit-analyze` → `/speckit-implement` →
`/speckit-converge`. Wait for the user's review after the spec, the plan and the tasks.
`.specify/memory/constitution.md` holds the principles.

```sh
scripts/tdd suites                        # the test suites of this project (.specify/tdd.json)
scripts/tdd red   T004 [@suite] <test>    # the new test must fail (recorded in specs/<feature>/tdd.md)
scripts/tdd green T004 [@suite] <test>    # the same test must pass
scripts/tdd gate                          # red and green for every test task, linters, every suite
scripts/tdd gate --no-feature             # the same without a feature: bug fixes, refactoring, CI
```

A feature needs unit, integration and e2e tests, unless `plan.md` gives a reason (`scripts/tdd check` enforces this).

A bug fix needs no spec: write a test that reproduces the bug, record it with `scripts/tdd red BUG-12 [@suite] <test>`, fix the
bug, then record `green` with the same id and arguments. The id is the ticket's, or a short name such as `BUG-empty-cart`. Docs,
packaging and pure styling are done directly.

The `speckit-*` skills, `scripts/tdd` and `.specify/` (except `memory/`, `project/` and `tdd.json`) are installed by `sdd-tdd`. Do
not edit them by hand: rules of this project for a step or template go into `.specify/project/`, then run `sdd-tdd init` again.
<!-- sdd-tdd:end -->

<!-- den-vang:start -->
## Desktop App Standard (den-vang)

When building or changing a desktop app in this repository, read `.den-vang/standard/index.md` first and follow the rules in `.den-vang/standard/`.

- New app: use the `den-vang-new-app` skill.
- New or changed page: use the `den-vang-new-page` skill.
- Code review: use the `den-vang-review` skill.
- Before finishing any change, run `scripts/den-vang check`.
<!-- den-vang:end -->
