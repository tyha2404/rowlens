# Tasks: Gợi ý JOIN theo khoá ngoại

**Input**: Design documents from `/specs/001-fk-join-suggestions/`

**Prerequisites**: plan.md with its Test Strategy, spec.md

**Tests**: Bắt buộc, ở ba cấp. Mỗi story mở đầu bằng e2e test, giữ đỏ trong lúc các cặp test và code nhỏ hơn dựng dần story, rồi xanh ở cuối.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: làm song song được (khác file, không phụ thuộc task chưa xong)
- **Test (unit|integration|e2e):** chạy `scripts/tdd.sh red` trước và `green` sau khi có code
- **Characterize:** ghi lại hành vi đã có; đạt ngay nên không có lượt đỏ

Mỗi task cài đặt chỉ viết **ít code nhất** cho test ngay trước nó. Các test chặn trường hợp sai (subquery, `CROSS JOIN`, alias trùng…) nhờ vậy
đỏ đúng lý do khi tới lượt. Nếu một test đạt ngay, đừng ép nó đỏ: đọc lại test, rồi báo người duyệt.

`joins.rs` là `crates/rowlens-sql/src/complete/joins.rs`; unit test nằm trong `mod tests` của chính nó. Integration test dùng hàm chung trong
`crates/rowlens-drivers/tests/common/mod.rs` và chạy trên mọi CSDL ghi trong task, nên cần bật chúng trước (T001).

---

## Phase 1: Setup

- [X] T001 Bật CSDL test: `eval "$(scripts/test-db.sh up)"`, rồi `compat` và `mssql`; xác nhận `cargo test --workspace` đạt trước khi sửa gì
- [X] T002 Tạo module con rỗng `joins` cho `crates/rowlens-sql/src/complete.rs` tại `crates/rowlens-sql/src/complete/joins.rs`, kèm catalog mẫu cho test (`customers`, `orders`, `order_items`, một bảng không liên quan) và hàm `at("… |")`

---

## Phase 2: Foundational (blocks every story)

- [X] T003 Test (unit): EC10 gom các dòng driver thành khoá ngoại, khoá nhiều cột giữ thứ tự, bỏ khoá thiếu tên cột và khoá trùng, `groups_rows_into_foreign_keys` in crates/rowlens-sql/src/complete/joins.rs
- [X] T004 Thêm `ForeignKeyMeta`, `ForeignKeyColumn`, `ForeignKeyMeta::group` theo data-model.md (`ForeignKeyMeta.columns`) trong crates/rowlens-sql/src/complete/joins.rs và export ở crates/rowlens-sql/src/lib.rs (makes T003 pass)
- [X] T005 Thêm trường `foreign_keys` theo data-model.md (`Catalog.foreign_keys`) trong crates/rowlens-sql/src/complete.rs; thêm `..Default::default()` ở những chỗ dựng `Catalog` không còn biên dịch, không đổi kết quả mong đợi nào
- [X] T006 Characterize: EC6, EC7, EC8, EC9 US1/AC7, US2/AC4, khoá ngoại chưa tải, sau dấu chấm và sau `AND`: kết quả giống hệt khi `foreign_keys` rỗng, `unrelated_positions_are_unchanged` in crates/rowlens-sql/src/complete/joins.rs

**Checkpoint**: Mọi test cũ vẫn đạt, chưa có hành vi mới.

---

## Phase 3: User Story 1 - Chọn bảng liên quan sau JOIN (Priority: P1) 🎯 MVP

**Goal**: Sau `JOIN`, bảng liên quan đứng đầu; chọn một mục là có bảng, alias và `ON`.

**Independent Test**: Gõ `SELECT * FROM orders o JOIN c`, chọn mục đầu, chạy, kết quả là các dòng đã nối.

