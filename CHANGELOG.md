# Changelog

Packages for every version are on the
[Releases](https://github.com/tyha2404/rowlens/releases) page.

## 1.8.1 - 2026-12-31

- No more stray outlines: a check box shows keyboard focus on the box itself
  instead of around its label, a click leaves no focus line, and the results
  grid is not framed while you move in it with the keys.

## 1.8.0 - 2026-12-30

- The buttons on a hovered Explorer row no longer cover what follows the name:
  the number of databases or tables, the failed connection icon and the
  read-only and environment badges. The failed icon shows the error on hover.
- A new console or table always opens as the last tab on the right, after tool
  tabs too. Any tab can be dragged anywhere in the strip, which scrolls while
  the tab is held near one of its ends.
- Tool tabs (dashboard, diagrams, DDL, compare, import…) come back after a
  restart, in their place. Each one opens once its connection does; what was
  typed in it is not kept.
- Closing a console in the background no longer switches away from the tool on
  screen. Closing the shown tab shows the one on its left, and shortcuts keep working after it.

## 1.7.1 - 2026-12-29

- Synced `den-vang` Black & Gold design system standard and aligned dark theme tokens (`line`, `quiet`, `alarm`, `ok`, `on-wax`, `overlay`).

## 1.7.0 - 2026-12-28

- **New black and gold look**, in both the light and the dark theme. Warnings and
  Staging are orange, so they are not mistaken for a selection. New installs
  start with the dark theme; a saved theme choice is kept.
- **A connection file that cannot be read is no longer shown as an empty list.**
  The Explorer says so and offers Retry and Show file. Saving a connection
  meanwhile reports an error; before, it looked saved and was lost.
- The toolbar of a table stays on one row at the default window size: SQL and
  To console moved into the "…" menu. Cancel, Commit and Rollback show only
  when they can be used.
- Consoles and tables on Production have a red toolbar.
- The question before a write leads with the number of rows and shows the
  statement once. The box for the connection's name starts out blank.
- Saving grid edits on Production shows each statement in full, with its `WHERE`;
  before, it was cut after 90 characters.
- Environment badges are larger, and status colors are readable as text in the
  light theme.
- Icon buttons have a name for screen readers.
- A table that waits for its connection says so instead of showing editor
  hints. Row counts are grouped (20,000) and no longer repeated.
- SQLite connections have a Browse… button to pick the database file, and a path
  may start with `~/`. The URL box shows an example for the chosen type.
- Settings: **Grid density** (Compact shows a third more rows) and **UI font**
  (the system's, or any installed font). SQL and data keep the editor font.
- Settings that cannot be written to disk are reported instead of shown as saved.

## 1.6.0 - 2026-12-27

- Joins are suggested from foreign keys. After `JOIN`, related tables come first
  and bring their alias and `ON` condition; after `ON`, the whole condition is
  offered. Works on every SQL database that declares foreign keys.
- The suggestion list moves left near the right edge of the window instead of
  being cut off.

## 1.5.0 - 2026-12-26

- **Read-only connections to SQL Server now refuse writes.** Before, only the
  grid was locked and the console could still change data.
- Marking an open connection read-only, or changing its environment, no longer
  looks applied before you reconnect: the form tells you to press
  Save & Connect.
- Table designer: renaming a column keeps its data (it was dropped and added
  again), and Apply asks before it deletes data or changes a Production
  database. Foreign key actions are kept, and rebuilding a SQLite table keeps
  partial indexes and generated columns.
- "Insert & Run" in the query history asks the same questions as the editor.
- "Export all rows" runs a single read-only statement only.
- SQL Server: import, transfer, dump, restore, grid saves, the query builder and
  the dashboard speak T-SQL. Import can update existing rows (upsert), and the
  table designer lists the types SQL Server has.
- Restore reads `pg_dump` and `mysqldump` files (`COPY` data, `DELIMITER`, binary
  values) and T-SQL scripts with `GO`.
- Restoring into a Production SQLite database asks for the file name, not the
  whole path, and the table designer says "Applied." after it saves.
- Data grid: "Count all rows" works, and a Count rows button counts on demand.
- Lost MySQL and SQL Server connections are noticed and reopened.
- Refreshing a database in the Explorer reloads it, "Dump Table…" opens the
  table's own schema, a duplicated connection keeps its password, and the
  connection form shows only the timeouts the server supports.

## 1.4.0 - 2026-12-24

- Drag console, data and tool tabs to reorder them, or use
  `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown`. The order of console and data
  tabs is kept after a restart.
- Simpler Data Transfer: source and target side by side, tables listed right
  away with search, progress per table, and a clear reason when the copy cannot
  start. The SQL preview opens only when asked for and includes the `DELETE`s.
- Data Transfer always asks before it deletes existing rows, not only on
  Production connections.
- "Run preset" is gone: load a preset from the Presets menu, then copy.
- The data tools no longer offer MongoDB and Redis connections as a target.
- Import, Export, Schema Compare, Data Compare, Dump and Restore now share the
  layout of Data Transfer: source and target side by side, options below, and
  the status with the main button at the bottom.
- Import has the same Presets menu as Data Transfer; its "Run preset" is gone
  too. The table list of Dump can be searched.
- New shortcuts: `Ctrl+K` jumps to the Explorer search, `Ctrl+Alt+Enter`
  commits and `Ctrl+Alt+Backspace` rolls back the open transaction, and
  `Ctrl+Shift+Z` redoes. Undo, Redo, Commit and Rollback are in the menus too.
- Text in the Output log, error messages included, can be selected and copied.
- The buttons on a hovered connection in the Explorer no longer cover its
  environment badge.
- Releases build both macOS architectures in one job again, and run again by
  themselves when GitHub had no macOS runner free.

## 1.3.1 - 2026-12-23

- Packages include the license and the licenses of third-party software.
- The install script checks the download against `SHA256SUMS`, and says so when
  there is no prebuilt package for your Linux architecture.

## 1.3.0 - 2026-12-21

- Redesigned Explorer: arrows and indent guides, quick actions on hover,
  highlighted search matches, and New connection and Locate buttons.
- Import connections from 13 more tools, plus Navicat exports and HeidiSQL
  portable settings. Imported connections are added at the top of the Explorer.
- The AI assistant's answers can be selected as text.

## 1.2.0 - 2026-12-21

- Import connections from other database tools.
- SSH jump hosts (`ProxyJump`).
- Menu bar, command palette and Quick Open.

## 1.1.5 - 2026-12-14

- Grid actions work on every selected row.
- Foreign key errors name the constraint and the tables involved.
- AI assistant: saved chats, better schema context, and warnings for tables and
  columns that do not exist.

## 1.1.4 - 2026-12-13

- Every connection is a root of one Explorer tree, with an always-visible search
  that also finds hidden databases.
- Long names are shortened, with the full text on hover.

## 1.1.1 to 1.1.3 - 2026-12-12

- SQL Server, Azure SQL, MongoDB and Redis.
- Presets for CockroachDB, YugabyteDB, TimescaleDB, Supabase, Neon, TiDB and
  PlanetScale.

## 1.0.0 - 2026-12-10

- Nested partitions in the Explorer and in generated DDL.
- Better SQL highlighting, and new Copy and Export menus in the results grid.
