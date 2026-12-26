# TDD log

Written by `scripts/tdd`; do not edit by hand.

| Task | Step | Time (UTC) | Command | Result |
|---|---|---|---|---|
| BUG-connections-file | RED | 2026-12-26 17:38 | `@rust -p rowlens-config --lib an_unreadable_file_refuses_to_save` | 0 passed, 1 failed |
| BUG-connections-file | GREEN | 2026-12-26 17:42 | `@rust -p rowlens-config --lib an_unreadable_file_refuses_to_save` | 1 passed, 0 failed |
