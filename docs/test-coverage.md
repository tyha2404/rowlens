# Đối chiếu SPEC với test

Các tính năng có trước quy trình SDD và TDD không có `specs/NNN-ten/`. Với chúng, [SPEC.md](../SPEC.md) là đặc tả, và bảng này cho biết
mỗi yêu cầu đã có test nào và còn thiếu gì.

- **Không viết ngược** spec, plan và tasks cho code đã có, và không ghi "đỏ" giả vào `tdd.md`.
- **Trước khi sửa một tính năng cũ**, xem dòng của nó ở đây. Phần sắp đụng tới mà còn thiếu test thì viết test `Characterize:` trước.
- Test `Characterize` xanh ngay từ đầu, nên hãy tạm làm hỏng đoạn code nó canh, xem nó đỏ, rồi hoàn nguyên.
- Test làm lộ ra lỗi thì đó là việc sửa lỗi: đỏ, sửa, xanh.
- Thêm yêu cầu vào SPEC.md thì thêm dòng ở đây. `scripts/spec-coverage.py` báo khi bảng thiếu mã hoặc nêu test không tồn tại.

Lập ngày 2026-12-26, chủ yếu dựa trên tên test, không đo độ phủ dòng lệnh. "—" ở cột cuối nghĩa là chưa thấy thiếu gì, không phải đã chứng minh
đủ. Trong 159 yêu cầu: 69 chưa thấy thiếu, 68 có test nhưng còn thiếu một phần, 22 chưa có test.

E2E chạy trên SQLite, trừ khi tên test nêu CSDL khác.

## Thứ tự bù nên làm

1. **An toàn dữ liệu còn lại:** SAFE-05 ở Import, Transfer, Schema Compare và Dashboard; DATA-07; DASH-04; SAFE-02; SAFE-04; CON-23 khi thoát.
2. **Bảo mật:** SEC-04, AI-04, AI-08.
3. **Mất kết nối và huỷ:** CONN-13, CONN-23, CON-07, CON-15, DATA-25.
4. Phần còn lại: bù khi có việc phải sửa tới tính năng đó.

## Kết nối (CONN)

| Mã | Test | Còn thiếu |
|---|---|---|
| CONN-01 | Integration: `special_characters_in_the_path`<br>Unit: `a_failed_file_dialog_is_not_a_cancel`<br>E2E: `a_picked_sqlite_file_connects`, `a_cancelled_file_dialog_changes_nothing`, `only_sqlite_has_a_browse_button`, `a_typed_home_path_is_the_home_folder` | form: đủ trường theo từng loại (e2e) |
| CONN-02 | — | form: trường nào hiện theo driver (e2e) |
| CONN-03 | — | giá trị mặc định của form |
| CONN-04 | Unit: `products_have_their_own_ports`, `hosted_services_start_with_tls_required`, `example_urls_name_their_product`<br>E2E: `the_url_example_follows_the_type` | cổng và SSL mode điền sẵn trong form (e2e) |
| CONN-05 | Unit: `validate_requires_host_or_file`, `jump_hosts_are_validated_and_saved_without_secrets`, `the_database_is_a_number` | file CA, file khoá SSH, user của SQL Server; thông báo trong form (e2e) |
| CONN-06 | Unit: `parses_postgres_url`, `parses_mysql_ssl_spelling`, `parses_sqlite_path`, `product_schemes_pick_the_product_its_port_and_its_tls_policy`, `rejects_unknown_scheme_and_sslmode` | — |
| CONN-07 | Integration: `password_auth_forwards_and_learns_the_host_key` | nút Test Connection (e2e) |
| CONN-08 | Unit: `a_copied_connection_brings_its_secrets`, `upsert_duplicate_remove_and_order` | lưu trước khi kết nối, xoá phải bấm hai lần (e2e) |
| CONN-09 | — | lưu kết nối đang mở mà không mất phiên (e2e) |
| CONN-10 | — | nhiều kết nối cùng lúc (e2e) |
| CONN-11 | — | hỏi lại mật khẩu (e2e) |
| CONN-12 | E2E: `disconnecting_with_a_transaction_is_confirmed` | — |
| CONN-13 | Integration: `a_killed_session_is_closed`, `idle_transaction_kill_is_seen_without_a_round_trip` | vòng tự kết nối lại: 12 lần, tạm dừng khi có transaction |
| CONN-14 | Unit: `identity_is_the_id_or_the_target_without_password` | biến môi trường lúc khởi động (e2e) |
| CONN-15 | — | timeout kết nối, chờ file SQLite bận |
| CONN-16 | Unit: `session_timeouts_default_on_production_only`<br>Integration: `production_sessions_get_lock_and_idle_timeouts`, `production_sessions_get_a_lock_timeout` | — |
| CONN-20 | Integration: `password_auth_forwards_and_learns_the_host_key`, `encrypted_key_file_auth` | đăng nhập bằng SSH agent |
| CONN-21 | Unit: `jump_hosts_parse_in_order_and_inherit_the_sign_in`, `jump_host_text_accepts_ipv6_and_rejects_nonsense`<br>Integration: `several_jump_hosts_are_chained_in_order`<br>E2E: `jump_hosts_survive_the_form_and_new_ones_follow_the_bastion` | — |
| CONN-22 | Integration: `changed_host_key_is_rejected`, `password_auth_forwards_and_learns_the_host_key` | tắt "tin host mới" |
| CONN-23 | Integration: `postgres_through_tunnel`, `mysql_through_tunnel` | mở lại tunnel bị đứt |

