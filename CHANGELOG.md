# Changelog

Packages for every version are on the
[Releases](https://github.com/tyha2404/rowlens/releases) page.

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
