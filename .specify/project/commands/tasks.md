### Rowlens

- An integration test names the databases it runs on. A confirmation, a read-only refusal or a disabled button is a behavior of
  its own, with an e2e test.
- The Setup phase starts the test databases the feature needs, and the Finish phase updates SPEC.md, README.md, CHANGELOG.md and
  the row in `docs/test-coverage.md`.
