# Công nghệ và thư viện

### DV-TECH-1 · Đúng phiên bản Rust, edition và gpui-kit  `bắt buộc` `kiểm tra bằng máy`
Dùng đúng kênh Rust `1.100` trong `rust-toolchain.toml`, `edition = "2024"`, và `gpui-kit` cùng dòng `0.12.x` như app mẫu. **Vì sao**: lệch bản gây lỗi biên dịch macro và API không tương thích giữa các crate. **Xem**: `rust-toolchain.toml`, `Cargo.toml`, `crates/starter-app-app/Cargo.toml`

### DV-TECH-2 · Vá gpui-component qua vendor  `bắt buộc` `kiểm tra bằng máy`
Khai báo `[patch.crates-io]` với `gpui-component = { path = "vendor/gpui-component" }` trong `Cargo.toml` gốc. **Vì sao**: bản đóng gói sẵn sửa các lỗi bố cục và kiểm thử của UI kit mà bản trên crates.io chưa có. **Xem**: `Cargo.toml`, `vendor/gpui-component/Cargo.toml`

### DV-TECH-3 · Không để sót tên giữ chỗ  `bắt buộc` `kiểm tra bằng máy`
Đổi hết bảy dạng tên mẫu (`starter-owner/starter-app`, `app.starter.desktop`, `Starter App`, `StarterApp`, `STARTER_APP`, `starter_app`, `starter-app`) trong tên file, thư mục và mã nguồn. **Vì sao**: tên mẫu sót lại làm lộ nhãn giả trong tiêu đề cửa sổ, gói cài đặt và đường dẫn cấu hình. **Xem**: `crates/starter-app-app/src/app_info.rs`

### DV-TECH-4 · Ưu tiên bảng thư viện có sẵn  `nên làm` `kiểm tra bằng mắt`
Dùng đúng thư viện đã chọn trong bảng dưới trước khi thêm crate mới; nếu buộc phải thêm thì ghi rõ lý do trong commit. **Vì sao**: ít phụ thuộc hơn giúp build nhanh, ít xung đột phiên bản và dễ kiểm tra an toàn. **Xem**: `Cargo.toml`

| Việc | Thư viện | Dùng ở crate |
|---|---|---|
| Tác vụ nền | `tokio` | `-config`, `-app` |
| Đọc ghi cài đặt | `serde`, `toml` | `-config` |
| Dữ liệu ứng dụng | `serde_json` | `-config`, `-app` |
| Định nghĩa lỗi | `thiserror` | `-core`, `-config` |
| Nhật ký chạy app | `tracing` | `-app` |
| Thư mục hệ điều hành | `dirs` | `-config` |
