# Tasks: Mật độ lưới, chọn file SQLite và font giao diện

**Input**: Design documents from `/specs/002-ui-density-font-sqlite/`

**Prerequisites**: plan.md with its Test Strategy, spec.md

**Tests**: Bắt buộc, ở ba cấp. Mỗi story mở đầu bằng e2e test, giữ đỏ tới khi các cặp test và code nhỏ hơn dựng xong story.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: làm song song được (khác file, không phụ thuộc task chưa xong)
- **Test (unit|integration|e2e):** chạy `scripts/tdd red` trước và `green` sau khi có code
- **Characterize:** ghi lại hành vi đã có; đạt ngay nên không có lượt đỏ

Mọi test chỉ cần SQLite, không cần database server.

---

## Phase 1: Setup

- [X] T001 Khai báo hai module test và cửa sổ test cho form kết nối và Settings trong crates/rowlens-app/src/connection_manager.rs, crates/rowlens-app/src/settings.rs, crates/rowlens-app/src/connection_ui_tests.rs, crates/rowlens-app/src/settings_ui_tests.rs

---

## Phase 2: Foundational (blocks every story)

- [X] T002 Sửa lỗi có sẵn `BUG-settings-save`: Settings báo lỗi khi không ghi được file, thay vì hiện "Saved"; ghi đỏ và xanh với id đó, `a_failed_save_is_reported` in crates/rowlens-app/src/settings_ui_tests.rs, sửa trong crates/rowlens-app/src/settings.rs

---

## Phase 3: User Story 1 - Chọn file SQLite thay vì gõ đường dẫn (Priority: P1) 🎯 MVP

**Goal**: Kết nối được file SQLite có sẵn mà không gõ; ô URL có ví dụ đúng loại.

**Independent Test**: Chọn SQLite, bấm Browse…, chọn file, bấm Save & Connect.

- [X] T003 [US1] Test (e2e): US1, US1/AC1 chọn loại SQLite, bấm Browse…, chọn file, Save & Connect; ô File có đường dẫn đầy đủ và form yêu cầu kết nối đúng file, `a_picked_sqlite_file_connects` in crates/rowlens-app/src/connection_ui_tests.rs (stays red until T011)
- [X] T004 [P] [US1] Test (unit): US1/AC4 mỗi loại trong `Product::ALL` có ví dụ mà `ConnectionConfig::from_url` đọc ra đúng loại, `example_urls_name_their_product` in crates/rowlens-core/src/product.rs
- [X] T005 [US1] Thêm `Product::example_url` theo mục "Ví dụ URL" của data-model.md trong crates/rowlens-core/src/product.rs (makes T004 pass)
- [X] T006 [US1] Test (e2e): US1/AC4, US1/AC5 đổi loại thì chữ gợi ý của ô URL đổi, chữ đã gõ giữ nguyên, `the_url_example_follows_the_type` in crates/rowlens-app/src/connection_ui_tests.rs
- [X] T007 [US1] Đặt ví dụ URL trong `update_placeholders` của crates/rowlens-app/src/connection_manager.rs (makes T006 pass)
- [X] T008 [US1] Test (e2e): US1/AC3 chỉ SQLite có Browse…, và nút nằm trọn trong cửa sổ 800×500, `only_sqlite_has_a_browse_button` in crates/rowlens-app/src/connection_ui_tests.rs
- [X] T009 [US1] Thêm nút Browse… cạnh ô File theo contracts/ui.md trong crates/rowlens-app/src/connection_manager.rs (makes T008 pass)
- [X] T010 [US1] Test (e2e): US1/AC2 huỷ hộp thoại giữ nguyên ô File; nút bị khoá khi hộp thoại đang mở và mở lại được sau đó, `a_cancelled_file_dialog_changes_nothing` in crates/rowlens-app/src/connection_ui_tests.rs
- [X] T011 [US1] Mở hộp thoại, điền đường dẫn, khoá nút khi đang mở trong crates/rowlens-app/src/connection_manager.rs (makes T003, T010 pass)
- [X] T012 [US1] Test (unit): hộp thoại không mở được cho ra câu báo lỗi của contracts/ui.md, khác với huỷ, `a_failed_file_dialog_is_not_a_cancel` in crates/rowlens-app/src/connection_manager.rs
- [X] T013 [US1] Hiện câu báo lỗi, lỗi gốc vào log, trong crates/rowlens-app/src/connection_manager.rs (makes T012 pass)
- [X] T014 [US1] Characterize: EC1 file SQLite có dấu cách, dấu tiếng Việt, `%`, `#`, `?` trong đường dẫn được mở đúng file, `special_characters_in_the_path` in crates/rowlens-drivers/tests/sqlite.rs
- [X] T035 [US1] Test (e2e): FR-003 gõ `~/…` vào ô File thì form kết nối tới file trong thư mục nhà, `a_typed_home_path_is_the_home_folder` in crates/rowlens-app/src/connection_ui_tests.rs (tìm thấy khi phân tích: SQLite không hiểu `~`)
- [X] T036 [US1] Đổi `~/` thành thư mục nhà khi đọc form SQLite trong crates/rowlens-app/src/connection_manager.rs (makes T035 pass)

**Checkpoint**: US1 dùng được một mình; mọi test của nó xanh.

---

## Phase 4: User Story 2 - Xem nhiều dòng hơn trong lưới (Priority: P2)

**Goal**: Compact cho dòng 24 px; mặc định không đổi.

**Independent Test**: Đổi Grid density sang Compact, bấm Save, dòng của bảng đang mở thấp đi.

