#!/usr/bin/env bash
# Test-driven steps for a feature built with Spec Kit (docs/sdd-tdd.md).
#
#   scripts/tdd.sh red   T010 -p rowlens-sql my_test   # the new test must fail
#   scripts/tdd.sh green T010 -p rowlens-sql my_test   # the same test must pass
#   scripts/tdd.sh check                               # all test tasks and levels are there
#   scripts/tdd.sh gate                                # check + everything CI runs
#
# red and green take the arguments of `cargo test`, run it, and note the result
# in specs/<feature>/tdd.md. T010 is the id of the test task in tasks.md.
set -euo pipefail

ROOT=${ROWLENS_TDD_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}
CARGO=${CARGO:-cargo}
cd "$ROOT"

die() { echo "tdd: $*" >&2; exit 1; }

feature_dir() {
  local dir=""
  [ -f .specify/feature.json ] &&
    dir=$(sed -n 's/.*"feature_directory"[^"]*"\([^"]*\)".*/\1/p' .specify/feature.json)
  if [ -z "$dir" ] || [ ! -d "$dir" ]; then
    die "no active feature: start one with /speckit-specify"
  fi
  echo "$dir"
}

# Run cargo test and set STATUS, PASSED and FAILED. Output of passing tests is
# shown because a test without its database says so there, and then passes.
run_tests() {
  local out sep="--" arg
  for arg in "$@"; do [ "$arg" = "--" ] && sep=""; done
  out=$(mktemp)
  STATUS=0
  "$CARGO" test "$@" ${sep:+"$sep"} --show-output 2>&1 | tee "$out" || STATUS=$?
  PASSED=$(awk '/^test result:/ {n += $4} END {print n + 0}' "$out")
  FAILED=$(awk '/^test result:/ {n += $6} END {print n + 0}' "$out")
  COMPILED=1; grep -q 'could not compile' "$out" && COMPILED=0
  SKIPPED=0; grep -qE 'skipping: ROWLENS_TEST_|ROWLENS_TEST_.*skipping' "$out" && SKIPPED=1
  rm -f "$out"
  [ "$COMPILED" = 1 ] ||
    die "the code does not compile. Add the missing items with todo!() bodies, so the test fails for its own reason."
  [ "$SKIPPED" = 0 ] ||
    die "a test skipped itself because its database is not running: eval \"\$(scripts/test-db.sh up)\" (or compat, mssql, nosql)"
}

record() { # step, task, command
  if [ ! -f "$LOG" ]; then
    printf '# TDD log\n\nWritten by `scripts/tdd.sh`; do not edit by hand.\n\n' > "$LOG"
    printf '| Task | Step | Time (UTC) | Command | Result |\n|---|---|---|---|---|\n' >> "$LOG"
  fi
  printf '| %s | %s | %s | `%s` | %s passed, %s failed |\n' \
    "$2" "$1" "$(date -u '+%Y-%m-%d %H:%M')" "$3" "$PASSED" "$FAILED" >> "$LOG"
}

step() { # red|green, task, cargo test arguments
  local step=$1 task=${2:-} command
  [[ "$task" =~ ^T[0-9]+$ ]] || die "usage: scripts/tdd.sh $step T010 <cargo test arguments>"
  shift 2
  [ $# -gt 0 ] || die "name the test to run, such as: -p rowlens-sql my_test"
  LOG="$(feature_dir)/tdd.md"
  command="cargo test $*"
  if [ "$step" = green ]; then
    { [ -f "$LOG" ] && grep -F "| $task | RED |" "$LOG" | grep -qF "\`$command\`"; } ||
      die "$task has no red run of \`$command\`: see the test fail first"
  fi
  run_tests "$@"
  [ $((PASSED + FAILED)) -gt 0 ] || die "no test matched: check the name"
  if [ "$step" = red ]; then
    [ "$FAILED" -gt 0 ] ||
      die "the test already passes, so it proves nothing new. Fix the test, or drop the task if the behavior exists."
    record RED "$task" "$command"
    echo "tdd: $task is red. Check that it fails for the expected reason, then write the least code that passes."
  else
    [ "$STATUS" = 0 ] || die "$task is still red"
    record GREEN "$task" "$command"
    echo "tdd: $task is green. Refactor now, with the tests passing."
  fi
}

check() {
  local dir log tasks plan bad=0 found="" line task step level story
  dir=$(feature_dir); log="$dir/tdd.md"; tasks="$dir/tasks.md"; plan="$dir/plan.md"
  [ -f "$tasks" ] || die "$tasks is missing: run /speckit-tasks"
  complain() { echo "tdd: $*" >&2; bad=1; }
  # plan.md may say why a level is left out; "[reason]" is the empty template.
  excused() { grep -qsE "^No $1: *[^[ ]" "$plan"; }

  while IFS= read -r line; do
    task=$(echo "$line" | grep -oE 'T[0-9]+' | head -1)
    level=$(echo "$line" | sed -nE 's/.*[] 0-9]Test \((unit|integration|e2e)\): .*/\1/p')
    if [ -z "$level" ]; then
      complain "$task has no level: write Test (unit, integration or e2e): ..."
    fi
    found="$found $level"
    case "$line" in "- [ ]"*) complain "$task is still open" ;; esac
    for step in RED GREEN; do
      grep -qsF "| $task | $step |" "$log" || complain "$task has no $step run"
    done
  done < <(grep -E '^- \[[ xX]\] T[0-9]+ (\[[^]]*\] )*Test( \([^)]*\))?: ' "$tasks" || true)
  [ -n "$found" ] || die "$tasks has no \"Test (level):\" task: every behavior starts with one"

  for level in unit integration; do
    case "$found " in *" $level "*) continue ;; esac
    excused "$level tests" ||
      complain "no $level test. Add one, or write \"No $level tests: <reason>\" in plan.md"
  done
  if ! excused "e2e tests"; then
    case "$found " in *" e2e "*) ;; *)
      complain "no e2e test. Add one, or write \"No e2e tests: <reason>\" in plan.md" ;;
    esac
    for story in $(grep -E '^- \[[ xX]\] T[0-9]+ ' "$tasks" | grep -oE '\[US[0-9]+\]' | tr -d '[]' | sort -u); do
      grep -qE "^- \[[ xX]\] T[0-9]+ (\[P\] )?\[$story\] Test \(e2e\): " "$tasks" ||
        excused "e2e tests \($story\)" ||
        complain "$story has no e2e test. Add one, or write \"No e2e tests ($story): <reason>\" in plan.md"
    done
  fi
  [ "$bad" = 0 ] || exit 1
  echo "tdd: every test task was red, then green, at the unit, integration and e2e levels the plan asks for"
}

gate() {
  check
  "$CARGO" fmt --all --check
  scripts/third-party-licenses.py --check
  "$CARGO" clippy --workspace --all-targets -- -D warnings
  local group vars
  for group in up compat mssql nosql; do
    vars=$(scripts/test-db.sh "$group")
    eval "$vars"
  done
  run_tests --workspace
  [ "$STATUS" = 0 ] || die "tests failed"
  echo "tdd: gate passed ($PASSED tests). The test databases are still running: scripts/test-db.sh down"
}

case "${1:-}" in
  red | green) step "$@" ;;
  check) check ;;
  gate) gate ;;
  *) sed -n '2,11s/^# \{0,1\}//p' "$0"; exit 2 ;;
esac
