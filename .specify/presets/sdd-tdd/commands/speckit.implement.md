---
description: "Carry out tasks.md test-first: red, green, refactor for every behavior"
---

## Red, green, refactor

These rules go before the general ones below. `scripts/tdd suites` lists the test suites of this project. For each test
task and the task that makes it pass:

1. **Red.** Write the one test. Add missing functions with bodies that only fail ("not implemented"), so that the test
   compiles or loads. Then run `scripts/tdd red <task id> [@suite] <test arguments>`. The arguments are those of the
   test framework and select only this test, such as:
   - Vitest or Jest: `scripts/tdd red T004 @unit src/cart.test.ts -t "adds an item"`
   - Playwright: `scripts/tdd red T004 @e2e tests/cart.spec.ts -g "adds an item"`
   - Go: `scripts/tdd red T004 ./internal/cart -run 'TestAddItem$'`
   - pytest: `scripts/tdd red T004 tests/test_cart.py::test_adds_item`
   - cargo: `scripts/tdd red T004 -p cart adds_item`. If the test is in several test files, add `--no-fail-fast`: cargo
     stops after the first file that fails otherwise, and the others are never seen red.

   Read the failure: it must be about the missing behavior, not a typo in the test. Mark the test task `[X]`.
2. **Green.** Write the least code that passes, then run `scripts/tdd green` with the same id and arguments. Mark the
   implementation task `[X]`.
3. **Refactor.** Clean up names, duplication and placement with the related tests passing. Add no behavior here.

- The levels nest. Record red for the e2e test of a story first and leave it red. Go through the unit and integration
  pairs of the story one at a time. Then connect the story and record green for the e2e test. Until then it is the only
  test that may fail.
- An e2e test goes through the product's real entrance, as its user does: clicks and keys in a UI, HTTP requests to a
  running API, the command line of a CLI, the public API of a library. It checks what the user sees and what was stored.
- A case that spec.md does not list, found while coding, in a review or by hand in the running product: propose it to the
  user as a new edge case with the next free id (`EC7`). Then add its test task and code task, and go through red and green.
- Write no production code for a behavior before its red run is recorded.
- Never weaken, skip or delete a test to get to green. If the test is wrong, correct it and record red again. If the spec
  is wrong, stop and ask the user.
- Never edit `tdd.md` by hand, and never change `.specify/tdd.json` to get past a refusal.
- If the red run passes at once, the behavior exists or the test proves nothing. Find out which before going on.
- Do not commit unless the user asks.

The feature is complete only when `scripts/tdd gate` passes. In the completion report, say what was checked by hand in
the running product and what was not.

### Rowlens

- `scripts/tdd` takes the arguments of `cargo test`, such as
  `scripts/tdd red T004 -p rowlens-sql split::tests::keeps_dollar_quotes`. Stubs have `todo!()` bodies.
- Database tests need their server: `eval "$(scripts/test-db.sh up)"`, or `compat`, `mssql`, `nosql`. `scripts/tdd` refuses a test
  that skipped itself because its server is not running. `scripts/tdd gate` starts all of them; stop them with
  `scripts/test-db.sh down`.
- A test with the same name in several files of `crates/rowlens-drivers/tests/` needs `--no-fail-fast`.
- An e2e test drives a real view in a GPUI test window with clicks and keys, on a real connection, and checks the screen and the
  database. Calling the view's methods instead is not e2e. Follow `crates/rowlens-app/src/console_ui_tests.rs`.

{CORE_TEMPLATE}
