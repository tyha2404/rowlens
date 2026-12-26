---
description: "Carry out tasks.md test-first: red, green, refactor for every behavior"
---

## Rowlens: red, green, refactor

These rules go before the general ones below. For each test task and the task that makes it pass:

1. **Red.** Write the one test. Add missing functions with `todo!()` bodies so that it compiles. Then run
   `scripts/tdd.sh red <task id> <cargo test arguments>`, such as
   `scripts/tdd.sh red T004 -p rowlens-sql split::tests::keeps_dollar_quotes`. Read the failure: it must be about the
   missing behavior, not a typo in the test. Mark the test task `[X]`.
2. **Green.** Write the least code that passes, then run `scripts/tdd.sh green` with the same id and arguments. Mark the
   implementation task `[X]`.
3. **Refactor.** Clean up names, duplication and placement with the tests of the crate passing. Add no behavior here.

- The levels nest. Record red for the e2e test of a story first and leave it red. Go through the unit and integration
  pairs of the story one at a time. Then build the view and record green for the e2e test. Until then it is the only test
  that may fail.
- An e2e test drives a real view in a GPUI test window with clicks and keys, on a real connection, and checks the screen
  and the database. Calling the view's methods instead is not e2e. Follow `crates/rowlens-app/src/console_ui_tests.rs`.
- Write no production code for a behavior before its red run is recorded.
- Never weaken, ignore or delete a test to get to green. If the test is wrong, correct it and record red again. If the
  spec is wrong, stop and ask the user.
- Never edit `tdd.md` by hand.
- If the red run passes at once, the behavior exists or the test proves nothing. Find out which before going on.
- Database tests need their server: `eval "$(scripts/test-db.sh up)"`, or `compat`, `mssql`, `nosql`.
- Do not commit unless the user asks.

The feature is complete only when `scripts/tdd.sh gate` passes. In the completion report, say what was checked in the
running app and what was not.

{CORE_TEMPLATE}
