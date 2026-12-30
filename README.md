<p align="center"><img src="docs/img/logo.svg" width="96" height="96" alt="Rowlens logo" /></p>

# Rowlens

**A fast, native database client for PostgreSQL, MySQL / MariaDB, SQL Server, SQLite, MongoDB and Redis.**

Rowlens is a desktop client written 100% in Rust. It has no Electron and no JVM, starts quickly, stays light on memory, and runs on macOS, Linux and Windows.

[Download](https://github.com/tyha2404/rowlens/releases) · [Website](https://tyha2404.github.io/rowlens/) · [Changelog](CHANGELOG.md) · [Report a bug](https://github.com/tyha2404/rowlens/issues)

![Rowlens with a SQL query, its results grid and the Explorer](docs/img/rowlens-app.png)

---

## Features

**Connect**
- PostgreSQL, MySQL / MariaDB, SQL Server and SQLite, plus servers that speak the PostgreSQL or MySQL protocol: CockroachDB, YugabyteDB, TimescaleDB, Supabase, Neon, TiDB and PlanetScale. Pick one in the connection's **Type** list and its port, TLS mode and URL scheme are filled in
- MongoDB and Redis without SQL: write a MongoDB JSON command (`{"find": "users", "limit": 20}`) or a `redis-cli` command (`HGETALL user:1`). Results stream into the same grid. MongoDB connects to one host: Atlas `mongodb+srv://` addresses are not supported yet. Commands apply at once (no rollback); schema editing, dump, EXPLAIN and completion are not available for these two
- SQL Server and Azure SQL over TLS. Not available yet: EXPLAIN plans, Windows authentication
- TLS, built-in SSH tunnels (agent, password or key file) with optional jump hosts (`ProxyJump`: list `[user@]host[:port]` hosts to pass through, in order; each signs in like the SSH server), and several connections open at once, each with an environment badge (Development, Staging, **Production**)
- Import connections from DataGrip, DBeaver, pgAdmin, TablePlus, MongoDB Compass and a dozen other tools instead of retyping them: **File ▸ Import Connections…** ([what it finds, and which passwords come across](docs/importing-connections.md))
- Passwords and API keys are never stored in plain text: they go to an encrypted file tied to your computer

**Explorer**
- One tree for every saved connection: databases, schemas, tables, partitions, views, routines, sequences, triggers, keys and columns
- A toolbar with New connection, Locate (reveals the active console's table), a Databases filter, Collapse all and Refresh, and an always-visible search box (`Ctrl+K` jumps to it, `Esc` clears it). While you search, the matched part of each name is highlighted, the box shows how many rows matched, and a `↵` marks the row Enter opens. A hidden database is still found by search: click it (or press Enter) to make it the active database, highlighted like a table. It stays active after you clear the search
- Arrows and indent guides show what is open and what belongs where; groups show their size (`Tables 12`), and a connection's icon shows its state (green dot connected, red dot failed)
- Hover a row for its quick action: open a table's data, a new console on a connection or database, refresh a schema, or a new table in the Tables group
- Long names are shortened with an ellipsis everywhere; hover shows the full text
- Open a console with **New Console**, `Ctrl+T`, or a right-click on a connection, database or schema. The right-click menu also has View DDL, Edit / New table, ER Diagram, Query Builder, Import, Dump / Restore and Dashboard

**Write SQL**
- Autocomplete for tables, columns, aliases and keywords
- Joins from foreign keys: after `JOIN`, related tables come first and bring their alias and `ON` condition; after `ON`, the whole condition is offered
- Risky statements are underlined as you type (missing `WHERE`, unknown columns, `= NULL`…); `Alt+Enter` fixes `= NULL`, expands `*` and qualifies columns
- Formatter, rename refactoring, query parameters, and `EXPLAIN` plans as a tree
- Every tab has its own session and is restored when you reopen the app, tool tabs included. A tab shows `[connection · database]` and shortens long names
- Query history per connection and database, plus saved queries with folders and tags

**Browse and edit data**
- A results grid that streams large results without freezing, with server-side paging, filtering and sorting
- Edit cells, add or delete rows, preview the SQL, then save in one transaction
- Select many rows by dragging, Shift-click or clicking the corner of the row-number column (select all). Delete, restore, revert, duplicate, copy and "Save selected rows as" then act on every selected row
- JSON and arrays shown as a tree, copy in several formats, paste rows from Excel
- Comfortable or compact rows, and a separate font for the interface, in **Settings → Appearance**

**Work safely**
- Production writes ask for confirmation. Editor SQL runs in a manual transaction (Commit / Rollback) with an open-time badge
- Warnings for `UPDATE` / `DELETE` without `WHERE`, `DROP` and `TRUNCATE`
- Read-only connections, and a log of committed changes with undo SQL: every change saved from the grid, and console `UPDATE` / `DELETE` statements on one table with a primary key (up to 1,000 rows)
- Errors say what failed and where: a foreign key error names the constraint and the tables involved (PostgreSQL, MySQL/MariaDB, SQL Server), and the server's own message and detail are kept under the plain-language summary

**Tools**
- Table designer, DDL viewer, ER diagrams and a visual query builder
- Schema compare and data compare, with migration scripts
- Import CSV, Excel and JSON; export to CSV, Excel, JSON, XML, Markdown, HTML, SQL and PDF reports
- Copy tables between connections, even across database types
- Dump and restore without external tools, including `.sql.gz`. Restore also reads plain-text `pg_dump` and `mysqldump` files and T-SQL scripts with `GO`
- Server dashboard with live charts, sessions, locks and settings (SQLite shows file details and settings only)
- **AI assistant** (Claude, Gemini, OpenAI-compatible) that writes, explains and fixes SQL. It sends your schema and the statement open in the console, never query results; turn both off with "Send the schema and the console statement" in Settings → AI Assistant. It reads table and column comments, keys, indexes and CHECK rules, picks the tables that matter for large databases (Vietnamese questions included), warns when a query names a table or column your database does not have, and keeps your chats: browse, search, pin, copy or delete them from the clock button (turn saving off in Settings → AI Assistant)

Light and dark themes are included.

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

**Updates.** Rowlens checks GitHub Releases on startup (one request to `api.github.com`; turn it off in **Settings → Updates**). A banner offers **Update & Restart**, and the download must match the release's `SHA256SUMS` first. If a console has an open transaction, Rowlens asks before restarting. Installs managed by Homebrew, Scoop, WinGet or a Linux package manager are not replaced; Rowlens shows the command to run instead.

---

## Getting started

1. Open Rowlens and click **Connections**.
2. Pick the database type and fill in the host and user, or paste a connection URL and click **Fill form**.
3. Click **Test Connection**, then **Save & Connect**.
4. Double-click a table in the explorer, or type SQL in a console and press `Ctrl+Enter`.

Coming from DataGrip, DBeaver, pgAdmin, TablePlus or MongoDB Compass? Skip steps 1 to 3: **File ▸ Import Connections…** finds what they saved on this computer. Pick a kind of database, tick the connections you want, and they are in the Explorer. Some tools' passwords come across (DBeaver, Navicat, HeidiSQL, `~/.pgpass` and others: [the full list](docs/importing-connections.md)); you enter the rest the first time you connect.

To connect without saving anything, start Rowlens with `ROWLENS_DATABASE_URL=postgres://user:pass@host/db`.

---

## Keyboard shortcuts

On macOS use `Cmd` instead of `Ctrl` (except `Ctrl+Space` / `Alt+Space`).

| Shortcut | Action |
| --- | --- |
| `Ctrl+Enter` | Run the statement at the cursor |
| `Ctrl+Shift+Enter` | Run the whole script |
| `Ctrl+.` | Cancel the running query |
| `Ctrl+Alt+Enter` / `Ctrl+Alt+Backspace` | Commit / roll back the open transaction |
| `Ctrl+Z` / `Ctrl+Shift+Z` | Undo / redo in the editor (also `Ctrl+Y`, except on macOS) |
| `Ctrl+Space` / `Alt+Space` | Autocomplete (`Alt+Space` on macOS) |
| `Alt+Enter` | Quick fixes and refactorings |
| `Shift+F6` | Rename symbol |
| `Ctrl+Alt+L` | Format SQL |
| `Ctrl+E` / `Ctrl+Shift+E` | Explain plan / Explain analyze |
| `Ctrl+T` / `Ctrl+W` | New / close tab |
| `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` | Move the tab left / right (or drag it; `Ctrl` on macOS too) |
| `Ctrl+Shift+P` | Command palette: search every menu command |
| `Ctrl+P` | Quick Open: jump to a table, view or saved query |
| `Ctrl+D` | Save the selection or script as a saved query |
| `Ctrl+K` / `Ctrl+Alt+F` | Jump to the Explorer search box |
| `Ctrl+Alt+E` | Query history |
| `Ctrl+I` | AI assistant |
| `Ctrl+,` | Settings |
| `Ctrl+Q` | Quit |

Quick Open searches the tables and views of schemas that are already loaded (the Explorer loads a schema when you expand it, and the current one on connect) and your saved queries. Typing `oi` finds `order_items`.

Every command above is also in the menu bar (File, Edit, Query, Tools, View, Help). macOS shows it at the top of the screen, with About, Settings and Quit under the **Rowlens** menu. On Linux and Windows the menu bar is drawn at the top of the window. On macOS, items that do not apply right now (a grid command while the editor has focus) are greyed out. The Tools items that need a SQL connection tell you so when the active connection is MongoDB or Redis.

In the results grid: `F2` edits the cell, `Esc` cancels the edit, `Ctrl+A` (or a click on the row-number header) selects everything, `Shift`+arrows extend the selection, `Ctrl+C` / `Ctrl+V` copy and paste rows, `Ctrl+S` saves edits.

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

Packages are built with `scripts/package.sh` (Linux / macOS), `scripts/package-macos.sh --universal` or `scripts/package-windows.ps1`, and written to `dist/`.

## Contributing

Bug reports, ideas and pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md). Report security problems privately, as described in [SECURITY.md](SECURITY.md).

## Roadmap

- DuckDB and ClickHouse, and a dedicated document / key browser for MongoDB and Redis
- Signed and notarized macOS builds

## License

[Apache-2.0](LICENSE). The licenses of the bundled fonts and libraries are in [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).