- [X] T007 [US1] Test (e2e): US1 gõ `JOIN c`, Enter ở mục đầu, chạy, kiểm tra chữ trong editor và dòng kết quả, `a_related_table_is_joined_from_the_suggestions` in crates/rowlens-app/src/console_ui_tests.rs (stays red until T024)
- [X] T008 [US1] Test (e2e): FR-012 tắt tự bật thì gõ không mở danh sách, `ShowCompletions` vẫn mở và có mục nối, `joins_are_suggested_on_request_when_auto_is_off` in crates/rowlens-app/src/console_ui_tests.rs (stays red until T024)
- [X] T009 [US1] Test (integration): US1/AC2, US1/AC3 câu lệnh tạo từ gợi ý ở cả hai chiều chạy được và trả đúng dòng trên PostgreSQL, MySQL, SQL Server, SQLite, CockroachDB và TiDB, `join_suggestions_run` in crates/rowlens-drivers/tests/{postgres,mysql,sqlserver,sqlite,compat}.rs (stays red until T014)
- [X] T010 [US1] Test (unit): SC-003 10.000 bảng và 10.000 khoá ngoại vẫn có mục nối trong giới hạn (100 ms ở release, nới cho bản debug), `joins_with_ten_thousand_foreign_keys` in crates/rowlens-sql/tests/stress.rs (stays red until T012)
- [X] T011 [US1] Test (unit): EC4 US1/AC2, US1/AC4 khoá chiều đi sau `JOIN`, `INNER`, `LEFT`, `RIGHT` và `FULL JOIN`; gọi bảng đã có bằng alias, hoặc bằng tên khi không có alias, `join_inserts_table_alias_and_condition` in crates/rowlens-sql/src/complete/joins.rs
- [X] T012 [US1] Sinh mục `ItemKind::Join` cho khoá chiều đi, với các trường theo data-model.md (`Item.label`, `Item.detail`, `Item.insert`), trong crates/rowlens-sql/src/complete/joins.rs, gọi từ crates/rowlens-sql/src/complete.rs (makes T010, T011 pass)
- [X] T013 [US1] Test (unit): US1/AC3 khoá chiều đến, `join_follows_incoming_keys` in crates/rowlens-sql/src/complete/joins.rs
- [X] T014 [US1] Thêm chiều đến trong crates/rowlens-sql/src/complete/joins.rs (makes T009, T013 pass)
- [X] T015 [US1] Test (unit): US1/AC1, US1/AC5 mục nối đứng trước mọi mục cùng mức khớp, kể cả tên ngắn hơn; bảng thường vẫn còn; `replace` phủ phần đã gõ, `related_tables_come_first` in crates/rowlens-sql/src/complete/joins.rs
- [X] T016 [US1] Xếp hạng `ItemKind::Join` trong `rank` của crates/rowlens-sql/src/complete.rs (makes T015 pass)
- [X] T017 [US1] Test (unit): US1/AC6 quan hệ với mọi bảng đứng trước con trỏ, bảng gần nhất trước rồi tới tên bảng, `nearest_table_comes_first` in crates/rowlens-sql/src/complete/joins.rs
- [X] T018 [US1] Giữ thứ tự đó qua `rank` trong crates/rowlens-sql/src/complete.rs và crates/rowlens-sql/src/complete/joins.rs (makes T017 pass)
- [X] T019 [US1] Test (unit): EC1, EC2 chỉ dùng bảng cùng mệnh đề `FROM` và trước con trỏ: subquery trong và ngoài, `UNION`, `IS DISTINCT FROM`, bảng dẫn xuất, CTE trùng tên bảng thật, `only_tables_in_scope_are_joined` in crates/rowlens-sql/src/complete/joins.rs
- [X] T020 [US1] Viết `FromScope` theo research.md mục 3 trong crates/rowlens-sql/src/complete/joins.rs (makes T019 pass)
- [X] T021 [US1] Test (unit): EC3, EC5 không có mục nối sau `CROSS JOIN`, `NATURAL [LEFT] JOIN`, hoặc khi alias, `AS`, `ON`, `USING` đã nằm sau con trỏ, `no_join_where_on_does_not_fit` in crates/rowlens-sql/src/complete/joins.rs
- [X] T022 [US1] Chặn các trường hợp đó trong crates/rowlens-sql/src/complete/joins.rs (makes T021 pass)
- [X] T023 [US1] Đưa khoá ngoại đã tải vào `Catalog` khi tải xong schema, thay các khoá cũ của schema đó và xoá khi tải lại, trong crates/rowlens-app/src/metadata.rs
- [X] T024 [US1] Hiển thị `ItemKind::Join` trong crates/rowlens-app/src/completion.rs (makes T007, T008 pass)

