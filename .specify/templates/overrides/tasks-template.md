---

description: "Test-driven task list for a feature"
---

# Tasks: [FEATURE NAME]

**Input**: Design documents from `/specs/[###-feature-name]/`

**Prerequisites**: plan.md with its Test Strategy, spec.md

**Tests**: Required, at three levels: unit, integration and e2e. Each story starts with its e2e test, which stays red
while pairs of a smaller test and its code build the story, and turns green at the end.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies)
- **[Story]**: User story of the task (US1, US2, …)
- **Test (unit):**, **Test (integration):** or **Test (e2e):** starts the description of a test task. `scripts/tdd check`
  looks for these words. The task names the behavior by its id in spec.md (`US1/AC1`, `EC1`), the test and its file.
- **Characterize:** starts a task that pins down behavior that exists already, before changing the code around it.
  Its test passes from the start, so it has no red run.

<!--
  The tasks below are samples. The tasks step replaces them with real ones,
  from the Test Strategy of plan.md, and keeps the shape: e2e test, pairs,
  connection.
-->

## Phase 1: Setup

- [ ] T001 [Only what the feature needs: a dependency, a module, a test helper, a missing test suite]

---

## Phase 2: Foundational (blocks every story)

- [ ] T002 Test (unit): [shared behavior], `test name` in [test file]
- [ ] T003 Implement [shared behavior] in [file] (makes T002 pass)

---

## Phase 3: User Story 1 - [Title] (Priority: P1) 🎯 MVP

**Goal**: [What this story delivers]

**Independent Test**: [How to verify it on its own]

- [ ] T004 [US1] Test (e2e): US1 [main path, as the user does it], `test name` in [test file] (stays red until T011)
- [ ] T005 [US1] Test (unit): US1/AC1 [rule], `test name` in [test file]
- [ ] T006 [US1] Implement [logic] in [file] (makes T005 pass)
- [ ] T007 [US1] Test (integration): US1/AC2 [behavior with the real service], `test name` in [test file]
- [ ] T008 [US1] Implement [query, client or handler] in [file] (makes T007 pass)
- [ ] T009 [US1] Test (unit): EC1 [edge case], `test name` in [test file]
- [ ] T010 [US1] Handle [edge case] in [file] (makes T009 pass)
- [ ] T011 [US1] Connect the story in [screen, route or command file] (makes T004 pass)

**Checkpoint**: The e2e test of User Story 1 is green, and so are all its other tests.

---

[One phase per further user story, in priority order, with the same shape]

---

## Phase N: Finish

- [ ] TXXX Update the documents the feature changes (README, changelog, API docs)
- [ ] TXXX Check in the running product: [the "manual" rows of the Test Strategy]
- [ ] TXXX Run `scripts/tdd gate` and fix what it reports

---

## Dependencies & Execution Order

- Setup, then Foundational, then the stories in priority order, then Finish.
- Within a story: the e2e test, then one pair at a time, then the connection. Pairs marked [P] touch different files.
