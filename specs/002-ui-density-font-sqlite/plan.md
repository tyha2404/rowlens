# Implementation Plan: Mật độ lưới, chọn file SQLite và font giao diện

**Branch**: `002-ui-density-font-sqlite` | **Date**: 2026-12-27 | **Spec**: [spec.md](./spec.md)

## Summary

Thêm hai cài đặt giao diện (`grid_density`, `ui_font_family`) vào `rowlens-config`, ví dụ URL cho từng loại database vào
`rowlens-core`, và nút Browse… vào form kết nối. Quy tắc (chiều cao dòng, chọn font, ví dụ URL) nằm ở crate thư viện;
`rowlens-app` chỉ vẽ và nối dây. Không thêm dependency, không sửa driver. Các quyết định và lý do: [research.md](./research.md).

## Technical Context

**Language/Version**: Rust 1.100, edition 2024

**Primary Dependencies**: không thêm; GPUI qua `gpui-kit`, `gpui-component` trong `vendor/`

**Storage**: `settings.toml` (thêm hai trường)

**Testing**: `cargo test` qua `scripts/tdd`, suite `rust`

**Target Platform**: macOS, Linux, Windows

**Project Type**: desktop-app (Cargo workspace)

**Performance Goals**: cuộn lưới Compact mượt như Comfortable; mở Settings không chờ đọc danh sách font

**Constraints**: mặc định không đổi giao diện hiện nay; không chặn luồng giao diện

**Scale/Scope**: 3 crate, 13 kịch bản chấp nhận (US1: 5, US2: 4, US3: 4) và 4 trường hợp biên

## Constitution Check

| Nguyên tắc | Kết quả |
|---|---|
| I. Spec First | Đạt. Spec đã duyệt. SPEC.md được cập nhật trong phạm vi |
| II. Test First | Đạt. Đủ ba cấp, mỗi story có e2e. Phần chỉ nhìn được bằng mắt có kiểm tra tay |
| III. Data Safety | Không áp dụng: không ghi vào database |
| IV. Logic in Libraries | Đạt. Quy tắc ở `rowlens-config` và `rowlens-core` |
| V. Real Databases | Đạt. File SQLite có đường dẫn đặc biệt được mở thật |
| VI. Complete UI States | Đạt. Browse… bị khoá khi hộp thoại mở, có báo lỗi, giữ đủ ở 800×500 |

Xem lại sau Phase 1: không có vi phạm, không cần Complexity Tracking.

## Project Structure

### Documentation (this feature)

```text
specs/002-ui-density-font-sqlite/
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── contracts/ui.md
├── quickstart.md
├── checklists/requirements.md
└── tasks.md             # do /speckit-tasks tạo
```

## Rowlens Layout

```text
crates/rowlens-core/src/product.rs               # Product::example_url
crates/rowlens-config/src/settings.rs            # GridDensity, row_height, ui_font_family, resolve_ui_font
crates/rowlens-config/tests/settings_file.rs     # MỚI: file cài đặt thật trên đĩa, gồm file bản cũ
crates/rowlens-drivers/tests/sqlite.rs           # mở file có đường dẫn đặc biệt
crates/rowlens-app/src/connection_manager.rs     # nút Browse…, ví dụ URL
crates/rowlens-app/src/settings.rs               # hai mục mới, áp dụng font
crates/rowlens-app/src/results.rs                # chiều cao dòng, font của ô dữ liệu
crates/rowlens-app/src/main.rs                   # khai báo module test
crates/rowlens-app/src/connection_ui_tests.rs    # MỚI: e2e của form kết nối
crates/rowlens-app/src/settings_ui_tests.rs      # MỚI: e2e của Settings
crates/rowlens-app/src/console_ui_tests.rs       # e2e của lưới
SPEC.md, README.md, CHANGELOG.md, docs/test-coverage.md
```

**Structure Decision**: Không thêm crate. Hai file e2e mới vì form kết nối và Settings chưa có file `*_ui_tests.rs`.

## Test Strategy *(mandatory)*

