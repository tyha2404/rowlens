# TDD log

Written by `scripts/tdd.sh`; do not edit by hand.

| Task | Step | Time (UTC) | Command | Result |
|---|---|---|---|---|
| T003 | RED | 2026-12-26 16:42 | `cargo test -p rowlens-sql --lib groups_rows_into_foreign_keys` | 0 passed, 1 failed |
| T003 | GREEN | 2026-12-26 16:42 | `cargo test -p rowlens-sql --lib groups_rows_into_foreign_keys` | 1 passed, 0 failed |
| T011 | RED | 2026-12-26 16:44 | `cargo test -p rowlens-sql --lib join_inserts_table_alias_and_condition` | 0 passed, 1 failed |
| T010 | RED | 2026-12-26 16:44 | `cargo test -p rowlens-sql --test stress joins_with_ten_thousand_foreign_keys` | 0 passed, 1 failed |
| T008 | RED | 2026-12-26 16:44 | `cargo test -p rowlens-app joins_are_suggested_on_request_when_auto_is_off` | 0 passed, 1 failed |
| T007 | RED | 2026-12-26 16:44 | `cargo test -p rowlens-app a_related_table_is_joined_from_the_suggestions` | 0 passed, 1 failed |
| T009 | RED | 2026-12-26 16:45 | `cargo test -p rowlens-drivers --no-fail-fast join_suggestions_run` | 0 passed, 5 failed |
| T011 | GREEN | 2026-12-26 16:45 | `cargo test -p rowlens-sql --lib join_inserts_table_alias_and_condition` | 1 passed, 0 failed |
| T013 | RED | 2026-12-26 16:45 | `cargo test -p rowlens-sql --lib join_follows_incoming_keys` | 0 passed, 1 failed |
| T013 | GREEN | 2026-12-26 16:45 | `cargo test -p rowlens-sql --lib join_follows_incoming_keys` | 1 passed, 0 failed |
| T015 | RED | 2026-12-26 16:45 | `cargo test -p rowlens-sql --lib related_tables_come_first` | 0 passed, 1 failed |
| T015 | GREEN | 2026-12-26 16:45 | `cargo test -p rowlens-sql --lib related_tables_come_first` | 1 passed, 0 failed |
| T010 | GREEN | 2026-12-26 16:45 | `cargo test -p rowlens-sql --test stress joins_with_ten_thousand_foreign_keys` | 1 passed, 0 failed |
| T009 | GREEN | 2026-12-26 16:45 | `cargo test -p rowlens-drivers --no-fail-fast join_suggestions_run` | 5 passed, 0 failed |
| T017 | RED | 2026-12-26 16:45 | `cargo test -p rowlens-sql --lib nearest_table_comes_first` | 0 passed, 1 failed |
| T017 | GREEN | 2026-12-26 16:46 | `cargo test -p rowlens-sql --lib nearest_table_comes_first` | 1 passed, 0 failed |
| T019 | RED | 2026-12-26 16:46 | `cargo test -p rowlens-sql --lib only_tables_in_scope_are_joined` | 0 passed, 1 failed |
| T019 | GREEN | 2026-12-26 16:46 | `cargo test -p rowlens-sql --lib only_tables_in_scope_are_joined` | 1 passed, 0 failed |
| T021 | RED | 2026-12-26 16:46 | `cargo test -p rowlens-sql --lib no_join_where_on_does_not_fit` | 0 passed, 1 failed |
| T021 | GREEN | 2026-12-26 16:46 | `cargo test -p rowlens-sql --lib no_join_where_on_does_not_fit` | 1 passed, 0 failed |
| T008 | GREEN | 2026-12-26 16:47 | `cargo test -p rowlens-app joins_are_suggested_on_request_when_auto_is_off` | 1 passed, 0 failed |
| T007 | GREEN | 2026-12-26 16:47 | `cargo test -p rowlens-app a_related_table_is_joined_from_the_suggestions` | 1 passed, 0 failed |
| T027 | RED | 2026-12-26 16:47 | `cargo test -p rowlens-sql --lib on_offers_the_whole_condition` | 0 passed, 1 failed |
| T026 | RED | 2026-12-26 16:48 | `cargo test -p rowlens-drivers --no-fail-fast join_conditions_run` | 0 passed, 5 failed |
| T025 | RED | 2026-12-26 16:48 | `cargo test -p rowlens-app a_join_condition_is_completed_after_on` | 0 passed, 1 failed |
| T027 | GREEN | 2026-12-26 16:48 | `cargo test -p rowlens-sql --lib on_offers_the_whole_condition` | 1 passed, 0 failed |
| T026 | GREEN | 2026-12-26 16:48 | `cargo test -p rowlens-drivers --no-fail-fast join_conditions_run` | 5 passed, 0 failed |
| T025 | GREEN | 2026-12-26 16:49 | `cargo test -p rowlens-app a_join_condition_is_completed_after_on` | 1 passed, 0 failed |
| T029 | RED | 2026-12-26 16:49 | `cargo test -p rowlens-sql --lib on_covers_every_earlier_table` | 0 passed, 1 failed |
| T029 | GREEN | 2026-12-26 16:49 | `cargo test -p rowlens-sql --lib on_covers_every_earlier_table` | 1 passed, 0 failed |
| T031 | RED | 2026-12-26 16:49 | `cargo test -p rowlens-sql --lib on_after_a_derived_table_offers_nothing` | 0 passed, 1 failed |
| T031 | GREEN | 2026-12-26 16:49 | `cargo test -p rowlens-sql --lib on_after_a_derived_table_offers_nothing` | 1 passed, 0 failed |
| T035 | RED | 2026-12-26 16:50 | `cargo test -p rowlens-sql --lib a_taken_alias_gets_a_number` | 0 passed, 1 failed |
| T043 | RED | 2026-12-26 16:50 | `cargo test -p rowlens-drivers --no-fail-fast join_suggestions_cross_schemas` | 0 passed, 3 failed |
| T034 | RED | 2026-12-26 16:50 | `cargo test -p rowlens-drivers --no-fail-fast join_suggestions_run_on_a_complex_schema` | 0 passed, 5 failed |
| T033 | RED | 2026-12-26 16:50 | `cargo test -p rowlens-app a_second_key_to_the_same_table_is_joined` | 0 passed, 1 failed |
| T037 | RED | 2026-12-26 16:51 | `cargo test -p rowlens-sql --lib aliases_are_never_keywords` | 0 passed, 1 failed |
| T043 | RED | 2026-12-26 16:51 | `cargo test -p rowlens-drivers --no-fail-fast join_suggestions_cross_schemas` | 0 passed, 3 failed |
| T035 | GREEN | 2026-12-26 16:51 | `cargo test -p rowlens-sql --lib a_taken_alias_gets_a_number` | 1 passed, 0 failed |
| T033 | GREEN | 2026-12-26 16:51 | `cargo test -p rowlens-app a_second_key_to_the_same_table_is_joined` | 1 passed, 0 failed |
| T037 | GREEN | 2026-12-26 16:52 | `cargo test -p rowlens-sql --lib aliases_are_never_keywords` | 1 passed, 0 failed |
| T039 | RED | 2026-12-26 16:52 | `cargo test -p rowlens-sql --lib composite_multiple_and_self_keys` | 0 passed, 1 failed |
| T039 | GREEN | 2026-12-26 16:52 | `cargo test -p rowlens-sql --lib composite_multiple_and_self_keys` | 1 passed, 0 failed |
| T041 | RED | 2026-12-26 16:52 | `cargo test -p rowlens-sql --lib names_are_quoted` | 0 passed, 1 failed |
| T041 | RED | 2026-12-26 16:53 | `cargo test -p rowlens-sql --lib names_are_quoted` | 0 passed, 1 failed |
| T041 | GREEN | 2026-12-26 16:53 | `cargo test -p rowlens-sql --lib names_are_quoted` | 1 passed, 0 failed |
| T034 | GREEN | 2026-12-26 16:53 | `cargo test -p rowlens-drivers --no-fail-fast join_suggestions_run_on_a_complex_schema` | 5 passed, 0 failed |
| T044 | RED | 2026-12-26 16:53 | `cargo test -p rowlens-sql --lib other_schemas_are_qualified` | 0 passed, 1 failed |
| T044 | GREEN | 2026-12-26 16:54 | `cargo test -p rowlens-sql --lib other_schemas_are_qualified` | 1 passed, 0 failed |
| T043 | GREEN | 2026-12-26 16:54 | `cargo test -p rowlens-drivers --no-fail-fast join_suggestions_cross_schemas` | 3 passed, 0 failed |
| T046 | RED | 2026-12-26 16:54 | `cargo test -p rowlens-sql --lib names_match_by_dialect` | 0 passed, 1 failed |
| T046 | GREEN | 2026-12-26 16:54 | `cargo test -p rowlens-sql --lib names_match_by_dialect` | 1 passed, 0 failed |
| T048 | RED | 2026-12-26 16:54 | `cargo test -p rowlens-sql --lib long_conditions_are_shortened_in_the_middle` | 0 passed, 1 failed |
| T048 | GREEN | 2026-12-26 16:54 | `cargo test -p rowlens-sql --lib long_conditions_are_shortened_in_the_middle` | 1 passed, 0 failed |
| T019 | RED | 2026-12-26 16:59 | `cargo test -p rowlens-sql --lib only_tables_in_scope_are_joined` | 0 passed, 1 failed |
| T019 | GREEN | 2026-12-26 16:59 | `cargo test -p rowlens-sql --lib only_tables_in_scope_are_joined` | 1 passed, 0 failed |
| T056 | RED | 2026-12-26 17:06 | `cargo test -p rowlens-app suggestions_keep_their_width_near_the_window_edge` | 0 passed, 1 failed |
| T056 | RED | 2026-12-26 17:08 | `cargo test -p rowlens-app suggestions_keep_their_width_near_the_window_edge` | 0 passed, 1 failed |
| T056 | GREEN | 2026-12-26 17:08 | `cargo test -p rowlens-app suggestions_keep_their_width_near_the_window_edge` | 1 passed, 0 failed |
| T058 | RED | 2026-12-26 17:15 | `cargo test -p rowlens-sql --lib a_comma_starts_a_new_join_scope` | 0 passed, 1 failed |
| T058 | GREEN | 2026-12-26 17:15 | `cargo test -p rowlens-sql --lib a_comma_starts_a_new_join_scope` | 1 passed, 0 failed |
| T065 | RED | 2026-12-26 17:31 | `@rust -p rowlens-sql --lib table_hints_are_not_aliases` | 0 passed, 1 failed |
| T067 | RED | 2026-12-26 17:31 | `@rust -p rowlens-sql --lib no_join_inside_an_open_quote` | 0 passed, 1 failed |
| T064 | RED | 2026-12-26 17:32 | `@rust -p rowlens-drivers --no-fail-fast join_suggestions_after_table_hints` | 1 passed, 2 failed |
| T067 | GREEN | 2026-12-26 17:32 | `@rust -p rowlens-sql --lib no_join_inside_an_open_quote` | 1 passed, 0 failed |
| T064 | GREEN | 2026-12-26 17:32 | `@rust -p rowlens-drivers --no-fail-fast join_suggestions_after_table_hints` | 3 passed, 0 failed |
| T065 | RED | 2026-12-26 17:32 | `@rust -p rowlens-sql --lib table_hints_are_not_aliases` | 0 passed, 1 failed |
| T065 | GREEN | 2026-12-26 17:32 | `@rust -p rowlens-sql --lib table_hints_are_not_aliases` | 1 passed, 0 failed |