## Nhập kết nối (IMPC)

| Mã | Test | Còn thiếu |
|---|---|---|
| IMPC-01 | — | mở từ menu và form (e2e) |
| IMPC-02 | Unit: `reads_urls_users_and_tunnels_from_the_three_files`, `reads_connections_credentials_tunnels_and_environment`, `reads_drivers_hosts_environment_and_tunnels`, `bookmarks_become_connections_with_their_passwords`, `reads_the_app_database_and_decrypts_passwords`, `reads_lines_and_decrypts_passwords`, `reads_tcp_and_tunnelled_connections`, `reads_all_three_lists_from_settings_with_comments`, `favorites_and_groups_are_flattened`, `pgpass_lines_with_wildcards_comments_and_escapes` | — |
| IMPC-03 | Unit: `reads_an_export`, `sessions_and_folders`, `mixed_urls_comments_and_failures` | — |
| IMPC-04 | Unit: `reads_connections_credentials_tunnels_and_environment`, `postgres_short_form_and_multiple_hosts` | — |
| IMPC-05 | Unit: `credentials_file_decrypts_with_dbeavers_key`, `both_password_forms_decrypt`, `passwords_are_unshifted`, `robo3t_connections_with_encrypted_passwords`, `redisinsight_takes_only_clear_passwords` | — |
| IMPC-06 | Unit: `production_is_recognised_from_the_name_only_as_a_whole_word` | — |
| IMPC-07 | Unit: `duplicates_compare_the_place_and_the_user_not_the_name`, `a_scan_groups_by_kind_and_merges_the_same_connection_across_tools`<br>E2E: `what_is_already_saved_starts_unticked_and_added_urls_join_the_lists`, `a_kind_of_database_lists_its_connections_and_the_ticked_ones_are_saved` | — |

## Explorer (EXP)

