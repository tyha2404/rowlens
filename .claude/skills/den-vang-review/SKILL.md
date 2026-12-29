---
name: den-vang-review
description: Review a change or repository against the den-vang desktop app standard without editing files unless asked.
---

# Review Against Standard (den-vang)

Do not edit files unless the user explicitly asks you to fix findings.

1. **Run machine checks**: Run `scripts/den-vang check` and record every reported line.
2. **Walk the manual checklist**: Check every item in `.den-vang/standard/checklist.md` against the changed files and surrounding code.
3. **Report findings**: For each problem, cite the rule code, file path, and line number (e.g., `DV-UX-5 crates/so-tay-app/src/home.rs:42`). State clearly which checks passed, which failed, and what could not be verified (such as visual appearance or other OS targets).
