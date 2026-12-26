## Rowlens Layout

<!--
  Use this instead of Options 1-3 above, and delete them. Name the real files.
  Logic goes in a library crate; crates/rowlens-app only holds UI and wiring.

  In the Test Strategy, "Needs" names the databases: every one the behavior is
  for (PG, MySQL, SQL Server, SQLite, CockroachDB, TiDB, MongoDB, Redis).
  e2e means a real view in a GPUI test window, usually on SQLite. Manual is for
  looks, native menus and dialogs.
-->

```text
crates/<crate>/src/<file>.rs                # logic, with its unit tests
crates/<crate>/tests/<file>.rs              # integration tests on real databases
crates/rowlens-app/src/<file>.rs            # UI and wiring
crates/rowlens-app/src/<area>_ui_tests.rs   # e2e tests
```
