# Dữ liệu và an toàn

### DV-DATA-1 · Một nơi giữ chung cho mỗi file dữ liệu  `bắt buộc` `kiểm tra bằng mắt`
Mỗi file dữ liệu có đúng một model dùng chung trong app; mọi tab và trang cùng đọc và quan sát từ đó, không tự giữ bản sao riêng. **Vì sao**: giữ hai bản sao ở hai tab sẽ khiến tab này ghi đè thay đổi của tab kia. **Xem**: `crates/starter-app-app/src/notes_model.rs`, `crates/starter-app-app/src/notes.rs`

### DV-DATA-2 · Ghi tuần tự qua file tạm rồi đổi tên  `bắt buộc` `kiểm tra bằng mắt`
Các lần ghi vào cùng một file chạy nối tiếp qua hàng đợi, ghi ra file tạm cùng thư mục rồi `rename` nguyên tử sang file đích. **Vì sao**: ghi đè trực tiếp hoặc ghi song song dễ làm cụt file và mất dữ liệu cũ. **Xem**: `crates/starter-app-app/src/notes_model.rs`, `crates/starter-app-config/src/notes_store.rs`

### DV-DATA-3 · Không bao giờ ghi đè file hỏng hoặc bản mới hơn  `bắt buộc` `kiểm tra bằng mắt`
Khi file dữ liệu hoặc cài đặt bị hỏng (kể cả không phải UTF-8) hoặc có `schema` mới hơn, giữ nguyên bản gốc trên đĩa (hoặc dời sang `.damaged` không đè bản cũ) và không cho `save` ghi đè. **Vì sao**: tự động ghi đè file lỗi sẽ xoá sạch dữ liệu cũ người dùng đang cần cứu. **Xem**: `crates/starter-app-config/src/settings.rs`, `crates/starter-app-config/src/notes_store.rs`

### DV-DATA-4 · Không làm mất chữ gõ trong lúc đang lưu  `bắt buộc` `kiểm tra bằng mắt`
Khi người dùng gõ thêm trong lúc một lần lưu đang chạy, chữ mới không bị xoá mất; nếu lần lưu đó hỏng, chữ cũ và chữ mới đều được giữ lại trong ô nhập. **Vì sao**: mạng/đĩa chậm không được phép nuốt mất nội dung người dùng đang gõ tiếp. **Xem**: `crates/starter-app-app/src/notes.rs`

### DV-DATA-5 · Đang lưu cũng là việc chưa lưu ở mọi đường thoát  `bắt buộc` `kiểm tra bằng mắt`
Coi trạng thái đang lưu như chưa lưu xong; đóng tab, đóng cửa sổ (kể cả nút tự vẽ của Linux), và `Quit` phải đi qua cùng một hàm quyết định hỏi xác nhận (và không mở hộp thứ hai khi đang hỏi). **Vì sao**: thoát giữa lúc đang ghi sẽ cắt ngang thao tác của người dùng. **Xem**: `crates/starter-app-app/src/workspace.rs`

### DV-DATA-6 · Bí mật không vào repo, log hay thông báo  `bắt buộc` `kiểm tra bằng mắt`
Khoá API, mật khẩu và dữ liệu riêng không ghi vào file cấu hình text thường trong repo, không in vào log (`Debug` phải che) và không đưa lên thông báo lỗi. **Vì sao**: tránh lộ thông tin nhạy cảm qua log hoặc git. **Xem**: `crates/starter-app-config/src/settings.rs`