| Behavior | Level | Suite | Test file | Needs |
|---|---|---|---|---|
| US1 đường chính: Browse…, chọn file, kết nối được | e2e | @rust | crates/rowlens-app/src/connection_ui_tests.rs | SQLite |
| US1/AC1 đường dẫn đầy đủ vào ô File | e2e | @rust | crates/rowlens-app/src/connection_ui_tests.rs | – |
| US1/AC2 huỷ hộp thoại giữ nguyên ô File | e2e | @rust | crates/rowlens-app/src/connection_ui_tests.rs | – |
| US1/AC3 loại khác không có Browse… | e2e | @rust | crates/rowlens-app/src/connection_ui_tests.rs | – |
| US1/AC4 mỗi loại có ví dụ URL đọc được và đúng loại | unit | @rust | crates/rowlens-core/src/product.rs | – |
| US1/AC4 đổi loại thì ví dụ trong ô URL đổi theo | e2e | @rust | crates/rowlens-app/src/connection_ui_tests.rs | – |
| US1/AC5 chữ đã gõ trong ô URL không đổi | e2e | @rust | crates/rowlens-app/src/connection_ui_tests.rs | – |
| Nút Browse… bị khoá khi hộp thoại đang mở | e2e | @rust | crates/rowlens-app/src/connection_ui_tests.rs | – |
| Hộp thoại không mở được thì có thông báo (cửa sổ test không giả lập được lỗi này) | unit | @rust | crates/rowlens-app/src/connection_manager.rs | – |
| BUG-settings-save: ghi file hỏng thì Settings báo lỗi | e2e | @rust | crates/rowlens-app/src/settings_ui_tests.rs | – |
| Browse… nằm trong form ở cửa sổ 800×500 | e2e | @rust | crates/rowlens-app/src/connection_ui_tests.rs | – |
| US2 đường chính: chọn Compact trong Settings, dòng thấp hơn | e2e | @rust | crates/rowlens-app/src/settings_ui_tests.rs | SQLite |
| US2/AC1 mặc định là 32 px | unit + e2e | @rust | crates/rowlens-config/src/settings.rs; crates/rowlens-app/src/console_ui_tests.rs | SQLite |
| US2/AC2 đổi mật độ giữ vùng chọn và thay đổi chờ lưu | e2e | @rust | crates/rowlens-app/src/console_ui_tests.rs | SQLite |
| US2/AC3 mật độ được lưu trên đĩa | integration | @rust | crates/rowlens-config/tests/settings_file.rs | – |
| US2/AC4 ô nhập nằm gọn trong dòng Compact | e2e | @rust | crates/rowlens-app/src/console_ui_tests.rs | SQLite |
| US3 đường chính: chọn System, giao diện đổi font, editor giữ nguyên | e2e | @rust | crates/rowlens-app/src/settings_ui_tests.rs | – |
| US3/AC1 mặc định cùng font với editor | unit | @rust | crates/rowlens-config/src/settings.rs | – |
| US3/AC2 System áp dụng khi lưu | e2e | @rust | crates/rowlens-app/src/settings_ui_tests.rs | – |
| US3/AC3 font của editor không đổi | e2e | @rust | crates/rowlens-app/src/settings_ui_tests.rs | – |
| US3/AC3 ô dữ liệu và khối SQL nhìn đúng font | manual | – | – | SQLite |
| US3/AC4 font được lưu trên đĩa | integration | @rust | crates/rowlens-config/tests/settings_file.rs | – |
| EC1 đường dẫn có dấu cách, dấu tiếng Việt, `%`, `#`, `?` | integration | @rust | crates/rowlens-drivers/tests/sqlite.rs | SQLite |
| EC2 cỡ chữ lớn: dòng Compact cao thêm | unit | @rust | crates/rowlens-config/src/settings.rs | – |
| EC3 font đã lưu không còn trên máy | unit | @rust | crates/rowlens-config/src/settings.rs | – |
| EC4 file cài đặt bản cũ | integration | @rust | crates/rowlens-config/tests/settings_file.rs | – |
| Hộp thoại chọn file thật, giao diện sáng và tối, 800×500 | manual | – | – | macOS |