| Mã | Test | Còn thiếu |
|---|---|---|
| EXP-01 | E2E: `postgres_databases_filter_and_console`, `sqlite_rows_act_from_their_hover_buttons_and_search` | — |
| EXP-02 | Unit: `groups_by_kind_with_counts`, `collections_and_keys_are_not_tables`<br>Integration: `collections_are_listed_as_tables`, `keys_are_listed_as_tables` | — |
| EXP-03 | E2E: `postgres_databases_filter_and_console` | SQL Server |
| EXP-04 | Unit: `match_range_ignores_case`, `highlight_follows_the_dotted_query`, `search_counts_and_targets_the_first_match`<br>E2E: `sqlite_rows_act_from_their_hover_buttons_and_search` | — |
| EXP-05 | E2E: `empty_state_and_toolbar_add_connections`, `postgres_databases_filter_and_console`, `refreshing_a_database_finds_new_tables`, `icon_buttons_have_a_name` | — |
| EXP-06 | E2E: `a_disconnected_or_failed_row_connects_from_its_hover_button` | nhấp đúp và nhấp đơn vào bảng (e2e) |
| EXP-07 | Unit: `dml_from_catalog_uses_key`<br>E2E: `opens_on_the_schema_of_the_table` | mục nào có trong menu của từng loại đối tượng (e2e) |
| EXP-08 | Unit: `drop_statements`<br>E2E: `dropping_a_table_needs_its_name_typed`, `a_read_only_connection_drops_nothing` | — |
| EXP-09 | Unit: `an_unreadable_file_refuses_to_save`<br>E2E: `empty_state_and_toolbar_add_connections`, `a_disconnected_or_failed_row_connects_from_its_hover_button`, `an_unreadable_connection_file_is_not_an_empty_list` | — |
| EXP-10 | E2E: `hover_buttons_leave_the_badges_readable`, `postgres_databases_filter_and_console` | — |

## Console SQL (CON)

| Mã | Test | Còn thiếu |
|---|---|---|
| CON-01 | Unit: `statement_under_cursor`, `blank_lines_separate_statements_without_semicolons` | chạy vùng chọn, dừng ở lỗi đầu tiên và báo số câu bỏ qua (e2e) |
| CON-02 | Unit: `postgres_dollar_quoted_function`, `mysql_procedure_with_end_if`, `mysql_delimiter_command`, `sqlite_trigger_body`, `t_sql_go_lines_end_a_batch` | — |
| CON-03 | Unit: `extracts_and_rewrites_params`, `binds_named_parameters_per_dialect`, `typed_values`, `casts_and_strings_are_not_parameters`<br>Integration: `execute_with_params`, `parameters_are_bound_not_spliced` | hộp thoại hỏi giá trị (e2e) |
| CON-04 | Integration: `streams_in_batches`, `results_stream_in_batches` | giới hạn 100.000 dòng và 30 tab |
| CON-05 | Unit: `previews_are_single_line_and_short` | tab Output (e2e) |
| CON-06 | Unit: `postgres_messages`, `mysql_messages`, `sqlite_syntax_near`, `sqlite_unknown_table`, `location_goes_after_the_first_line`<br>Integration: `reports_server_errors_with_position` | bôi chọn từ gây lỗi (e2e) |
| CON-07 | Integration: `cancel_running_query`, `cancel_stops_the_statement_and_keeps_the_session`, `terminate_ends_the_session_and_its_query`, `terminate_ends_the_session` | nút Force stop sau 3 giây (e2e) |
| CON-08 | — | làm mới metadata sau DDL (e2e) |
| CON-10 | E2E: `a_production_write_is_confirmed_and_waits_for_commit`, `a_manual_transaction_starts_at_the_first_write` | — |
| CON-11 | E2E: `a_manual_transaction_starts_at_the_first_write` | — |
| CON-12 | Unit: `transaction_control`, `only_syntax_errors_keep_the_transaction`<br>Integration: `explicit_transactions`<br>E2E: `a_production_write_is_confirmed_and_waits_for_commit` | phím tắt, `BEGIN` gõ tay (e2e) |
| CON-13 | — | nhãn và cảnh báo transaction mở lâu (e2e) |
| CON-14 | — | nút Tx ẩn với MongoDB và Redis (e2e) |
| CON-15 | Integration: `a_killed_session_is_closed` | chạy lại sau khi mất kết nối (e2e) |
| CON-20 | Unit: `reuse_never_crosses_connections_databases_or_data_views` | không đổi được database khi đang chạy (e2e) |
| CON-21 | Unit: `round_trip_and_damaged_file`, `files_without_a_connection_still_load` | tự lưu sau 800 ms (e2e) |
| CON-22 | Unit: `drafts_are_kept_per_place_and_taken_once` | — |
| CON-23 | E2E: `closing_a_tab_with_a_transaction_is_confirmed` | thoát ứng dụng; đóng tab khi còn sửa chưa lưu (e2e) |
| CON-24 | Unit: `moving_a_tab_keeps_the_same_one_active`, `tab_order_opens_last_moves_and_picks_a_neighbour`<br>E2E: `tabs_are_reordered_by_dragging_and_by_keyboard`, `a_new_tab_opens_last_and_any_tab_can_be_dragged`, `closing_a_tab_shows_its_neighbour_or_keeps_the_shown_one`, `holding_a_dragged_tab_at_the_edge_scrolls_the_strip` | — |
| CON-25 | Unit: `tool_tabs_round_trip_and_unknown_ones_do_not_lose_the_consoles`<br>E2E: `tool_tabs_come_back_after_a_restart`, `every_kind_of_tool_can_be_reopened` | — |