- [X] T015 [US2] Test (e2e): US2 chọn Compact trong Settings rồi Save thì cài đặt có hiệu lực và nằm trong file, `compact_is_chosen_in_settings` in crates/rowlens-app/src/settings_ui_tests.rs (stays red until T020)
- [X] T016 [P] [US2] Test (unit): US2/AC1, EC2 Comfortable luôn 32 px; Compact 24 px, cao thêm khi cỡ chữ lớn, `row_height_follows_density_and_font_size` in crates/rowlens-config/src/settings.rs
- [X] T017 [US2] Thêm `GridDensity::row_height` theo mục "Chiều cao dòng" của data-model.md trong crates/rowlens-config/src/settings.rs (makes T016 pass)
- [X] T018 [P] [US2] Test (integration): US2/AC3, EC4 mật độ còn sau khi ghi và đọc file thật; file bản cũ mở với Comfortable và giữ các mục khác, `density_survives_a_restart` in crates/rowlens-config/tests/settings_file.rs
- [X] T019 [US2] Lưu `Appearance.grid_density` theo data-model.md (`Appearance.grid_density`) trong crates/rowlens-config/src/settings.rs (makes T018 pass)
- [X] T020 [US2] Thêm mục Grid density theo contracts/ui.md trong crates/rowlens-app/src/settings.rs (makes T015 pass)
- [X] T021 [US2] Test (e2e): US2/AC1, US2/AC2 dòng 32 px lúc đầu, 24 px sau khi đổi; thay đổi chờ lưu và dòng dữ liệu vẫn còn, câu lệnh không chạy lại, `density_changes_an_open_grid` in crates/rowlens-app/src/console_ui_tests.rs
- [X] T022 [US2] Truyền chiều cao dòng vào lưới trong crates/rowlens-app/src/results.rs (makes T021 pass)
- [X] T023 [US2] Test (e2e): US2/AC4 ô nhập nằm trọn trong dòng Compact và sửa được, `a_compact_cell_is_edited` in crates/rowlens-app/src/console_ui_tests.rs
- [X] T024 [US2] Dùng ô nhập `.xsmall()` ở Compact trong crates/rowlens-app/src/results.rs; ghi ngoại lệ vào CLAUDE.md (makes T023 pass)

**Checkpoint**: US1 và US2 đều xanh.

---

## Phase 5: User Story 3 - Font riêng cho giao diện (Priority: P3)

**Goal**: Chọn được font giao diện; SQL và dữ liệu giữ font editor.

**Independent Test**: Chọn System, bấm Save: font giao diện đổi, font editor không.

- [X] T025 [US3] Test (e2e): US3, US3/AC2, US3/AC3 chọn System rồi Save: font giao diện đổi, font editor giữ nguyên; danh sách có font trên máy, `the_ui_font_is_chosen_apart` in crates/rowlens-app/src/settings_ui_tests.rs (stays red until T030)
- [X] T026 [P] [US3] Test (unit): US3/AC1, EC3 rỗng là font editor, `system` là font hệ thống, tên có trên máy là font đó, tên không còn là font editor, `the_ui_font_is_resolved` in crates/rowlens-config/src/settings.rs
- [X] T027 [US3] Thêm `resolve_ui_font` theo mục "Font đang dùng" của data-model.md trong crates/rowlens-config/src/settings.rs (makes T026 pass)
- [X] T028 [P] [US3] Test (integration): US3/AC4, EC4 font giao diện còn sau khi ghi và đọc file thật; file bản cũ cho giá trị rỗng, `ui_font_survives_a_restart` in crates/rowlens-config/tests/settings_file.rs
- [X] T029 [US3] Lưu `Appearance.ui_font_family` theo data-model.md (`Appearance.ui_font_family`) trong crates/rowlens-config/src/settings.rs (makes T028 pass)
- [X] T030 [US3] Thêm mục UI font, đổi nhãn Editor font, đọc danh sách font ở luồng nền, áp dụng font trong crates/rowlens-app/src/settings.rs (makes T025 pass)
- [X] T031 [US3] Đặt font editor cho ô dữ liệu và các chỗ hiện SQL đang dùng font chung, trong crates/rowlens-app/src/results.rs và các view khác tìm thấy khi rà (kiểm tra tay ở T033)

**Checkpoint**: Mọi story xanh.

---

## Phase 6: Finish

- [X] T032 Cập nhật SPEC.md (CONN-01, CONN-04, GRID-22, bảng cài đặt), README.md, CHANGELOG.md và docs/test-coverage.md
- [ ] T033 Kiểm tra trong app đang chạy theo specs/002-ui-density-font-sqlite/quickstart.md: hộp thoại thật, font ô dữ liệu và khối SQL, theme sáng và tối, cửa sổ 800×500
- [X] T034 Chạy `scripts/tdd gate` và sửa những gì nó báo

---

## Dependencies & Execution Order

- Setup, Foundational, rồi US1, US2, US3, rồi Finish. Ba story không phụ thuộc nhau.
- Trong một story: e2e test, từng cặp một, rồi phần nối. T004, T016, T018, T026 và T028 ở crate khác với phần giao diện.

## Implementation Strategy

US1 là MVP và phát hành riêng được. US2 và US3 thêm sau, mỗi story giữ mặc định hiện nay.

---

## Phase 7: Convergence

- [X] T037 [US3] Characterize: EC3 lưu một cài đặt khác khi font đã chọn không còn trên máy: tên font vẫn nằm trong file, giao diện dùng font editor, `a_missing_ui_font_is_kept` in crates/rowlens-app/src/settings_ui_tests.rs
