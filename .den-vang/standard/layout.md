# Bố cục cửa sổ và phím tắt

### DV-LAYOUT-1 · Kích thước mở 1280×800, tối thiểu 800×500  `bắt buộc` `kiểm tra bằng máy`
Cửa sổ mở mặc định ở `1280×800`, đặt `window_min_size` là `800×500`, và lưu/khôi phục kích thước lần trước khi đóng hoặc ngừng kéo. **Vì sao**: kích thước tối thiểu cố định bảo đảm không mất nút khi người dùng thu nhỏ cửa sổ. **Xem**: `crates/starter-app-app/src/main.rs`, `crates/starter-app-app/src/workspace.rs`

### DV-LAYOUT-2 · Bốn phần khung cửa sổ và menu trên Linux/Windows  `bắt buộc` `kiểm tra bằng mắt`
Khung cửa sổ gồm thanh tiêu đề, thanh tab, vùng nội dung và thanh trạng thái; trên Linux và Windows vẽ thêm `AppMenuBar` trong thanh tiêu đề. **Vì sao**: macOS dùng thanh menu hệ thống, còn Linux/Windows cần menu ngay trong cửa sổ. **Xem**: `crates/starter-app-app/src/workspace.rs`, `crates/starter-app-app/src/status_bar.rs`

### DV-LAYOUT-3 · Đủ chỗ ở 800×500, tự cuộn từng vùng  `bắt buộc` `kiểm tra bằng mắt`
Ở cỡ `800×500` mọi nút chính vẫn nằm trong khung nhìn; không cuộn cả trang mà chỉ cuộn vùng danh sách/nội dung cần thiết. **Vì sao**: cuộn cả trang làm trôi thanh công cụ và nút hành động chính ra ngoài tầm mắt. **Xem**: `crates/starter-app-app/src/notes.rs`, `crates/starter-app-app/src/tool_ui.rs`

### DV-LAYOUT-4 · Tab đang chọn luôn trong vùng nhìn thấy  `bắt buộc` `kiểm tra bằng mắt`
Khi mở, chọn hoặc dời tab làm thanh tab tràn ngang, phải cuộn để tab đang hoạt động nằm trọn trong vùng nhìn thấy. **Vì sao**: người dùng mở nhiều tab không được mất dấu tab mình vừa chuyển tới. **Xem**: `crates/starter-app-app/src/tabs_bar.rs`, `crates/starter-app-app/src/workspace.rs`

### DV-LAYOUT-5 · Giữ nguyên phím tắt chuẩn  `bắt buộc` `kiểm tra bằng mắt`
Các phím chung trong bảng dưới không đổi nghĩa trên toàn app. **Vì sao**: người dùng quen phím tắt hệ thống không bị bất ngờ khi đổi màn hình. **Xem**: `crates/starter-app-app/src/menus.rs`

| Lệnh | Phím tắt (macOS / Linux·Windows) |
|---|---|
| Command Palette | `Cmd+Shift+P` / `Ctrl+Shift+P` |
| New Tab | `Cmd+T` / `Ctrl+T` |
| Close Tab | `Cmd+W` / `Ctrl+W` |
| Move Tab Left / Right | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| Settings | `Cmd+,` / `Ctrl+,` |
| Quit | `Cmd+Q` / `Ctrl+Q` |

### DV-LAYOUT-6 · App một màn hình có thể bỏ thanh tab  `nên làm` `kiểm tra bằng mắt`
Nếu app chỉ có đúng một màn hình duy nhất thì bỏ thanh tab, vẫn giữ thanh tiêu đề, vùng nội dung và thanh trạng thái. **Vì sao**: một tab duy nhất không cần thanh chuyển tab thừa. **Xem**: `crates/starter-app-app/src/workspace.rs`
