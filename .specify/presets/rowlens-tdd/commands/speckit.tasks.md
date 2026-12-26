---
description: "Generate a test-driven, dependency-ordered tasks.md for the feature from its design documents."
---

## Rowlens: tests are required

This project works test-first. Treat that as an explicit request for TDD in every feature: wherever the instructions
below call tests optional or say "if requested", tests are requested.

- Take the behaviors from the **Test Strategy** of plan.md. If plan.md has none, stop and ask for `/speckit-plan`.
- A test task starts with its level: `Test (unit):`, `Test (integration):` or `Test (e2e):`. It covers one behavior, and
  names it (`US1/AC2`), the test function and the file.
- Start each story with its e2e test for the main path. Then write each smaller behavior as a pair: its unit or
  integration test, then the task that makes it pass. End with the view that turns the e2e test green. This replaces the
  order "all tests, then models, then services" below.
- An integration test names the databases it runs on. A confirmation, a read-only refusal or a disabled button is a
  behavior of its own, with an e2e test.
- Every row of the Test Strategy has a test task, or a manual check in the last phase if it is marked "manual". Leave a
  level out only where plan.md has a `No … tests: <reason>` line for it.
- Keep the last phase of the template, with `scripts/tdd.sh gate` as the final task.

{CORE_TEMPLATE}
