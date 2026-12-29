---
name: den-vang-new-page
description: Add or modify a page in a den-vang desktop app with complete UI states, data safety, and tests.
---

# Add or Edit a Page (den-vang)

Follow these steps in order:

1. **Read the rules**: Read `.den-vang/standard/ux-states.md`, `.den-vang/standard/data.md`, and `.den-vang/standard/testing.md`.
2. **Read the example page**: Read `crates/*-app/src/notes.rs`, `notes_model.rs`, and `notes_ui_tests.rs` in `.den-vang/example/` (or your app's existing page) to see how `NotesModel`, `NotesPanel`, `AppBench`, and `TestLatches` work.
3. **Test first**: Write failing UI tests (`AppBench`) for all five required states (`DV-TEST-1`): loading, empty, error with Retry, populated, and layout at `800×500`, plus any concurrent/unsaved-work behavior. Confirm each test fails red for the expected reason before implementing.
4. **Implement cleanly**:
   - Put shared state and sequential disk writes in a single model (`*-app/src/*_model.rs`).
   - Run I/O via `runtime::blocking` / `runtime::run`, never blocking the UI thread.
   - Use `.small()` controls (`.xsmall()` only for dense row icon buttons), `cx.theme()` colors only, `.tooltip(...)` on icon-only buttons, and `.min_w_0()` + `.truncate()` on long text.
5. **Verify**: Run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `scripts/den-vang check`.