## Hỗ trợ viết SQL (SQL)

| Mã | Test | Còn thiếu |
|---|---|---|
| SQL-01 | Unit: `tables_after_from_and_join`, `columns_of_tables_in_the_statement`, `alias_and_schema_qualifiers`, `statement_scope_and_ctes`, `insert_update_and_function_sources`, `completion_with_ten_thousand_tables`, `join_inserts_table_alias_and_condition`, `only_tables_in_scope_are_joined`, `on_offers_the_whole_condition`, `joins_with_ten_thousand_foreign_keys`, `a_comma_starts_a_new_join_scope`, `table_hints_are_not_aliases`, `no_join_inside_an_open_quote`<br>Integration: `join_suggestions_run`, `join_conditions_run`, `join_suggestions_run_on_a_complex_schema`, `join_suggestions_cross_schemas`, `join_suggestions_after_table_hints`<br>E2E: `a_related_table_is_joined_from_the_suggestions`, `joins_are_suggested_on_request_when_auto_is_off`, `a_join_condition_is_completed_after_on`, `a_second_key_to_the_same_table_is_joined`, `suggestions_keep_their_width_near_the_window_edge` | chọn gợi ý thường (bảng, cột) trong editor (e2e) |
| SQL-02 | Unit: `user_override_applies_regardless_of_case`, `missing_file_gives_builtins`, `expands_placeholders_to_defaults` | — |
| SQL-03 | Unit: `detects_unknown_column_and_table`, `detects_null_comparison_and_missing_where`, `no_false_trailing_comma_error`, `no_false_positives_around_subqueries`, `quick_fix_replacement_is_applicable` | gạch chân trong editor (e2e) |
| SQL-04 | Unit: `offers_quick_fix_and_refactors`, `renames_alias_and_expands_star`, `qualifies_unambiguous_columns` | — |
| SQL-05 | Unit: `renames_cte_everywhere`, `renames_alias_in_correlated_subquery` | hộp thoại đổi tên (e2e) |
| SQL-06 | Unit: `format_options_follow_editor_settings`, `layout`, `format_is_token_preserving_and_idempotent` | — |
| SQL-07 | Unit: `analyze_is_refused_or_rolled_back_for_writes`<br>Integration: `explain_plans_and_analyze_never_writes`, `explain_walks_the_whole_plan`, `explain_builds_a_tree` | cây kế hoạch trên màn hình (e2e) |

## Lưới kết quả (GRID)

