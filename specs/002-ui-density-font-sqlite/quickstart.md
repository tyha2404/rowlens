# Quickstart: kiểm tra tính năng

Chi tiết hành vi: [contracts/ui.md](./contracts/ui.md). Quy tắc: [data-model.md](./data-model.md).

## Tự động

```sh
cargo test -p rowlens-core product
cargo test -p rowlens-config
cargo test -p rowlens-drivers --test sqlite
cargo test -p rowlens-app ui_tests
scripts/tdd gate
```

## Bằng tay

Dùng thư mục cấu hình riêng để không đụng cài đặt thật:

```sh
ROWLENS_CONFIG_DIR=$(mktemp -d) cargo run -p rowlens-app
```

1. New Connection, chọn từng loại: ví dụ trong ô URL đổi theo loại.
2. Chọn SQLite, bấm Browse…, chọn một file có dấu cách trong tên, rồi Save & Connect: Explorer hiện các bảng.
3. Mở một bảng có trên 100 dòng. Settings → Grid density → Compact → Save: thấy nhiều dòng hơn, dòng tiêu đề như cũ.
4. Sửa một ô ở Compact: chữ trong ô nhập không bị cắt.
5. Settings → UI font → System → Save: nhãn đổi font; editor, ô dữ liệu và khối SQL trong hộp thoại xác nhận vẫn là monospace.
6. Mở lại app với cùng thư mục cấu hình: hai lựa chọn vẫn còn.
7. Lặp lại bước 2–5 ở cửa sổ 800×500 và ở theme sáng, tối.
