# Trạng thái giao diện

### DV-UX-1 · Phân biệt đang tải và trống  `bắt buộc` `kiểm tra bằng mắt`
Trang luôn có trạng thái đang tải riêng (`Loading`), không hiện thông báo danh sách trống trong lúc dữ liệu chưa đọc xong. **Vì sao**: nháy câu trống khi đang tải khiến người dùng tưởng dữ liệu đã mất. **Xem**: `crates/starter-app-app/src/notes.rs`, `crates/starter-app-app/src/notes_model.rs`

### DV-UX-2 · Trạng thái trống chỉ rõ việc đầu tiên  `bắt buộc` `kiểm tra bằng mắt`
Khi dữ liệu trống, hiện một câu ngắn cho biết chỗ này chứa gì và cách thêm mục đầu tiên. **Vì sao**: màn hình trắng trơn làm người mới mở app không biết làm gì tiếp. **Xem**: `crates/starter-app-app/src/notes.rs`, `crates/starter-app-app/src/workspace.rs`

### DV-UX-3 · Lỗi đọc có Retry, lỗi ghi giữ lại chữ  `bắt buộc` `kiểm tra bằng mắt`
Khi đọc hỏng, hiện câu báo dễ hiểu kèm nút `Retry` (giữ nguyên file trên đĩa); khi ghi hỏng, hiện lỗi và trả chữ đã gõ về ô nhập. **Vì sao**: không bắt người dùng gõ lại hay tự khởi động lại app khi lỗi tạm thời xảy ra. **Xem**: `crates/starter-app-app/src/notes.rs`

### DV-UX-4 · Câu báo giấu đường dẫn và lỗi thô  `bắt buộc` `kiểm tra bằng mắt`
Thông báo trên giao diện viết ngắn gọn cho người dùng cuối, không in đường dẫn hệ thống, mã errno hay chuỗi lỗi TOML/JSON thô; chi tiết đưa vào log. **Vì sao**: lỗi kỹ thuật dài dòng làm rối người dùng và lộ đường dẫn nội bộ. **Xem**: `crates/starter-app-core/src/error.rs`, `crates/starter-app-app/src/settings.rs`

### DV-UX-5 · Khoá thao tác khi đang lưu  `bắt buộc` `kiểm tra bằng mắt`
Nút gửi bị vô hiệu và bộ xử lý bỏ qua bấm đúp hoặc Enter trong lúc đang lưu để không tạo hai mục trùng. **Vì sao**: người dùng bấm hai lần hoặc nhấn Enter liên tiếp không được sinh bản ghi kép. **Xem**: `crates/starter-app-app/src/notes.rs`

### DV-UX-6 · Việc nguy hiểm hỏi trước, Esc để huỷ  `bắt buộc` `kiểm tra bằng mắt`
Xoá dữ liệu hoặc thoát khi còn việc chưa lưu phải mở hộp thoại xác nhận; `Esc` là huỷ, nút hành động chính đặt bên phải. **Vì sao**: tránh mất dữ liệu do bấm nhầm một lần. **Xem**: `crates/starter-app-app/src/confirm.rs`

### DV-UX-7 · Chữ dài cắt gọn, không đẩy nút  `bắt buộc` `kiểm tra bằng mắt`
Chữ dài trong hàng danh sách hoặc tiêu đề dùng `.min_w_0()` và `.truncate()` (hoặc xuống dòng có giới hạn) để không đẩy nút xoá/sửa ra ngoài. **Vì sao**: một mục có tên quá dài không được làm mất nút thao tác của hàng đó. **Xem**: `crates/starter-app-app/src/notes.rs`

### DV-UX-8 · Trả focus về chỗ còn sống sau khi đóng  `bắt buộc` `kiểm tra bằng mắt`
Khi đóng tab, đóng hộp thoại hoặc bảng lệnh, trả focus về `FocusHandle` còn sống của workspace để các phím tắt (`Mod+T`, `Mod+W`) chạy tiếp ngay. **Vì sao**: focus rơi vào entity đã huỷ sẽ làm liệt toàn bộ phím tắt. **Xem**: `crates/starter-app-app/src/workspace.rs`

### DV-UX-9 · Mọi thao tác làm được bằng bàn phím  `bắt buộc` `kiểm tra bằng mắt`
Mọi luồng chính (tạo mới, gửi bằng Enter, mở cài đặt, bảng lệnh, đóng/huỷ bằng Esc) phải dùng được không cần chuột. **Vì sao**: thao tác phím nhanh và bảo đảm khả năng tiếp cận. **Xem**: `crates/starter-app-app/src/menus.rs`, `crates/starter-app-app/src/notes.rs`
