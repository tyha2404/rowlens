---
name: den-vang-new-app
description: Build a new desktop app in this repository following the den-vang standard and example.
---

# New Desktop App (den-vang)

Follow these steps in order:

1. **Read the standard**: Read `.den-vang/standard/index.md` and every rule file under `.den-vang/standard/`. If `.specify/` / `sdd-tdd` is present in this repo, follow `spec → plan → tasks` first and use `.den-vang/standard/` as input to `plan`.
2. **Clarify requirements**: If the app name or its main purpose is missing, ask at most three short questions before writing code.
3. **Start the app**: Run the exact shell steps in the `Bắt đầu app` section of `.den-vang/standard/index.md`, replacing the placeholders with your app's chosen names.
4. **Verify baseline**: Run `scripts/den-vang check`.
5. **Build the main page**: Follow the `den-vang-new-page` skill to build the app's main page(s) test-first.
6. **Remove the sample page**: Delete the sample Notes page (`notes.rs`, `notes_model.rs`, `notes_ui_tests.rs`, `notes_store.rs`, `core/notes.rs`) once your main page replaces it, and keep all tests passing.
7. **Checklist & verify**: Go through `.den-vang/standard/checklist.md`, run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `scripts/den-vang check`. Open the real app (`cargo run`) if possible, and report clearly what was and was not visually verified.
