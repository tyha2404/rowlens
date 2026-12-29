# Kiểm thử và hoàn thành

### DV-TEST-1 · Đủ năm kịch bản cho mỗi trang  `bắt buộc` `kiểm tra bằng mắt`
Mỗi trang có test giao diện cho đủ năm trạng thái: đang tải (`Loading`), trống (`Empty`), lỗi (`Error`), có dữ liệu, và bố cục ở `800×500`. **Vì sao**: phần lớn lỗi giao diện xảy ra ở trạng thái biên và cửa sổ nhỏ, không phải lúc dữ liệu đẹp. **Xem**: `crates/starter-app-app/src/notes_ui_tests.rs`

### DV-TEST-2 · Test UI bấm và gõ thật trong cửa sổ test  `bắt buộc` `kiểm tra bằng mắt`
Test giao diện điều khiển qua `AppBench` (`click`, `press`, `type_text`) trong cửa sổ GPUI thật, không gọi thẳng hàm private của trang để giả lập thao tác. **Vì sao**: gọi thẳng hàm sẽ bỏ sót lỗi focus, nút bị che hoặc nút bị khoá. **Xem**: `crates/starter-app-app/src/test_support.rs`, `crates/starter-app-app/src/workspace_ui_tests.rs`

### DV-TEST-3 · Test phải từng đỏ vì đúng lý do  `bắt buộc` `kiểm tra bằng mắt`
Mỗi test hành vi phải chứng minh bắt được lỗi trước khi sửa code (chạy đỏ trước), không viết assertion so một giá trị với chính nó. **Vì sao**: test chưa từng đỏ có thể đang luôn xanh dù chức năng bị hỏng. **Xem**: `crates/starter-app-app/src/notes_ui_tests.rs`

### DV-TEST-4 · Cô lập cấu hình tạm, không chạm đĩa thật  `bắt buộc` `kiểm tra bằng mắt`
Test dùng `isolate_config_dir()` (mỗi lượt chạy một thư mục tạm riêng) và không gọi mạng ngoài `127.0.0.1`. **Vì sao**: tránh làm hỏng dữ liệu thật của máy và tránh test xung đột lẫn nhau. **Xem**: `crates/starter-app-app/src/test_support.rs`

### DV-TEST-5 · Kiểm tra đầy đủ trước khi báo xong  `bắt buộc` `kiểm tra bằng mắt`
Trước khi báo hoàn thành phải chạy `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `scripts/den-vang check`, và mở app thật để nhìn; bước nào chưa làm được phải nói rõ. **Vì sao**: không tuyên bố hoàn thành khi chưa có kết quả chạy thật sau lần sửa cuối. **Xem**: `crates/starter-app-app/src/main.rs`