| Mã | Test | Còn thiếu |
|---|---|---|
| GRID-01 | Integration: `generated_paging_and_filter_queries_run_on_the_server`<br>E2E: `rows_are_counted_when_asked`, `a_table_without_its_connection_says_it_waits`, `the_table_toolbar_stays_on_one_row` | đổi cỡ trang (e2e) |
| GRID-02 | Unit: `keyset_first_and_next_page`, `stable_paging_orders_by_key_unless_sorted`, `keyset_pages_expand_the_row_comparison` | — |
| GRID-03 | Unit: `all_grid_operators`, `value_list_filters_with_null`, `column_filters_combine`<br>Integration: `json_and_array_filters_run_on_the_server`, `json_filters_run_on_the_server` | bộ lọc trên cột (e2e) |
| GRID-04 | Unit: `filters_any_or_one_column`, `sorts_with_nulls_last`, `data_view_query_takes_typed_condition_and_order` | sắp xếp ở server (e2e) |
| GRID-05 | — | menu ô (e2e) |
| GRID-06 | Unit: `tree_rows_list_every_node_and_respect_folding`, `clipboard_and_viewer_text`, `long_bytes_are_truncated` | — |
| GRID-10 | Unit: `resolves_editable_results`, `editable_sources`<br>E2E: `a_read_only_connection_changes_nothing` | — |
| GRID-11 | Unit: `structured_values_are_checked_before_staging`, `quick_values_follow_the_column_type`<br>E2E: `a_cell_is_edited_previewed_and_saved` | F2, Esc, panel JSON (e2e) |
| GRID-12 | Unit: `new_rows_respect_the_filter_and_snapshot_follows_view`, `pending_changes_drop_no_op_edits` | thêm, nhân bản, xoá, hoàn tác (e2e) |
| GRID-13 | E2E: `a_cell_is_edited_previewed_and_saved` | — |
| GRID-14 | Unit: `undo_round_trips_on_real_databases`<br>E2E: `a_cell_is_edited_previewed_and_saved`, `a_grid_save_joins_the_open_transaction` | savepoint qua giao diện mới thử trên SQLite |
| GRID-15 | Unit: `optimistic_update_checks_loaded_values`, `optimistic_delete_checks_loaded_values`<br>E2E: `a_row_changed_by_someone_else_is_a_conflict` | — |
| GRID-16 | E2E: `staged_edits_are_not_lost_to_a_page_or_a_run` | lọc và sắp xếp khi còn sửa chưa lưu (e2e) |
| GRID-20 | Unit: `csv_quotes_and_nulls`, `tsv_for_spreadsheets`, `json_types`, `markdown_table`, `xml_is_well_formed_and_lossless`, `xlsx_keeps_types_and_refuses_clipboard` | menu Copy as (e2e) |
| GRID-21 | Unit: `excel_rows_with_trailing_newline`, `header_is_skipped_and_short_rows_keep_defaults`, `errors` | dán vào lưới (e2e) |
| GRID-22 | Unit: `row_height_follows_density_and_font_size`<br>Integration: `density_survives_a_restart`<br>E2E: `compact_is_chosen_in_settings`, `density_changes_an_open_grid`, `a_compact_cell_is_edited` | — |

## An toàn dữ liệu (SAFE)

| Mã | Test | Còn thiếu |
|---|---|---|
| SAFE-01 | Unit: `update_delete_without_where`, `ddl_dangers`, `redis_writes_and_dangers_are_classified`, `mongo_writes_and_dangers_are_classified`<br>E2E: `sql_from_elsewhere_is_confirmed_too` | tắt xác nhận trong Settings |
| SAFE-02 | Unit: `partly_selected_write_is_flagged`, `selection_without_the_where_line_is_flagged` | hộp thoại (e2e) |
| SAFE-03 | Unit: `rows_a_write_will_change_are_counted`, `count_sql_mirrors_the_filter`, `must_match_exactly`, `row_counts_lead_the_question`, `a_save_question_shows_whole_statements`, `a_save_question_stays_small`<br>E2E: `a_production_write_is_confirmed_and_waits_for_commit`, `a_dangerous_production_write_needs_the_name_typed`, `a_grid_save_on_production_is_confirmed`, `a_grid_save_question_shows_the_whole_statement`, `a_destructive_question_leads_with_the_number` | tắt xác nhận trong Settings |
| SAFE-04 | Unit: `mysql_ddl_commits_implicitly` | hộp thoại trên MySQL (e2e) |
| SAFE-05 | Unit: `the_readonly_flag_is_read_from_command_info`, `writes_are_refused`, `saved_safety_settings_not_in_force_are_reported`<br>Integration: `read_only_sessions_reject_writes`, `tls_and_read_only`, `read_only_and_missing_file`, `a_read_only_connection_refuses_writes`, `read_only_connections_refuse_writes`<br>E2E: `a_read_only_connection_changes_nothing`, `a_read_only_connection_drops_nothing`, `a_read_only_connection_restores_nothing`, `apply_is_off_on_a_read_only_connection` | Import, Transfer, Schema Compare, Dashboard (e2e) |
| SAFE-06 | Unit: `undo_sql_restores_old_values`, `change_record_undoes_in_reverse_order`, `the_capture_select_is_limited_per_dialect`<br>E2E: `the_change_log_follows_the_transaction`, `a_cell_is_edited_previewed_and_saved` | — |
| SAFE-07 | Unit: `foreign_key_errors_name_the_tables` | — |

