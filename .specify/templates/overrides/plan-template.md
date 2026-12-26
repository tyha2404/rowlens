# Implementation Plan: [FEATURE]

**Branch**: `[###-feature-name]` | **Date**: [DATE] | **Spec**: [spec.md](./spec.md)

**Note**: This template is filled in by the `/speckit-plan` command; its definition describes the execution workflow.

## Summary

[Extract from feature spec: primary requirement + technical approach from research]

## Technical Context

<!--
  ACTION REQUIRED: Replace the content in this section with the technical details
  for the project. The structure here is presented in advisory capacity to guide
  the iteration process.
-->

**Language/Version**: [e.g., Python 3.11, Swift 5.9, Rust 1.75 or NEEDS CLARIFICATION]

**Primary Dependencies**: [e.g., FastAPI, UIKit, LLVM or NEEDS CLARIFICATION]

**Storage**: [if applicable, e.g., PostgreSQL, CoreData, files or N/A]

**Testing**: [e.g., pytest, XCTest, cargo test or NEEDS CLARIFICATION]

**Target Platform**: [e.g., Linux server, iOS 15+, WASM or NEEDS CLARIFICATION]

**Project Type**: [e.g., library/cli/web-service/mobile-app/compiler/desktop-app or NEEDS CLARIFICATION]

**Performance Goals**: [domain-specific, e.g., 1000 req/s, 10k lines/sec, 60 fps or NEEDS CLARIFICATION]

**Constraints**: [domain-specific, e.g., <200ms p95, <100MB memory, offline-capable or NEEDS CLARIFICATION]

**Scale/Scope**: [domain-specific, e.g., 10k users, 1M LOC, 50 screens or NEEDS CLARIFICATION]

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

[Gates determined based on constitution file]

## Project Structure

### Documentation (this feature)

```text
specs/[###-feature]/
├── plan.md              # This file (/speckit-plan command output)
├── research.md          # Phase 0 output (/speckit-plan command)
├── data-model.md        # Phase 1 output (/speckit-plan command)
├── quickstart.md        # Phase 1 output (/speckit-plan command)
├── contracts/           # Phase 1 output (/speckit-plan command)
└── tasks.md             # Phase 2 output (/speckit-tasks command - NOT created by /speckit-plan)
```

### Source Code (repository root)
<!--
  ACTION REQUIRED: Replace the placeholder tree below with the concrete layout
  for this feature. Delete unused options and expand the chosen structure with
  real paths (e.g., apps/admin, packages/something). The delivered plan must
  not include Option labels.
-->

```text
# [REMOVE IF UNUSED] Option 1: Single project (DEFAULT)
src/
├── models/
├── services/
├── cli/
└── lib/

tests/
├── contract/
├── integration/
└── unit/

# [REMOVE IF UNUSED] Option 2: Web application (when "frontend" + "backend" detected)
backend/
├── src/
│   ├── models/
│   ├── services/
│   └── api/
└── tests/

frontend/
├── src/
│   ├── components/
│   ├── pages/
│   └── services/
└── tests/

# [REMOVE IF UNUSED] Option 3: Mobile + API (when "iOS/Android" detected)
api/
└── [same as backend above]

ios/ or android/
└── [platform-specific structure: feature modules, UI flows, platform tests]
```

**Structure Decision**: [Document the selected structure and reference the real
directories captured above]

## Complexity Tracking

> **Fill ONLY if Constitution Check has violations that must be justified**

| Violation | Why Needed | Simpler Alternative Rejected Because |
|-----------|------------|-------------------------------------|
| [e.g., 4th project] | [current need] | [why 3 projects insufficient] |
| [e.g., Repository pattern] | [specific problem] | [why direct DB access insufficient] |

## Test Strategy *(mandatory)*

<!--
  At least one row per acceptance scenario and edge case of spec.md. A scenario
  can need several levels: the rule in a unit test, its query in an integration
  test, the way to it in an e2e test.

  - unit: one piece of logic, no database, network or browser.
  - integration: parts working together with the real service they need
    (database, queue, file system), not a mock of it.
  - e2e: the user's path through the product's real entrance: a browser or app
    window, HTTP requests to a running API, a command line, a library's public
    API. It checks what the user sees and what was stored.
    Every user story has at least one.
  - manual: only what no test can show (looks, native dialogs, other companies'
    services).

  "Suite" is a name listed by `scripts/tdd suites`. If a level has no suite yet,
  name the framework to add.

  To leave a level out, write a line of its own under the table; scripts/tdd
  check reads it, and the reviewer of the plan decides whether it holds:
    No unit tests: [reason]
    No integration tests: [reason]
    No e2e tests: [reason]           (or for one story: No e2e tests (US2): [reason])
  The same for a scenario or edge case that gets no test and no manual check:
    No test (EC1): [reason]
-->

| Behavior | Level | Suite | Test file | Needs |
|---|---|---|---|---|
| US1 main path | e2e | [@suite] | [path] | [running server, database, … or –] |
| US1/AC1 | [unit / integration / e2e / manual] | [@suite] | [path] | [… or –] |
| EC1 [edge case] | [unit / integration / e2e / manual] | [@suite] | [path] | [… or –] |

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
