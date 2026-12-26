# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

This value covers the landing page, `docs/index.html` (static HTML on GitHub Pages). The product itself is a native
desktop app for macOS, Linux and Windows, drawn with GPUI in Rust (`crates/rowlens-app`). It has no HTML or CSS, so
browser tools and the HTML detector do not apply to it. This file is the shared product truth for both.

## Users

**Primary:** backend and full-stack developers who work with databases every day: writing queries, and reading and
editing data across development, staging and production, often with several connections open at once.

Many arrive from another client (DataGrip, DBeaver, pgAdmin, TablePlus, MongoDB Compass) with connections already saved
there.

## Product Purpose

Rowlens is a desktop database IDE: write SQL, browse and edit data, design and compare schemas, and move data, in one
app. It supports PostgreSQL, MySQL/MariaDB, SQL Server, SQLite, MongoDB and Redis, plus servers compatible with
PostgreSQL or MySQL.

It exists to give developers a client that feels native on all three systems and is careful with production databases.

Success measures are not decided. The app has no telemetry, so the available signals are GitHub stars, downloads per
system, and issues from users.

## Positioning

**Native and open source on macOS, Linux and Windows.** Written in Rust with a GPU-drawn UI, with no Electron and no
JVM, under Apache-2.0. This is the lead claim.

Supporting points, in no confirmed order: safety on production, one app for SQL and non-SQL databases, and privacy (no
account, no telemetry).

## Operating Context

- Used on a developer's own computer, for long sessions, beside an editor and a terminal. Work is keyboard-heavy.
- Connections carry an environment badge: Development, Staging or Production.
- Databases are often remote, reached over TLS or through SSH tunnels with jump hosts.
- Installed from GitHub Releases or the install script. Existing connections can be imported from other tools.

## Capabilities and Constraints

- `README.md` lists the current features and `SPEC.md` describes current behavior. Check claims against them.
- Every write the app performs has SQL the user can preview, runs in a transaction or savepoint where the database
  allows it, respects read-only connections, and asks for confirmation on Production.
- Undo SQL covers changes saved from the grid, and console `UPDATE` / `DELETE` statements on one table with a primary
  key, up to 1,000 rows. It does not cover every committed change.
- MongoDB and Redis commands apply at once, with no rollback. Schema editing, dump, EXPLAIN and completion are not
  available for them.
- Not available yet: MongoDB Atlas `mongodb+srv://` addresses; EXPLAIN and Windows authentication for SQL Server.
- The AI assistant is optional and uses the user's own key (Claude, Gemini or OpenAI-compatible). It sends the schema
  and the open console statement, never query results.
- Passwords and API keys are kept in an encrypted file tied to the computer, not in the OS keychain.
- The app checks GitHub Releases once on startup. This can be turned off.
- Terminology used in the UI: Explorer, Console, Results grid, Connections, Quick Open.
- Undecided: whether there will be a paid version. Do not promise "free forever".

## Brand Commitments

- Name: Rowlens. Logo: `docs/img/logo.svg`.
- The UI, README and landing page are in English. Some internal docs are in Vietnamese.
- Error messages say in plain language what failed and what to do next.

## Evidence on Hand

- App screenshots: `docs/img/`, including `docs/img/rowlens-app.png`.
- The grid demo on the landing page uses sample data generated in the browser, and says so.
- Source, releases and changelog are public: https://github.com/tyha2404/rowlens
- Absent, and not to be invented: testimonials, user counts, customer logos, press, and measured benchmarks. State a
  speed or memory number only with its measurement method.

## Product Principles

1. **Native first.** Lead with what native and open source give the user, not with the length of the feature list.
2. **Careful with data.** Show what a write will do before it happens, and make production hard to damage by accident.
3. **Claim only what ships.** Name limits openly; every public statement must be true of the current release.
4. **Respect daily work.** Serve the developer who is in the app for hours: keyboard access, density and predictable
   behavior.
5. **Easy to move in.** Reuse what users already have, such as saved connections and familiar shortcuts.

## Accessibility & Inclusion

No standard has been set yet. Light and dark themes are included in the app.