## Lịch sử (HIST)

| Mã | Test | Còn thiếu |
|---|---|---|
| HIST-01 | Unit: `search_newest_first_by_words_and_connection`, `keeps_the_newest_entries_and_compacts`, `append_reload_and_skip_damaged_lines`<br>E2E: `sql_from_elsewhere_is_confirmed_too` | cửa sổ lịch sử (e2e) |
| HIST-02 | Unit: `change_records_survive_a_reload` | vẫn ghi khi lịch sử bị tắt |
| HIST-03 | Unit: `searches_bookmarks_by_name_tag_or_sql`, `tags_are_trimmed` | lưu và ghi đè (e2e) |

## Thiết kế schema (SCH)

| Mã | Test | Còn thiếu |
|---|---|---|
| SCH-01 | Unit: `new_table_sql`, `edit_round_trip_has_no_changes_then_alters` | tạo bảng qua giao diện (e2e) |
| SCH-02 | Integration: `sqlserver_accepts_the_offered_types` | — |
| SCH-03 | Unit: `validation_errors` | — |
| SCH-04 | Unit: `new_table_sql`, `edit_round_trip_has_no_changes_then_alters` | — |
| SCH-05 | Unit: `destructive_and_production_changes_are_confirmed`<br>Integration: `sqlite_renames_keep_the_data`, `postgres_renames_keep_the_data`, `mysql_renames_keep_the_data`, `sqlserver_renames_keep_the_data`<br>E2E: `dropping_a_column_is_confirmed` | — |
| SCH-06 | Unit: `sqlite_rebuild_keeps_triggers`, `finds_what_a_rebuild_would_lose`<br>Integration: `sqlite_rebuild_loses_nothing` | — |
| SCH-07 | Unit: `diff_adding_not_null_column_without_default_is_safe` | — |
| SCH-10 | Unit: `ddl_of_each_kind`, `object_keys_round_trip`, `generates_table_ddl_and_dml_for_dialects` | tab DDL (e2e) |
| SCH-20 | Unit: `reverse_engineers_tables_and_edges`, `filters_tables_by_glob_list`, `layout_is_layered_by_fk_depth_without_overlaps`, `nullable_key_marks_parent_as_optional` | — |
| SCH-21 | Unit: `fits_width_to_content_and_hits_topmost` | kéo, zoom (e2e) |
| SCH-22 | Unit: `svg_contains_tables_columns_and_edges`, `round_trips_through_json` | — |
| SCH-23 | — | không cần test: chức năng không tồn tại |
| SCH-30 | Unit: `adding_tables_suggests_fk_joins`, `joins_in_any_order_and_composite_keys`, `full_join_is_flagged_on_mysql` | dựng bằng chuột (e2e) |
| SCH-31 | Unit: `grid_maps_to_sql_with_automatic_group_by`, `explicit_group_by_is_kept`, `raw_conditions_are_parenthesized_in_groups` | — |
| SCH-32 | Unit: `from_sql_reads_a_full_select`, `from_sql_warns_about_what_it_cannot_represent`, `sql_round_trips_through_the_design` | — |
| SCH-33 | — | preview 100 dòng, Send to console (e2e) |

## Công cụ dữ liệu (DATA)