**Checkpoint**: US1 dùng được một mình; mọi test của nó xanh.

---

## Phase 4: User Story 2 - Gợi ý điều kiện sau ON (Priority: P2)

**Goal**: Sau `ON`, điều kiện nối hoàn chỉnh đứng đầu, các cột vẫn nằm bên dưới.

**Independent Test**: Gõ `SELECT * FROM orders o JOIN customers c ON c`, chọn mục đầu, chạy, kết quả đúng.

- [X] T025 [US2] Test (e2e): US2 gõ `ON c`, Enter ở mục đầu, chạy, kiểm tra editor và kết quả, `a_join_condition_is_completed_after_on` in crates/rowlens-app/src/console_ui_tests.rs (stays red until T028)
- [X] T026 [US2] Test (integration): US2/AC1 điều kiện sau `ON` chạy được trên PostgreSQL, MySQL, SQL Server, SQLite, CockroachDB và TiDB, `join_conditions_run` in crates/rowlens-drivers/tests/{postgres,mysql,sqlserver,sqlite,compat}.rs (stays red until T028)
- [X] T027 [US2] Test (unit): US2/AC1, US2/AC2 điều kiện đứng đầu, thay phần đã gõ, cột vẫn còn, `on_offers_the_whole_condition` in crates/rowlens-sql/src/complete/joins.rs
- [X] T028 [US2] Nhận ra vị trí ngay sau `ON` và sinh điều kiện với bảng liền trước trong crates/rowlens-sql/src/complete/joins.rs, crates/rowlens-sql/src/complete.rs (makes T025, T026, T027 pass)
- [X] T029 [US2] Test (unit): US2/AC3 một mục cho mỗi quan hệ với các bảng trước, gần nhất trước, `on_covers_every_earlier_table` in crates/rowlens-sql/src/complete/joins.rs
- [X] T030 [US2] Xét mọi bảng trước đó trong crates/rowlens-sql/src/complete/joins.rs (makes T029 pass)
- [X] T031 [US2] Test (unit): `JOIN (SELECT …) x ON` không lấy nhầm bảng trước đó làm bảng vừa nối, `on_after_a_derived_table_offers_nothing` in crates/rowlens-sql/src/complete/joins.rs
- [X] T032 [US2] Xác định đúng bảng của phép nối cuối trong crates/rowlens-sql/src/complete/joins.rs (makes T031 pass)

**Checkpoint**: US1 và US2 đều xanh.

---

## Phase 5: User Story 3 - Đúng với các schema phức tạp (Priority: P3)

**Goal**: SQL tạo ra chạy đúng với mọi dạng khoá ngoại và tên.

**Independent Test**: Trên schema có đủ các dạng khoá, chọn từng gợi ý và chạy, không câu nào lỗi.

