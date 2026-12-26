## Rowlens Layout

<!--
  Use this instead of Options 1-3 above, and delete them. Name the real files.
  Logic goes in a library crate; crates/rowlens-app only holds UI and wiring.
-->

```text
crates/<crate>/src/<file>.rs                # logic, with its unit tests
crates/<crate>/tests/<file>.rs              # integration tests on real databases
crates/rowlens-app/src/<file>.rs            # UI and wiring
crates/rowlens-app/src/<area>_ui_tests.rs   # e2e tests
```

## Test Strategy *(mandatory)*

<!--
  At least one row per acceptance scenario and edge case of spec.md. A scenario
  can need several levels: the rule in a unit test, its SQL in an integration
  test, the way to it in an e2e test.

  - unit: one piece of logic, no database, window or network.
  - integration: crates working together on a real database, on every database
    the behavior is for: drivers, introspection, transfer, generated SQL.
  - e2e: the user's path. A real view in a GPUI test window, driven by clicks
    and keys, on a real connection; it checks what is on screen and what is in
    the database. Model: crates/rowlens-app/src/console_ui_tests.rs.
    Every user story has at least one.
  - manual: only what no test can show (looks, native menus and dialogs).

  To leave a level out, write a line of its own under the table; scripts/tdd.sh
  check reads it, and the reviewer of the plan decides whether it holds:
    No unit tests: [reason]
    No integration tests: [reason]
    No e2e tests: [reason]           (or for one story: No e2e tests (US2): [reason])
-->

| Behavior | Level | Test file | Databases |
|---|---|---|---|
| US1 main path | e2e | crates/rowlens-app/src/[area]_ui_tests.rs | SQLite |
| US1/AC1 | [unit / integration / e2e / manual] | [crates/…/file.rs] | [PG, MySQL, … or –] |