| Mã | Test | Còn thiếu |
|---|---|---|
| DATA-01 | Unit: `detects_file_kinds`, `reads_quotes_nulls_and_newlines`, `reads_sheets_types_and_dates`, `array_of_objects`, `json_lines_and_errors` | — |
| DATA-02 | Unit: `infers_types`, `maps_columns_by_name`, `dates_and_timestamps` | — |
| DATA-03 | — | tạo bảng mới khi import (e2e) |
| DATA-04 | Integration: `skip_stop_and_upsert`, `failures_roll_back_and_truncate_first_replaces` | — |
| DATA-05 | Integration: `skip_stop_and_upsert` | lưu danh sách dòng lỗi |
| DATA-06 | Unit: `transfers_in_batches`<br>Integration: `failures_roll_back_and_truncate_first_replaces` | — |
| DATA-07 | Unit: `presets_round_trip_through_json` | xác nhận Production khi import (e2e) |
| DATA-10 | Unit: `only_single_reads_are_exported`, `csv_delimiter_null_text_and_gzip`, `exports_and_cleans_up_on_failure`, `batches_match_one_shot_output` | tab Export (e2e) |
| DATA-11 | Unit: `sql_update_per_row_keyed_on_pk`<br>Integration: `keyed_sql_runs_on_postgres`, `keyed_sql_runs_on_mysql`, `sqlserver_update_and_upsert_run` | — |
| DATA-12 | Unit: `renders_html_report`, `paginates_and_embeds_font` | — |
| DATA-13 | — | tách sheet ở 1.048.576 dòng |
| DATA-20 | Integration: `postgres_to_mysql_and_back`, `sqlite_to_postgres`<br>E2E: `tables_are_copied_step_by_step` | — |
| DATA-21 | Unit: `the_preview_matches_the_run`<br>E2E: `tables_are_copied_step_by_step` | chép song song nhiều bảng |
| DATA-22 | Unit: `dependency_levels_and_cycles`, `mysql_to_postgres_tables_with_foreign_keys`, `verified_count_must_match` | bảng lỗi không chặn bảng khác |
| DATA-23 | E2E: `tables_are_copied_step_by_step` | — |
| DATA-24 | Unit: `maps_types_across_dialects`, `transfer_table_maps_types_and_drops_fks`, `mysql_to_postgres_tables_with_foreign_keys` | — |
| DATA-25 | Unit: `a_table_says_what_is_happening_to_it` | dừng giữa chừng (integration) |
| DATA-30 | Integration: `sqlite_dump_restore_roundtrip`, `postgres_dump_restore_roundtrip`, `mysql_dump_restore_roundtrip`, `sqlserver_dump_restore_roundtrip` | tab Dump chạy thật (e2e) |
| DATA-31 | Unit: `dump_ddl_moves_foreign_keys_after_the_data` | — |
| DATA-32 | Integration: `cancelled_dump_writes_nothing` | dump khi một số bảng lỗi |
| DATA-33 | Unit: `sqlite_restore_plain_and_gzip_roundtrip`<br>Integration: `postgres_restore_continue_on_error_in_transaction` | — |
| DATA-34 | E2E: `a_production_restore_needs_the_name_typed`, `a_read_only_connection_restores_nothing` | — |
| DATA-35 | Unit: `pg_dump_files`, `mysqldump_files`<br>Integration: `postgres_restores_copy_data`, `mysql_restores_delimiter_scripts`, `sqlserver_restores_go_batches` | — |
| DATA-40 | Unit: `groups_changes_and_flags_data_loss`, `selection_keeps_dependency_order_and_warns`<br>Integration: `postgres_schema_compare_roundtrip` | Apply qua giao diện (e2e) |
| DATA-41 | Unit: `detail_is_capped_but_counted`<br>Integration: `postgres_large_table_data_compare`, `postgres_to_mysql_text_key_data_compare`, `sqlite_data_compare_roundtrip` | tab Data Compare (e2e) |
| DATA-42 | Unit: `marks_changed_words`, `ignores_whitespace_on_request`, `pairs_replacements_as_changed` | — |

## Dashboard (DASH)

| Mã | Test | Còn thiếu |
|---|---|---|
| DASH-01 | Unit: `history_computes_rates_and_caps_capacity` | tự làm mới (e2e) |
| DASH-02 | Unit: `cache_hit_ratio_handles_zero_and_normal`<br>Integration: `dashboard_queries_run`, `dashboard_queries_and_scoped_lock_waits` | — |
| DASH-03 | Unit: `sql_builders_cover_all_drivers` | các tab và ô lọc (e2e) |
| DASH-04 | Unit: `blocking_tree_puts_head_blocker_first`, `generates_admin_sql_and_backup_commands`<br>Integration: `blocking_pairs_show_who_waits_for_whom`, `blocking_pairs_query_is_valid` | hộp thoại Cancel và Kill, ẩn trên read-only (e2e) |

