### Rowlens

- `scripts/tdd` takes the arguments of `cargo test`, such as
  `scripts/tdd red T004 -p rowlens-sql split::tests::keeps_dollar_quotes`. Stubs have `todo!()` bodies.
- Database tests need their server: `eval "$(scripts/test-db.sh up)"`, or `compat`, `mssql`, `nosql`. `scripts/tdd` refuses a test
  that skipped itself because its server is not running. `scripts/tdd gate` starts all of them; stop them with
  `scripts/test-db.sh down`.
- A test with the same name in several files of `crates/rowlens-drivers/tests/` needs `--no-fail-fast`.
- An e2e test drives a real view in a GPUI test window with clicks and keys, on a real connection, and checks the screen and the
  database. Calling the view's methods instead is not e2e. Follow `crates/rowlens-app/src/console_ui_tests.rs`.
