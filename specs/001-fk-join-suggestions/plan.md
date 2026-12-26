# Implementation Plan: Gợi ý JOIN theo khoá ngoại

**Branch**: `001-fk-join-suggestions` | **Date**: 2026-12-26 | **Spec**: [spec.md](./spec.md)

## Summary

Thêm khoá ngoại vào `Catalog` mà bộ gợi ý đang dùng, rồi sinh "mục nối" ở hai vị trí: tên bảng sau `JOIN` và ngay sau `ON`. Toàn bộ
logic nằm trong `rowlens-sql`, module mới `complete/joins.rs`. `rowlens-app` chỉ chuyển khoá ngoại đã tải vào `Catalog` và hiển thị
mục mới. Không thêm truy vấn hay phương thức driver nào. Các quyết định và lý do: [research.md](./research.md).

## Technical Context

**Language/Version**: Rust 1.100, edition 2024

**Primary Dependencies**: không thêm; `rowlens-sql` vẫn không phụ thuộc crate nào

**Storage**: N/A

**Testing**: `cargo test`, `scripts/tdd.sh`, CSDL thật qua `scripts/test-db.sh`

**Target Platform**: macOS, Linux, Windows

**Project Type**: desktop-app (Cargo workspace)

**Performance Goals**: 10.000 bảng và 10.000 khoá ngoại: có kết quả trong 100 ms (SC-003)

**Constraints**: chạy trên luồng giao diện ở mỗi phím gõ, nên chỉ duyệt tuyến tính, không I/O

**Scale/Scope**: 1 module mới, sửa 5 file mã nguồn, 18 kịch bản chấp nhận (US1: 7, US2: 4, US3: 7)

## Constitution Check

| Nguyên tắc | Kết quả |
|---|---|
| I. Spec First | Đạt. Spec đã duyệt. Cập nhật SPEC.md (SQL-01, mục 18) nằm trong phạm vi |
| II. Test First | Đạt. Đủ ba cấp, mỗi story có e2e. Test gợi ý hiện có không đổi kết quả mong đợi |
| III. Data Safety | Không áp dụng: chỉ chèn chữ vào editor |
| IV. Logic in Libraries | Đạt. Phân tích, xếp hạng, sinh SQL và rút gọn chữ đều ở `rowlens-sql` |
| V. Real Databases | Đạt. SQL sinh ra được chạy trên PG, MySQL, SQL Server, SQLite, CockroachDB và TiDB |
| VI. Complete UI States | Đạt. Chưa tải hoặc lỗi metadata thì danh sách như cũ; cửa sổ nhỏ nhất kiểm tra tay |

Xem lại sau Phase 1: không có vi phạm, không cần Complexity Tracking.

## Project Structure

### Documentation (this feature)

```text
specs/001-fk-join-suggestions/
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── contracts/completion.md
├── quickstart.md
└── tasks.md             # do /speckit-tasks tạo
```

## Rowlens Layout

```text
crates/rowlens-sql/src/complete.rs            # Catalog.foreign_keys, ItemKind::Join, gọi joins, xếp hạng
crates/rowlens-sql/src/complete/joins.rs      # MỚI: phạm vi FROM, tìm quan hệ, alias, điều kiện; kèm unit test
crates/rowlens-sql/src/lib.rs                 # export kiểu mới
crates/rowlens-sql/tests/stress.rs            # 10.000 bảng + 10.000 khoá ngoại
crates/rowlens-drivers/tests/common/mod.rs    # check_join_suggestions dùng chung
crates/rowlens-drivers/tests/{postgres,mysql,sqlserver,sqlite,compat}.rs
crates/rowlens-app/src/metadata.rs            # đưa khoá ngoại đã tải vào Catalog
crates/rowlens-app/src/completion.rs          # hiển thị ItemKind::Join
crates/rowlens-app/src/console.rs             # nới bề rộng danh sách gợi ý
crates/rowlens-app/src/console_ui_tests.rs    # e2e
SPEC.md, README.md, CHANGELOG.md, docs/test-coverage.md
```

**Structure Decision**: `complete.rs` đã dài và đủ việc, nên phần nối tách thành module con. Thêm trường vào `Catalog` khiến các chỗ dựng
`Catalog { … }` trong test phải thêm `..Default::default()`; đó là sửa để biên dịch, không đổi kết quả mong đợi.

## Test Strategy *(mandatory)*

Unit test ở `crates/rowlens-sql/src/complete/joins.rs` trừ khi ghi khác. "Mọi CSDL" là PG, MySQL, SQL Server, SQLite, CockroachDB, TiDB.

