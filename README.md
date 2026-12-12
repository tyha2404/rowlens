<p align="center"><img src="docs/img/logo.svg" width="96" height="96" alt="Rowlens logo" /></p>

# Rowlens

**A fast, native database editor for PostgreSQL, MySQL / MariaDB, SQL Server, SQLite, MongoDB and Redis.**

Rowlens is a desktop SQL client written 100% in Rust. It has no Electron and no JVM, starts quickly, stays light on memory, and runs on macOS, Linux and Windows.

[Download](https://github.com/tyha2404/rowlens/releases) · [Website](https://tyha2404.github.io/rowlens/) · [Report a bug](https://github.com/tyha2404/rowlens/issues)

---

## Features

**Connect anywhere**
- PostgreSQL, MySQL / MariaDB, SQL Server and SQLite
- Servers that speak the PostgreSQL or MySQL protocol, through the same drivers: CockroachDB, YugabyteDB, TimescaleDB, Supabase and Neon (PostgreSQL); TiDB and PlanetScale (MySQL). Pick one in the connection's **Type** list and its port, user, TLS mode and URL scheme are filled in; the server's real version is shown once connected
- MongoDB and Redis, without SQL: a statement is a MongoDB JSON command document (`{"find": "users", "filter": {"age": {"$gt": 30}}, "limit": 20}`, `"$db"` picks another database for one statement) or a Redis command in `redis-cli` style (`HGETALL user:1`). `VIEW <key> [limit]` reads a key whatever its type. Double-click a collection or key to open it in a console. Results stream into the same grid (MongoDB documents as JSON, Redis replies as rows). Every command applies at once: there is no rollback, Production connections still ask for confirmation, and read-only connections only run read commands. Not available for these two: schema editing, dump/transfer, EXPLAIN, completion (the SQL-only entries of the Tools menu are greyed out for them)
- SQL Server and Azure SQL (TDS over TLS, SQL logins): `[bracket]` names, `GO` batch separators, `OFFSET … FETCH` paging, grid editing, schema browsing, and cancel that keeps the session. Not available yet on SQL Server: EXPLAIN plans, upsert import, Windows (integrated) authentication
- TLS / SSL and built-in SSH tunnels (agent, password or key file)
- Passwords and API keys never stored in plain text: they go to an encrypted file tied to your computer, so updates never ask for your keychain password
- Several connections open at once, each with its environment badge (Development, Staging, **Production**)

**Database explorer**
- One tree for every saved connection (with live state dots): databases, schemas, tables, partitions (and sub-partitions), views, routines, sequences, triggers, keys and columns
- Focus one database per connection: each open connection keeps its own focus. The picker above the tree lists the databases of every connected source, grouped by connection, and the `· db ▾` on a connection row switches that connection's database in place. The focus of each connection is remembered across restarts (and re-applied when it reconnects). You can also show all databases, or hide the ones you don't use
- Type to search across connections; the explorer follows the active console
- Small, quick animations (tab switches, new Output lines, rows appearing in the tree, connection state dots) that follow the system's reduced-motion setting
- Partitioned tables (PostgreSQL, MySQL) list their partitions with short bounds, sub-partitions included; double-click one to see only its rows. View DDL writes the whole partition tree with row estimates and sizes
- Right-click for New Console, View DDL, Edit / New table, ER Diagram, Query Builder, Import, Dump / Restore, Dashboard and more

**Write SQL comfortably**
- Smart autocomplete for tables, columns, aliases, keywords and clauses
- Errors and risky statements are underlined as you type (unknown or ambiguous columns, missing `WHERE`, `= NULL`…), with quick fixes on `Alt+Enter`; server errors highlight the offending spot in your SQL
- SQL formatter (the **Format** button in the console toolbar or `Ctrl+Alt+L`; formats the selection, or the whole editor; keyword case, indent and comma style are set in Settings → Editor), rename refactoring, query parameters, `EXPLAIN` / `EXPLAIN ANALYZE` plans as a tree
- Every tab has its own session; tabs are restored when you reopen the app
- Consoles opened on a database, a table or an object stay on that database; `Ctrl+T` opens a console with a database picker. SQL from tools and history always opens on its own connection and database
- Query history per connection and database, plus saved queries with folders and tags

**Browse and edit data**
- Fast results grid that streams large results without freezing, with paging always on
- Filter and sort on the server: a filter popup on every column (conditions or a checklist of distinct values), follow foreign keys with one click
- Copy selected cells (plain text, CSV, JSON, SQL, Markdown…), edit cells, add or delete rows, preview the SQL, then save in one transaction
- JSON and array values shown as a tree, paste rows straight from Excel

**Work safely**
- Production writes ask for confirmation. SQL from the editor runs in a manual transaction (Commit / Rollback), with a badge that shows how long it has been open (and a configurable warning threshold); grid edits commit once confirmed, unless a transaction is already open. Closing tabs or quitting with open transactions or unsaved edits asks first
- Warnings for `UPDATE` / `DELETE` without `WHERE`, `DROP`, `TRUNCATE`
- Read-only connections and a log of every committed data change, with the old values and undo SQL

**Tools**
- Table designer, DDL viewer, ER diagrams (SVG export, saved layouts) and a visual query builder
- Schema compare and data compare with migration / sync scripts, and an SQL diff
- Import CSV, Excel and JSON; export to CSV, TSV, Excel, JSON, JSON Lines, XML, Markdown, HTML, SQL `INSERT` / `UPDATE` / upsert, and printable HTML / PDF reports
- Copy tables between connections, even between different database types; save import and transfer settings as presets
- Dump / backup (structure, data or both, per table) with a fast native engine or `pg_dump` / `mysqldump` / `sqlite3`; restore `.sql` and `.sql.gz` files of any size
- Server dashboard: live charts (sessions, transactions, tuples, block I/O), sessions with the blocking tree and Cancel / Kill, locks, prepared transactions and server settings
- **AI assistant** (Claude, Gemini, OpenAI-compatible): writes, explains and fixes SQL. It only sends your schema, never your rows.

Light and dark themes are included. The whole app uses the bundled JetBrains Mono font (changeable in Settings).

---

## Install

**macOS / Linux**, quick install:

```sh
curl -fsSL https://raw.githubusercontent.com/tyha2404/rowlens/master/scripts/install.sh | sh
```

Or download a package from [Releases](https://github.com/tyha2404/rowlens/releases):

| Platform | Package |
| --- | --- |
| macOS (Apple Silicon & Intel) | `.dmg`, `.zip` |
| Linux | `.deb`, `.tar.gz` |
| Windows | `-setup.exe` installer, portable `.zip` |

> **macOS:** if the app is blocked as coming from an unidentified developer, run
> `xattr -cr /Applications/Rowlens.app` once.

### Updates

Rowlens checks GitHub Releases for a newer version when it starts (it sends
one request to `api.github.com`, nothing about you or your databases). Turn
this off in **Settings → Updates → Automatically check for updates on
startup**; **Check for Updates** there, or the version button in the status
bar, checks by hand.

When a new version is found, a banner offers **Update & Restart**, **Release
Notes**, **Skip** (this version) and **Dismiss**. Before anything is replaced,
the download must match the release's `SHA256SUMS` (signed with minisign when
the build embeds a public key), and on macOS a signed app must be replaced by
one from the same developer. If a console holds an open transaction, Rowlens
asks first, because restarting rolls it back.

Installs managed by Homebrew, Scoop, WinGet or a Linux package manager are
not replaced: Rowlens tells you the command to update instead (for example
`brew upgrade --cask rowlens`). The Windows installer puts Rowlens in Program
Files, so there you run the new `-setup.exe` instead. Builds from source never
update themselves.

---

## Getting started

1. Open Rowlens and click **Connections**.
2. Pick the database type, fill in the host and user (or paste a connection URL and click **Fill form**).
3. Click **Test Connection**, then **Save & Connect**.
4. Double-click a table in the explorer to see its data, or type SQL in the console and press `Ctrl+Enter`.

To connect without saving anything, start Rowlens with
`ROWLENS_DATABASE_URL=postgres://user:pass@host/db`. If a saved connection
already points to the same place, Rowlens opens that one instead. To keep an
unsaved connection, open **Connections** and press **Save** next to it under
*Open but not saved*.

---

## Keyboard shortcuts

On macOS use `Cmd` instead of `Ctrl` (except `Ctrl+Space` / `Alt+Space`).

| Shortcut | Action |
| --- | --- |
| `Ctrl+Enter` | Run the statement at the cursor |
| `Ctrl+Shift+Enter` | Run the whole script |
| `Ctrl+.` | Cancel the running query |
| `Ctrl+Space` / `Alt+Space` | Autocomplete (`Alt+Space` on macOS, where `Ctrl+Space` switches the input source) |
| `Alt+Enter` | Quick fixes and refactorings |
| `Shift+F6` | Rename symbol |
| `Ctrl+Alt+L` | Format SQL (selection or whole editor) |
| `Ctrl+E` / `Ctrl+Shift+E` | Explain plan / Explain analyze |
| `Ctrl+T` / `Ctrl+W` | New / close tab (middle-click a tab to close it too) |
| `Ctrl+D` | Save the selection, or the whole console script, as a saved query |
| `Ctrl+Alt+E` | Query history |
| `Ctrl+I` | AI assistant |
| `Ctrl+,` | Settings |
| `Ctrl+Q` | Quit |

In the results grid:

| Shortcut | Action |
| --- | --- |
| `F2` | Edit the cell |
| `Esc` | Cancel the cell edit |
| `Ctrl+C` / `Ctrl+V` | Copy the selection / paste rows |
| `Ctrl+S` | Save grid edits |

---

## Build from source

You need [Rust](https://rustup.rs) (the version is pinned in `rust-toolchain.toml`).

```sh
git clone https://github.com/tyha2404/rowlens.git
cd rowlens
cargo run -p rowlens-app
```

On Linux, install these libraries first:

```sh
sudo apt install libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev libfontconfig-dev libfreetype-dev
```

To build installable packages, use `scripts/package.sh` (Linux / macOS), `scripts/package-macos.sh --universal` or `scripts/package-windows.ps1`. The packages are written to `dist/`.

---

## Contributing

Bug reports, ideas and pull requests are welcome.

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The PostgreSQL and MySQL tests need Docker:

```sh
eval "$(scripts/test-db.sh up)"   # start test databases
cargo test --workspace
scripts/test-db.sh down
```

Compatibility, SQL Server, MongoDB and Redis tests have their own containers (each test is skipped when its URL is not set):

```sh
eval "$(scripts/test-db.sh compat)"   # + CockroachDB and TiDB
eval "$(scripts/test-db.sh mssql)"    # + SQL Server (Azure SQL Edge on Apple Silicon)
eval "$(scripts/test-db.sh nosql)"    # + MongoDB 7 and Redis 7
```

The code is a Cargo workspace in `crates/`. Database drivers are in `rowlens-drivers`, SQL tooling in `rowlens-sql`, schema models in `rowlens-meta` / `rowlens-introspect`, feature crates for compare, transfer, export, diagrams, reports and AI next to them, and the desktop UI (built with [GPUI](https://www.gpui.rs)) in `rowlens-app`. See [CLAUDE.md](CLAUDE.md) for an architecture overview.

---

## Roadmap

- SSH jump hosts
- More databases: DuckDB, ClickHouse; a dedicated document/key browser for MongoDB and Redis
- Signed and notarized macOS builds

## License

[Apache-2.0](https://www.apache.org/licenses/LICENSE-2.0)

The bundled font JetBrains Mono is licensed under the [SIL Open Font License 1.1](crates/rowlens-app/assets/fonts/OFL.txt).
