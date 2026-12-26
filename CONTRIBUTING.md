# Contributing to Rowlens

Bug reports, ideas and pull requests are welcome. For a large change, open an
issue first so we can agree on the approach.

## Set up

The Rust version is pinned in `rust-toolchain.toml`. On Linux, install:

```sh
sudo apt-get install libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libvulkan-dev libfontconfig-dev libfreetype-dev
cargo run -p rowlens-app
```

[CLAUDE.md](CLAUDE.md) describes the architecture. In short: logic goes in a
library crate with tests, and `rowlens-app` only holds UI and wiring.

## How changes are made

Start with a test that fails, then write the code that makes it pass. For a bug,
that test reproduces the bug, at the level where it shows: unit, integration (a
real database) or e2e (a real view in a test window). Larger features begin with a reviewed spec in
`specs/`, made with [Spec Kit](https://github.com/github/spec-kit);
[docs/sdd-tdd.md](docs/sdd-tdd.md) (in Vietnamese) describes the steps, and
`scripts/tdd.sh` checks them.

## Before you open a pull request

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
eval "$(scripts/test-db.sh up)"      # PostgreSQL and MySQL in Docker
cargo test --workspace
scripts/test-db.sh down
```

- Tests skip themselves when their database is not running. The `compat`,
  `mssql` and `nosql` arguments start CockroachDB / TiDB, SQL Server, and
  MongoDB / Redis.
- If you changed dependencies, run `scripts/third-party-licenses.py` and commit
  the result.
- Every write to a database must be previewable as SQL, respect read-only
  connections and ask for confirmation on Production connections.

Contributions are accepted under the project's [Apache-2.0 license](LICENSE).