| Behavior | Level | Test file | Databases |
|---|---|---|---|
| US1 đường chính: gõ `JOIN c`, chọn mục đầu, chạy, xem kết quả | e2e | crates/rowlens-app/src/console_ui_tests.rs | SQLite |
| US1/AC1 bảng liên quan đứng đầu, có điều kiện | unit | joins.rs | – |
| US1/AC2 chiều đi | unit + integration | joins.rs; crates/rowlens-drivers/tests/ | Mọi CSDL |
| US1/AC3 chiều đến | unit + integration | joins.rs; crates/rowlens-drivers/tests/ | Mọi CSDL |
| US1/AC4 bảng không có alias | unit | joins.rs | – |
| US1/AC5 lọc theo chữ đã gõ, mục thường vẫn còn | unit | joins.rs | – |
| US1/AC6 nhiều bảng trong câu, bảng gần con trỏ trước | unit | joins.rs | – |
| US1/AC7 không có khoá ngoại: như cũ | unit | joins.rs, test cũ của complete.rs | – |
| US2 đường chính: gõ `ON c`, chọn mục đầu, chạy | e2e | crates/rowlens-app/src/console_ui_tests.rs | SQLite |
| US2/AC1 điều kiện đứng đầu, cột vẫn còn | unit + integration | joins.rs; crates/rowlens-drivers/tests/ | Mọi CSDL |
| US2/AC2 thay phần chữ đã gõ | unit | joins.rs | – |
| US2/AC3 quan hệ với nhiều bảng | unit | joins.rs | – |
| US2/AC4 không liên quan: như cũ | unit | joins.rs | – |
| US3 đường chính: hai khoá tới một bảng, chọn mục thứ hai, chạy | e2e | crates/rowlens-app/src/console_ui_tests.rs | SQLite |
| US3/AC1 khoá nhiều cột, đúng thứ tự | unit + integration | joins.rs; crates/rowlens-drivers/tests/ | Mọi CSDL |
| US3/AC2 hai khoá tới một bảng | unit + integration | joins.rs; crates/rowlens-drivers/tests/ | Mọi CSDL |
| US3/AC3 tự tham chiếu, hai chiều | unit + integration | joins.rs; crates/rowlens-drivers/tests/ | Mọi CSDL |
| US3/AC4 alias trùng | unit | joins.rs | – |
| US3/AC5 alias là từ khoá | unit + integration | joins.rs; crates/rowlens-drivers/tests/ | Mọi CSDL |
| US3/AC6 tên cần quote | unit + integration | joins.rs; crates/rowlens-drivers/tests/ | Mọi CSDL |
| US3/AC7 bảng ở schema khác | unit + integration | joins.rs; crates/rowlens-drivers/tests/ | PG, MySQL, SQL Server (SQLite không có khoá ngoại qua schema) |
| Subquery, `UNION`, `IS DISTINCT FROM` trong `ON` | unit | joins.rs | – |
| CTE hoặc bảng dẫn xuất trùng tên bảng thật | unit | joins.rs | – |
| `CROSS JOIN`, `NATURAL JOIN`: không có mục nối | unit | joins.rs | – |
| `LEFT`, `RIGHT`, `FULL`, `INNER JOIN` | unit | joins.rs | – |
| Đã có alias, `ON`, `USING` phía sau con trỏ | unit | joins.rs | – |
| Sau dấu chấm và sau `AND`: như cũ | unit | joins.rs | – |
| Khoá ngoại chưa tải hoặc không đọc được | unit | joins.rs | – |
| Khoá ngoại trùng nhau hoặc thiếu tên cột đích | unit | joins.rs | – |
| Khoá ngoại đã tải tới được `Catalog` của console | e2e | crates/rowlens-app/src/console_ui_tests.rs | SQLite |
| FR-012 tắt tự bật, phím tắt vẫn mở được | e2e | crates/rowlens-app/src/console_ui_tests.rs | SQLite |
| Điều kiện dài được rút gọn ở giữa | unit | joins.rs | – |
| SC-003 10.000 bảng và 10.000 khoá ngoại | unit | crates/rowlens-sql/tests/stress.rs | – |
| EC11 dấu phẩy trong `FROM` | unit | joins.rs | – |
| EC12 `UPDATE … JOIN` | unit | joins.rs | – |
| EC13 danh sách gần mép phải cửa sổ | e2e | crates/rowlens-app/src/console_ui_tests.rs | SQLite |
| EC14 gợi ý tối ưu sau tên bảng | unit + integration | joins.rs; crates/rowlens-drivers/tests/ | SQL Server, MySQL, SQLite (CSDL khác không có cú pháp này) |
| EC15 dấu nháy chưa đóng | unit | joins.rs | – |
| Danh sách ở cửa sổ 800×500, giao diện sáng và tối | manual | – | SQLite |
