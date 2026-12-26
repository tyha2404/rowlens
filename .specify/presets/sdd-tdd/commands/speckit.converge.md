---
description: "Compare the code and its tests with the spec, plan and tasks, and append what is left to tasks.md."
---

## Untested behavior is unfinished

Apply these rules in the assessment below:

- An acceptance scenario or edge case that works but has no automated test is a `partial` finding, unless the Test
  Strategy of plan.md marks it "manual".
- Run `scripts/tdd check`. Each task it names is a finding against the test-first rule.
- An edge case that the code handles or meets but spec.md does not list is a finding too, also when it has a test already.
  Propose it to the user for the spec, with the next free id (`EC7`), and use that id in the task you append.
- A test at the wrong level is a `partial` finding: an e2e test that goes around the product's real entrance, or an
  integration test that replaces the service it is about with a mock.
- Read the tests too: one that would still pass with the behavior removed is a `partial` finding.
- Write appended work as pairs, a `Test (unit):`, `Test (integration):` or `Test (e2e):` task followed by its
  implementation task. If only the test is missing and the code is right, append a `Characterize:` task.

### Rowlens

- An e2e test that never clicks or types, or an integration test that misses a database named in the Test Strategy, is a
  `partial` finding.

{CORE_TEMPLATE}