- [X] T033 [US3] Test (e2e): US3 `orders` có hai khoá tới `addresses`, đã nối một lần; gõ `JOIN a`, chọn mục thứ hai, chạy ra đúng dòng với alias `a2`, `a_second_key_to_the_same_table_is_joined` in crates/rowlens-app/src/console_ui_tests.rs (stays red until T036)
- [X] T034 [US3] Test (integration): US3/AC1, US3/AC2, US3/AC3, US3/AC5, US3/AC6 mọi gợi ý trên schema có khoá hai cột, hai khoá tới một bảng, tự tham chiếu, bảng `order_notes`, tên có chữ hoa, dấu cách và từ khoá đều chạy đúng trên PostgreSQL, MySQL, SQL Server, SQLite, CockroachDB và TiDB, `join_suggestions_run_on_a_complex_schema` in crates/rowlens-drivers/tests/{postgres,mysql,sqlserver,sqlite,compat}.rs (stays red until T042)
- [X] T035 [US3] Test (unit): US3/AC4 alias trùng với alias, tên bảng, CTE hoặc bảng dẫn xuất trong câu thì thêm số nhỏ nhất còn trống, `a_taken_alias_gets_a_number` in crates/rowlens-sql/src/complete/joins.rs
- [X] T036 [US3] Sinh alias không trùng theo research.md mục 5 trong crates/rowlens-sql/src/complete/joins.rs (makes T033, T035 pass)
- [X] T037 [US3] Test (unit): US3/AC5 alias là từ khoá (`order_notes`), tên kiểu `OrderItems`, tên không có chữ ASCII, `aliases_are_never_keywords` in crates/rowlens-sql/src/complete/joins.rs
- [X] T038 [US3] Tránh từ khoá và tách từ trong crates/rowlens-sql/src/complete/joins.rs (makes T037 pass)
- [X] T039 [US3] Test (unit): US3/AC1, US3/AC2, US3/AC3 đủ các cặp cột nối bằng `AND`, một mục cho mỗi khoá tới cùng một bảng, hai chiều của bảng tự tham chiếu ở cả `JOIN` và `ON`, `composite_multiple_and_self_keys` in crates/rowlens-sql/src/complete/joins.rs
- [X] T040 [US3] Xử lý phần còn thiếu của các khoá đó, theo data-model.md (`ForeignKeyMeta.columns`), trong crates/rowlens-sql/src/complete/joins.rs (makes T039 pass)
- [X] T041 [US3] Test (unit): US3/AC6 quote tên bảng và cột theo từng dialect, `names_are_quoted` in crates/rowlens-sql/src/complete/joins.rs
- [X] T042 [US3] Quote tên trong crates/rowlens-sql/src/complete/joins.rs (makes T034, T041 pass)
- [X] T043 [US3] Test (integration): US3/AC7 khoá ngoại sang schema khác chạy được trên PostgreSQL, MySQL và SQL Server, `join_suggestions_cross_schemas` in crates/rowlens-drivers/tests/{postgres,mysql,sqlserver}.rs (stays red until T045)
- [X] T044 [US3] Test (unit): US3/AC7 kèm schema khi khác schema mặc định của console, hoặc khi CTE trùng tên bảng, `other_schemas_are_qualified` in crates/rowlens-sql/src/complete/joins.rs
- [X] T045 [US3] Kèm schema theo research.md mục 6 trong crates/rowlens-sql/src/complete/joins.rs (makes T043, T044 pass)
- [X] T046 [US3] Test (unit): tên khác hoa thường khớp trên MySQL và SQLite, không khớp trên PostgreSQL, `names_match_by_dialect` in crates/rowlens-sql/src/complete/joins.rs
- [X] T047 [US3] So khớp tên theo research.md mục 4 trong crates/rowlens-sql/src/complete/joins.rs (makes T046 pass)
- [X] T048 [US3] Test (unit): điều kiện dài được rút ở giữa khi hiển thị, `insert` vẫn đầy đủ, `long_conditions_are_shortened_in_the_middle` in crates/rowlens-sql/src/complete/joins.rs
- [X] T049 [US3] Rút gọn theo data-model.md (`Item.label`, `Item.detail`) trong crates/rowlens-sql/src/complete/joins.rs và nới danh sách lên 480 px trong crates/rowlens-app/src/console.rs (makes T048 pass)

**Checkpoint**: Cả ba story xanh trên mọi CSDL.

---

## Phase 6: Finish

- [X] T050 [P] Cập nhật SPEC.md: thêm gợi ý nối vào SQL-01, bỏ "gợi ý điều kiện JOIN" khỏi mục 18
- [X] T051 [P] Cập nhật README.md (mục Write SQL) và CHANGELOG.md
- [X] T052 [P] Cập nhật dòng SQL-01 trong docs/test-coverage.md, rồi chạy `scripts/spec-coverage.py`
- [X] T053 Đo SC-003 ở bản release: `cargo test --release -p rowlens-sql --test stress`
- [X] T054 Xem trong ứng dụng đang chạy theo specs/001-fk-join-suggestions/quickstart.md: danh sách ở cửa sổ 800×500, giao diện sáng và tối
- [X] T055 Chạy `scripts/tdd.sh gate` và sửa những gì nó báo
- [X] T056 Test (e2e): EC13 FR hiển thị, tìm ra ở T054: gần mép phải của cửa sổ 800×500, danh sách dịch sang trái chứ không bị cắt, `suggestions_keep_their_width_near_the_window_edge` in crates/rowlens-app/src/console_ui_tests.rs
- [X] T057 Giữ popup trong cửa sổ trong vendor/gpui-component/src/input/popovers/{caret_anchored,completion_menu}.rs (makes T056 pass)

