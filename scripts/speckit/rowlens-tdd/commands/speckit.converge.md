---
description: "Compare the code and its tests with the spec, plan and tasks, and append what is left to tasks.md."
---

## Rowlens: untested behavior is unfinished

Apply these rules in the assessment below:

- An acceptance scenario or edge case that works but has no automated test is a `partial` finding, unless the Test
  Strategy of plan.md marks it "manual".
- Run `scripts/tdd.sh check`. Each task it names is a finding against the Test-First principle.
- A test at the wrong level is a `partial` finding: an e2e test that never clicks or types, or an integration test that
  misses a database named in the Test Strategy.
- Read the tests too: one that would still pass with the behavior removed is a `partial` finding.
- Write appended work as pairs, a `Test (unit):`, `Test (integration):` or `Test (e2e):` task followed by its
  implementation task. If only the test is missing and the
  code is right, append a `Characterize:` task.

{CORE_TEMPLATE}
