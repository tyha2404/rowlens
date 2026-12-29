# Kiến trúc ba crate

### DV-ARCH-1 · Tách đúng ba crate và cô lập GPUI  `bắt buộc` `kiểm tra bằng máy`
Mỗi app gồm ba crate `*-core` (logic thuần), `*-config` (đọc ghi đĩa) và `*-app` (giao diện). Chỉ `*-app` được phụ thuộc `gpui*`. **Vì sao**: giữ logic và lưu trữ tách khỏi khung vẽ để test nhanh, không cần mở cửa sổ. **Xem**: `Cargo.toml`, `crates/starter-app-core/Cargo.toml`, `crates/starter-app-config/Cargo.toml`

### DV-ARCH-2 · Core thuần tuý, không I/O và không tokio  `bắt buộc` `kiểm tra bằng máy`
Crate `*-core` không phụ thuộc `tokio`, `reqwest`, `dirs` và không gọi `std::fs` hay `std::net`. **Vì sao**: logic thuần chạy tức thì trong unit test, không phụ thuộc ổ đĩa hay mạng. **Xem**: `crates/starter-app-core/src/lib.rs`, `crates/starter-app-core/src/notes.rs`

### DV-ARCH-3 · Việc nặng và I/O chạy qua runtime  `bắt buộc` `kiểm tra bằng mắt`
Đọc ghi đĩa, gọi mạng chạy qua `runtime::blocking` hoặc `runtime::run`; không chặn luồng giao diện. **Vì sao**: chặn luồng chính làm cửa sổ đứng hình và mất phản hồi chuột, phím. **Xem**: `crates/starter-app-app/src/runtime.rs`, `crates/starter-app-app/src/notes_model.rs`

### DV-ARCH-4 · Khai báo mỗi lệnh một lần  `bắt buộc` `kiểm tra bằng mắt`
Mọi lệnh khai báo tập trung trong `menus.rs`; phím tắt, nhãn phím, menu và bảng lệnh đều đọc từ đó. **Vì sao**: khai báo nhiều nơi dễ lệch nhãn phím tắt giữa menu và bảng lệnh. **Xem**: `crates/starter-app-app/src/menus.rs`, `crates/starter-app-app/src/palette.rs`

### DV-ARCH-5 · Một trang một file dưới 600 dòng  `nên làm` `kiểm tra bằng mắt`
Mỗi màn hình chính đặt ở một file riêng trong `*-app`; khi vượt quá 600 dòng thì tách phần model hoặc thành phần con ra file riêng. **Vì sao**: file nhỏ giúp AI và người đọc nắm trọn một trang mà không bỏ sót trạng thái. **Xem**: `crates/starter-app-app/src/notes.rs`, `crates/starter-app-app/src/notes_model.rs`