## Trợ lý AI (AI)

| Mã | Test | Còn thiếu |
|---|---|---|
| AI-01 | Unit: `disabled_assistant_never_sends` | — |
| AI-02 | Unit: `google_gemini_request_and_stream`, `openai_request_and_stream`, `local_provider_allows_missing_key_and_builds_openai_request` | — |
| AI-03 | — | nội dung lời nhắc của từng chế độ |
| AI-04 | Unit: `prompt_carries_schema_and_dialect` | khẳng định không gửi kết quả truy vấn; tắt "Send the schema" |
| AI-05 | Unit: `production_and_key_checks` | — |
| AI-06 | Unit: `focused_context_prefers_mentioned_tables_and_their_neighbours`, `the_character_budget_limits_the_tables`, `vietnamese_questions_find_english_tables` | — |
| AI-07 | Unit: `parses_stream_split_anywhere`, `every_statement_must_be_read_only`, `invented_names_are_reported` | Stop và Retry (e2e) |
| AI-08 | — | SQL của AI không tự chạy (e2e) |
| AI-09 | Unit: `saves_and_loads_and_deletes`, `keeps_pinned_and_newest_when_full`, `titles_search_and_markdown` | — |
| AI-10 | Unit: `production_and_key_checks` | key từ biến môi trường |

## Ứng dụng (APP)

| Mã | Test | Còn thiếu |
|---|---|---|
| APP-01 | Unit: `macos_has_app_and_window_menus`, `other_platforms_put_about_and_quit_in_file_and_help`, `menus_are_well_formed`<br>E2E: `every_menu_command_has_a_handler_in_the_workspace` | — |
| APP-02 | E2E: `typing_narrows_the_list_and_enter_runs_the_top_match`, `arrow_keys_move_the_selection_and_wrap`, `view_menu_actions_do_their_job` | — |
| APP-03 | Unit: `catalog_tables_skips_unloaded_schemas`, `matches_the_label_and_the_detail` | mở bảng từ Quick Open (e2e) |
| APP-04 | Unit: `round_trip`<br>Integration: `a_new_install_is_dark_and_a_saved_theme_is_kept` | cửa sổ 800 × 500 (xem tay) |
| APP-05 | — | `--version`, `--help` |
| APP-10 | Unit: `semver_comparison` | — |
| APP-11 | — | banner cập nhật (e2e) |
| APP-12 | Unit: `only_https_urls_are_accepted`, `checksum_parsing`, `signature_verification`, `team_id_parsing` | — |
| APP-13 | Unit: `install_classification` | — |
| APP-14 | Unit: `zip_extract_and_replace_binary` | hỏi khi có transaction mở; khôi phục khi thay file thất bại |

## Lưu trữ và bảo mật (SEC)

| Mã | Test | Còn thiếu |
|---|---|---|
| SEC-01 | — | đường dẫn mặc định theo hệ điều hành |
| SEC-02 | Unit: `file_secrets_round_trip_and_persist`, `file_secrets_from_another_computer_are_set_aside_not_fatal`, `file_secrets_survive_a_lost_key_file` | — |
| SEC-03 | Unit: `password_is_not_serialized`, `debug_hides_password`, `round_trip_without_password`, `tls_is_opt_in_and_the_password_is_not_in_debug_output` | — |
| SEC-04 | Unit: `round_trip_without_password` | quyền 0600 của các file khác `connections.toml`; ghi nguyên tử |
| SEC-05 | Unit: `damaged_file_is_backed_up_not_overwritten`, `damaged_file_is_an_error_and_backed_up_not_emptied`, `missing_partial_and_damaged_files` | — |
| SEC-06 | — | không có cuộc gọi mạng nào khác (xem code) |
