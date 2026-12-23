# Importing connections

**File ▸ Import Connections…** (or **Import…** in the Connections dialog) searches this computer for connections other tools saved. Pick a kind of database, tick the connections you want, and they are added at the top of the Explorer. Nothing is sent anywhere, and the other tool's files are not changed.

## What it finds

- DataGrip and other JetBrains IDEs, including projects anywhere under your home folder
- DBeaver, pgAdmin, TablePlus, Valentina Studio, Beekeeper Studio, DbGate, MySQL Workbench, Azure Data Studio, Sequel Ace / Sequel Pro
- VS Code with the SQL Server or SQLTools extension
- MongoDB Compass, Robo 3T, RedisInsight, RESP.app
- `~/.pgpass` and `~/.pg_service.conf`

You can also drop a file onto the dialog or paste into it: a Navicat export (`.ncx`), a HeidiSQL `portable_settings.txt`, or a list of `postgres://…` / `jdbc:…` URLs.

## Passwords

| Passwords come across | Enter them the first time you connect |
| --- | --- |
| DBeaver, Valentina Studio, Beekeeper Studio, DbGate, Navicat exports, HeidiSQL, Robo 3T, RESP.app, `~/.pgpass` | DataGrip, TablePlus, MySQL Workbench, Sequel Ace, MongoDB Compass (kept in your keychain), pgAdmin (encrypted) |

## Good to know

- The same connection saved in several apps is one row, tagged with each app.
- Connections you already have are unticked.
- CockroachDB, YugabyteDB, TimescaleDB, Supabase, Neon, TiDB and PlanetScale are recognised from the other tool's driver name or the host.
- A connection with `prod` or `production` as a word in its name is marked Production, so Rowlens asks before it writes.