---

## Dependencies & Execution Order

- Setup → Foundational → US1 → US2 → US3 → Finish.
- US2 dùng `FromScope` của US1 (T020) và phần nối dây trong app (T023, T024). US3 mở rộng code của cả hai.
- Trong một story: e2e, integration, rồi từng cặp unit test và code theo thứ tự. Hầu hết cùng sửa `joins.rs` nên không chạy song song.

## Parallel Opportunities

- T050, T051, T052 khác file, làm cùng lúc được.
- Trong US1, T023 (app) độc lập với T013 đến T022 (thư viện) khi T005 đã xong.

## Implementation Strategy

- **MVP**: hết Phase 3 là có gợi ý sau `JOIN` cho schema thường gặp. Không phát hành riêng bản này: alias trùng và tên cần quote chỉ đúng từ US3.
- Sau mỗi story chạy lại toàn bộ test của `rowlens-sql` và `console_ui_tests`.

## Phase 7: Convergence

- [X] T058 Test (unit): EC11 sau dấu phẩy trong `FROM orders o, cats c`, `JOIN` và `ON` chỉ gợi ý nối với các bảng đứng sau dấu phẩy cuối, `a_comma_starts_a_new_join_scope` in crates/rowlens-sql/src/complete/joins.rs per US3, SC-002 (contradicts)
- [X] T059 Chỉ lấy các bảng sau dấu phẩy cuối cùng độ sâu ngoặc khi tìm bảng để nối trong crates/rowlens-sql/src/complete/joins.rs; alias vẫn tránh trùng với mọi bảng trong câu (makes T058 pass) per US3, SC-002 (contradicts)
- [X] T060 Characterize: EC2 bảng dẫn xuất mang tên một bảng thật (`FROM (SELECT 1 AS id) orders JOIN`, có và không có `AS`) không tạo ra gợi ý nối, in crates/rowlens-sql/src/complete/joins.rs per Edge Cases (partial)
- [X] T061 Characterize: EC12 `UPDATE orders o JOIN` của MySQL có gợi ý nối, còn `UPDATE … FROM cats c JOIN` không nối vào bảng được sửa, in crates/rowlens-sql/src/complete/joins.rs per plan: research.md phạm vi FROM (partial)
- [X] T062 Characterize: thời gian gợi ý sau `ON`, và khi 10.000 khoá cùng trỏ tới một bảng, nằm trong 100 ms, in crates/rowlens-sql/tests/stress.rs per SC-003 (partial)
- [X] T063 Chạy `scripts/tdd.sh gate`

## Phase 8: Convergence

- [X] T064 [US3] Test (integration): EC14 sau `WITH (NOLOCK)`, `USE INDEX`, `INDEXED BY` câu lệnh tạo từ gợi ý chạy được trên SQL Server, MySQL và SQLite, `join_suggestions_after_table_hints` in crates/rowlens-drivers/tests/{sqlserver,mysql,sqlite}.rs per EC14 (contradicts)
- [X] T065 [US3] Test (unit): EC14 từ khoá của gợi ý tối ưu không phải alias, `table_hints_are_not_aliases` in crates/rowlens-sql/src/complete/joins.rs per EC14 (contradicts)
- [X] T066 [US3] Nhận ra gợi ý tối ưu trong `table_refs` của crates/rowlens-sql/src/complete.rs (makes T064, T065 pass)
- [X] T067 [US3] Test (unit): EC15 không có mục nối khi tên đang gõ nằm trong dấu nháy chưa đóng, `no_join_inside_an_open_quote` in crates/rowlens-sql/src/complete/joins.rs per EC15 (contradicts)
- [X] T068 [US3] Bỏ mục nối ở đó trong crates/rowlens-sql/src/complete.rs (makes T067 pass)
- [X] T069 Chạy `scripts/tdd gate`
