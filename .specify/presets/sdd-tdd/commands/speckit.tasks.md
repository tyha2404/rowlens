---
description: "Generate a test-driven, dependency-ordered tasks.md for the feature from its design documents."
---

## Tests are required

This project works test-first. Treat that as an explicit request for TDD in every feature: wherever the instructions
below call tests optional or say "if requested", tests are requested.

- Take the behaviors from the **Test Strategy** of plan.md. If plan.md has none, stop and ask for the plan step again.
- A test task starts with its level: `Test (unit):`, `Test (integration):` or `Test (e2e):`. It covers one behavior, and
  names it by its id in spec.md (`US1/AC2`, `EC1`), the test and its file. Every id of spec.md is in a test task, each written
  out in full, unless plan.md marks it "manual" or has a `No test (EC1): <reason>` line. `scripts/tdd check` looks for them.
- Start each story with its e2e test for the main path. Then write each smaller behavior as a pair: its unit or
  integration test, then the task that makes it pass. End with the task that connects the story and turns the e2e test
  green. This replaces the order "all tests, then models, then services" below.
- A refusal, a permission check, a confirmation or an error message is a behavior of its own, with its own test.
- Every row of the Test Strategy has a test task, or a manual check in the last phase if it is marked "manual". Leave a
  level out only where plan.md has a `No … tests: <reason>` line for it.
- Run `scripts/tdd suites`. If the project has no suite for a level the feature needs, the Setup phase starts with a task
  that installs the test framework and adds the suite to `.specify/tdd.json`.
- Keep the last phase of the template, with `scripts/tdd gate` as the final task.

### Rowlens

- An integration test names the databases it runs on. A confirmation, a read-only refusal or a disabled button is a behavior of
  its own, with an e2e test.
- The Setup phase starts the test databases the feature needs, and the Finish phase updates SPEC.md, README.md, CHANGELOG.md and
  the row in `docs/test-coverage.md`.

{CORE_TEMPLATE}
