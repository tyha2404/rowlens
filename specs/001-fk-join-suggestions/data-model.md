# Data Model: Gợi ý JOIN theo khoá ngoại

Chỉ nằm trong bộ nhớ; không có gì được lưu.

## ForeignKeyMeta (mới, `rowlens-sql`)

| Trường | Ý nghĩa |
|---|---|
| `name` | Tên ràng buộc |
| `schema`, `table` | Bảng nguồn, nơi khai báo khoá |
| `target_schema`, `target_table` | Bảng đích |
| `columns` | Các cặp (cột nguồn, cột đích), đúng thứ tự khai báo |

- `columns` rỗng hoặc có tên cột rỗng thì khoá bị bỏ qua. SQLite có thể trả tên rỗng khi bảng đích không tồn tại.
- Hai khoá có cùng nguồn, đích và các cặp cột là trùng nhau, dù khác tên.

## Catalog (sửa)

Thêm `foreign_keys: Vec<ForeignKeyMeta>`: khoá của các schema **đã tải**. Rỗng khi chưa tải hoặc đọc lỗi. Tải lại metadata thì xoá; tải xong
một schema thì thay các khoá của schema đó.

## Item (sửa)

`ItemKind` thêm `Join`. Các trường không đổi:

| Vị trí | `label` | `detail` | `insert` |
|---|---|---|---|
| Sau `JOIN` | tên bảng | `ON <điều kiện>` | `<bảng> <alias> ON <điều kiện>` |
| Sau `ON` | điều kiện | `foreign key` | điều kiện |

## Quan hệ dùng khi tính (nội bộ)

`FromScope`: các bảng của mệnh đề `FROM` chứa con trỏ, theo thứ tự, và kiểu của phép nối cuối (nhận `ON` hay không). Mỗi bảng gồm tên thật
trong catalog và tên dùng để gọi nó (alias hoặc tên).
