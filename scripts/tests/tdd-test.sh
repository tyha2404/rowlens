#!/usr/bin/env bash
# Tests for scripts/tdd.sh, with a fake cargo: scripts/tests/tdd-test.sh
set -uo pipefail
cd "$(dirname "$0")/../.."
TDD="$PWD/scripts/tdd.sh"
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
FAILS=0

# A fresh project with one feature; the fake cargo prints $OUT and exits $CODE.
setup() {
  rm -rf "$WORK/p"
  mkdir -p "$WORK/p/.specify" "$WORK/p/specs/001-x"
  echo '{"feature_directory":"specs/001-x"}' > "$WORK/p/.specify/feature.json"
  LOG="$WORK/p/specs/001-x/tdd.md"
  cat > "$WORK/cargo" <<'CARGO'
#!/usr/bin/env bash
echo "$*" >> "$ARGS_LOG"
cat "$OUT"
exit "$CODE"
CARGO
  chmod +x "$WORK/cargo"
  : > "$WORK/args"
}
cargo_says() { CODE=$1; printf '%b' "$2" > "$WORK/out"; }
tdd() {
  (cd "$WORK/p" && ROWLENS_TDD_ROOT="$WORK/p" CARGO="$WORK/cargo" OUT="$WORK/out" CODE="$CODE" \
    ARGS_LOG="$WORK/args" "$TDD" "$@") > "$WORK/log" 2>&1
}
ok() { if "${@:2}"; then echo "ok   $1"; else echo "FAIL $1"; sed 's/^/     /' "$WORK/log"; FAILS=$((FAILS + 1)); fi; }
no() { ! "$@"; }
says() { grep -q -- "$1" "$WORK/log"; }

FAILED='test a ... FAILED\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 9 filtered out\n'
PASSED='test a ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out\n'
NONE='test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out\n'

setup; cargo_says 101 "$FAILED"
ok "red accepts a failing test" tdd red T010 -p rowlens-sql a
ok "red is recorded with its command" grep -q '| T010 | RED | .*cargo test -p rowlens-sql a' "$LOG"
ok "output of passing tests is asked for" grep -qx 'test -p rowlens-sql a -- --show-output' "$WORK/args"

setup; cargo_says 0 "$PASSED"
ok "red refuses a test that already passes" no tdd red T010 a
ok "nothing is recorded then" no test -e "$LOG"

setup; cargo_says 101 'error[E0425]: cannot find function\nerror: could not compile `x`\n'
ok "red refuses code that does not compile" no tdd red T010 a
ok "and says how to go on" says 'todo!()'

setup; cargo_says 0 "$NONE"
ok "red refuses a filter that matches nothing" no tdd red T010 typo

setup; cargo_says 0 "$PASSED"
ok "green needs a red first" no tdd green T010 a

setup; cargo_says 101 "$FAILED"; tdd red T010 a; cargo_says 0 "$PASSED"
ok "green accepts the same test passing" tdd green T010 a
ok "green is recorded" grep -q '| T010 | GREEN |' "$LOG"

setup; cargo_says 101 "$FAILED"; tdd red T010 a; cargo_says 0 "$PASSED"
ok "green refuses another test than the red one" no tdd green T010 b

setup; cargo_says 101 "$FAILED"; tdd red T010 a; cargo_says 0 "---- a stdout ----\nskipping: ROWLENS_TEST_PG_URL is not set\n$PASSED"
ok "green refuses a test that skipped itself" no tdd green T010 a
ok "and names the database script" says 'test-db.sh'

setup; cargo_says 101 "$FAILED"; tdd red T010 a; cargo_says 0 "---- a stdout ----\nROWLENS_TEST_MYSQL_URL not set; skipping integration test\n$PASSED"
ok "green knows both skip messages" no tdd green T010 a

setup; cargo_says 101 "$FAILED"
ok "arguments after -- are kept" tdd red T010 a -- --exact
ok "with one separator" grep -qx 'test a -- --exact --show-output' "$WORK/args"
ok "a task id is required" no tdd red a

tasks() { printf '%b' "$1" > "$WORK/p/specs/001-x/tasks.md"; }
plan() { printf '%b' "$1" > "$WORK/p/specs/001-x/plan.md"; }
cycle() { cargo_says 101 "$FAILED"; tdd red "$1" a; cargo_says 0 "$PASSED"; tdd green "$1" a; }
UNIT='- [X] T010 [US1] Test (unit): a in x.rs\n'
INTEGRATION='- [X] T012 [US1] Test (integration): b in y.rs\n'
E2E='- [X] T014 [US1] Test (e2e): c in z.rs\n'
ALL="$UNIT$INTEGRATION$E2E"

setup; cycle T012; cycle T014; cargo_says 101 "$FAILED"; tdd red T010 a; tasks "$ALL"
ok "check fails without a green" no tdd check
ok "check names the task" says 'T010 has no GREEN'
cargo_says 0 "$PASSED"; tdd green T010 a
ok "check passes with red and green at all three levels" tdd check
tasks "$ALL- [ ] T010 [US1] Test (unit): a in x.rs\n"
ok "check fails while a test task is open" no tdd check
tasks "$ALL- [X] T016 [P] [US1] Test (unit): d in x.rs\n"
ok "check covers tasks marked parallel" no tdd check
tasks "$ALL- [X] T010 [US1] Test: a in x.rs\n"
ok "check fails when a test has no level" no tdd check
ok "and lists the levels" says 'unit, integration or e2e'
tasks '- [X] T011 Implement a in x.rs\n'
ok "check fails when a feature has no test task" no tdd check

tasks "$UNIT$E2E"
ok "check fails when a level is missing" no tdd check
ok "and names the level" says 'no integration test'
plan 'No integration tests: [reason]\n'
ok "an unfilled reason does not excuse it" no tdd check
plan 'No integration tests: it never reaches a database\n'
ok "a reason in plan.md does" tdd check

tasks "$ALL- [X] T020 [US2] Implement e in x.rs\n"; plan ''
ok "check fails when a story has no e2e test" no tdd check
ok "and names the story" says 'US2 has no e2e test'
plan 'No e2e tests (US2): the OS file dialog cannot be driven\n'
ok "a reason for that story excuses it" tdd check
tasks "$UNIT$INTEGRATION"
ok "but not for another story" no tdd check
plan 'No e2e tests: nothing on screen changes\n'
ok "a reason for the feature covers every story" tdd check

setup; rm "$WORK/p/.specify/feature.json"; cargo_says 101 "$FAILED"
ok "no active feature is explained" no tdd red T010 a
ok "with the command to run" says 'speckit-specify'

[ "$FAILS" = 0 ] && echo "all passed" || { echo "$FAILS failed"; exit 1; }
