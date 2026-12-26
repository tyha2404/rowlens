# Rowlens Constitution

These principles govern every feature. CLAUDE.md describes the architecture and commands behind them.

## Core Principles

### I. Spec First

- A feature MUST have a reviewed `spec.md` before its plan, and a reviewed `plan.md` before its code.
- The spec says what the user gets and why. Every acceptance scenario MUST be something a test or a named manual check
  can prove.
- When the code has to differ from the spec, the spec is changed first, with the user's agreement.
- `SPEC.md` describes what the app does now. A feature MUST update it when it is finished.

### II. Test First (NON-NEGOTIABLE)

- No production code is written before a test that needs it has been seen to fail. `scripts/tdd.sh` records the red and
  the green run of every test task.
- A feature is tested at three levels: unit tests for its logic, integration tests on real databases, and at least one
  e2e test per user story that drives the real view and checks the result in the database. Leaving a level out needs a
  reason in `plan.md` that the user has reviewed.
- The cycle is red, green, refactor: one behavior at a time, the least code that passes, then a cleanup with the tests
  passing.
- A bug fix MUST start with a test that reproduces the bug.
- A test MUST NOT be weakened, ignored or deleted to make it pass.
- A test that skipped itself because its database is not running proves nothing.
- Spikes, documentation, packaging and pure styling need no test. Spike code is thrown away, not kept.

### III. Data Safety

- Every write the app performs MUST produce SQL the user can preview, run in a transaction or savepoint where the
  database allows it, respect read-only connections, and ask for confirmation on Production connections.
- Each of these four is a behavior with its own test.
- Passwords, SSH passphrases and API keys MUST NOT reach plain-text files or logs.

### IV. Logic in Libraries

- New logic MUST go in a library crate with tests. `rowlens-app` only holds UI and wiring.
- A server-side capability is a method of the `Connection` trait, implemented for every driver it applies to and
  forwarded in `ssh::Tunneled`.
- UI code MUST NOT block: I/O goes through `runtime::run` or `runtime::blocking`, heavy CPU work through
  `cx.background_spawn`.

### V. Real Databases

- Generated SQL, drivers, introspection and transfer MUST be tested on each real database they claim to support, not on
  mocks.
- A database that cannot support a feature MUST say so in the UI, not fail.

### VI. Complete UI States

- Every view handles loading, empty, error and the smallest window. Actions that change data are locked while they run.
- Error messages say what the user can do next. Raw errors go to the log.

## Quality Gate

`scripts/tdd.sh gate` MUST pass before a feature is called finished: red and green runs for every test task, formatting,
license list, clippy without warnings, and all tests with every test database running. README.md, SPEC.md and
CHANGELOG.md are updated. The final report says what was and was not checked in the running app.

## Governance

This constitution goes before other working habits. A plan that breaks a principle MUST justify it under Complexity
Tracking, and the user decides. Changes to this file raise its version: major for a removed or redefined principle,
minor for a new one, patch for wording.

**Version**: 1.1.0 | **Ratified**: 2026-12-26 | **Last Amended**: 2026-12-26
