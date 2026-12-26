---

description: "Test-driven task list for a Rowlens feature"
---

# Tasks: [FEATURE NAME]

**Input**: Design documents from `/specs/[###-feature-name]/`

**Prerequisites**: plan.md with its Test Strategy, spec.md

**Tests**: Required, at three levels: unit, integration and e2e. Each story starts with its e2e test, which stays red
while pairs of a smaller test and its code build the story, and turns green at the end.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies)
- **[Story]**: User story of the task (US1, US2, …)
- **Test (unit):**, **Test (integration):** or **Test (e2e):** starts the description of a test task. `scripts/tdd.sh check`
  looks for these words. The task names the behavior (`US1/AC1`), the test function and its file.
- **Characterize:** starts a task that pins down behavior that exists already, before changing the code around it.
  Its test passes from the start, so it has no red run.

<!--
  The tasks below are samples. /speckit-tasks replaces them with real ones,
  from the Test Strategy of plan.md, and keeps the shape: e2e test, pairs, view.
-->

## Phase 1: Setup

- [ ] T001 [Only what the feature needs: a dependency, a module, a test helper]

---

## Phase 2: Foundational (blocks every story)

- [ ] T002 Test (unit): [shared type or trait behavior], `fn_name` in crates/rowlens-core/src/[file].rs
- [ ] T003 Implement [shared type or trait method] in crates/rowlens-core/src/[file].rs (makes T002 pass)

---

## Phase 3: User Story 1 - [Title] (Priority: P1) 🎯 MVP

**Goal**: [What this story delivers]

**Independent Test**: [How to verify it on its own]

- [ ] T004 [US1] Test (e2e): US1 [main path, as the user does it], `fn_name` in crates/rowlens-app/src/[area]_ui_tests.rs (stays red until T009)
- [ ] T005 [US1] Test (unit): US1/AC1 [rule], `fn_name` in crates/[crate]/src/[file].rs
- [ ] T006 [US1] Implement [logic] in crates/[crate]/src/[file].rs (makes T005 pass)
- [ ] T007 [US1] Test (integration): US1/AC2 [behavior on PostgreSQL and MySQL], `fn_name` in crates/[crate]/tests/[file].rs
- [ ] T008 [US1] Implement [SQL or driver part] in crates/[crate]/src/[file].rs (makes T007 pass)
- [ ] T009 [US1] Implement the view in crates/rowlens-app/src/[file].rs (makes T004 pass)

**Checkpoint**: The e2e test of User Story 1 is green, and so are all its other tests.

---

[One phase per further user story, in priority order, with the same shape]

---

## Phase N: Finish

- [ ] TXXX Update SPEC.md, README.md and CHANGELOG.md
- [ ] TXXX Check in the running app: [the "manual" rows of the Test Strategy]
- [ ] TXXX Run `scripts/tdd.sh gate` and fix what it reports

---

## Dependencies & Execution Order

- Setup, then Foundational, then the stories in priority order, then Finish.
- Within a story: the e2e test, then one pair at a time, then the view. Pairs marked [P] touch different files.
