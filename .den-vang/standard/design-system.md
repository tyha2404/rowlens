# Hệ thống thiết kế Đen Vàng

### DV-DESIGN-1 · Khớp token chung trong theme  `bắt buộc` `kiểm tra bằng máy`
Mọi màu và độ bo góc đã ánh xạ trong `design/theme-map.json` phải khớp đúng giá trị trong `design/tokens.json`. **Vì sao**: giữ đồng nhất màu nền tối, màu chữ và điểm nhấn vàng trên mọi màn hình. **Xem**: `design/tokens.json`, `design/theme-map.json`, `crates/starter-app-app/assets/theme.json`

### DV-DESIGN-2 · Không viết mã màu trực tiếp trong UI  `bắt buộc` `kiểm tra bằng máy`
Không viết `rgb(0x`, `rgba(0x`, `hsla(` hay `"#rrggbb"` trong crate `*-app`, trừ `theme.rs` và `contrast.rs`; luôn lấy từ `cx.theme()`. **Vì sao**: viết cứng màu sẽ hỏng khi đổi theme sáng/tối hoặc cập nhật token. **Xem**: `crates/starter-app-app/src/theme.rs`, `crates/starter-app-app/src/notes.rs`

### DV-DESIGN-3 · Vàng chỉ cho việc chính và lựa chọn  `bắt buộc` `kiểm tra bằng mắt`
Màu vàng (`wax`) chỉ dùng cho nút hành động chính, lựa chọn đang hoạt động và liên kết; mỗi vùng nhiều nhất một nút vàng. **Vì sao**: quá nhiều nút vàng làm người dùng không biết đâu là hành động chính. **Xem**: `crates/starter-app-app/src/notes.rs`

### DV-DESIGN-4 · Vòng focus trắng/đen, không dùng vàng  `bắt buộc` `kiểm tra bằng mắt`
Vòng focus bàn phím dùng màu trắng trên nền tối (và đen trên nền sáng), không dùng màu vàng. **Vì sao**: phân biệt rõ ô đang nhận phím với nút chính màu vàng. **Xem**: `crates/starter-app-app/assets/theme.json`

### DV-DESIGN-5 · Tương phản chữ tối thiểu 4.5:1  `bắt buộc` `kiểm tra bằng mắt`
Mọi cặp chữ/nền ở cả theme tối và sáng đạt tương phản tối thiểu `4.5:1` (đường viền `3.0:1`), có unit test kiểm tra. **Vì sao**: bảo đảm đọc rõ trên mọi màn hình và cho người thị lực kém. **Xem**: `crates/starter-app-app/src/contrast.rs`

### DV-DESIGN-6 · Nút chỉ có hình phải có tooltip và nhãn  `bắt buộc` `kiểm tra bằng mắt`
Mọi nút chỉ có biểu tượng phải gắn `.tooltip(...)` để hiện tên khi rê chuột và hỗ trợ trình đọc màn hình. **Vì sao**: biểu tượng đứng một mình dễ gây hiểu nhầm nếu không có chữ giải thích. **Xem**: `crates/starter-app-app/src/notes.rs`, `crates/starter-app-app/src/tabs_bar.rs`

### DV-DESIGN-7 · Trạng thái kèm chữ/hình và tôn trọng giảm chuyển động  `nên làm` `kiểm tra bằng mắt`
Không chỉ dùng màu để báo trạng thái mà luôn kèm chữ hoặc biểu tượng; chuyển động nằm trong `160–260 ms` và tắt khi hệ điều hành bật giảm chuyển động. **Vì sao**: người mù màu vẫn đọc được trạng thái và người nhạy chuyển động không bị mỏi mắt. **Xem**: `crates/starter-app-app/src/motion.rs`
