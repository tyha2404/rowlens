# Danh sách kiểm tra bằng mắt

Chạy `scripts/den-vang check` trước, rồi rà từng mục dưới đây theo app vừa làm hoặc sửa:

- [ ] `DV-TECH-4`: Chỉ thêm thư viện ngoài bảng khi thật cần và đã ghi lý do trong commit.
- [ ] `DV-ARCH-3`: Mọi đọc ghi đĩa và gọi mạng đều đi qua `runtime`, không chặn luồng giao diện.
- [ ] `DV-ARCH-4`: Lệnh mới khai báo một chỗ trong `menus.rs`; phím, menu và bảng lệnh cùng đọc từ đó.
- [ ] `DV-ARCH-5`: Mỗi trang nằm ở một file riêng trong `*-app`, không vượt quá 600 dòng.
- [ ] `DV-LAYOUT-2`: Có đủ thanh tiêu đề, thanh tab (hoặc bỏ khi một màn hình), nội dung, thanh trạng thái; Linux/Windows có menu trong cửa sổ.
- [ ] `DV-LAYOUT-3`: Thu nhỏ về 800×500 vẫn thấy hết nút chính; chỉ cuộn vùng danh sách, không cuộn cả trang.
- [ ] `DV-LAYOUT-4`: Mở, chọn hoặc dời tab đều cuộn tab đang chọn vào vùng nhìn thấy.
- [ ] `DV-LAYOUT-5`: Phím tắt chuẩn giữ đúng nghĩa (`Cmd/Ctrl+Shift+P`, `T`, `W`, `,`, `Q`, dời tab).
- [ ] `DV-LAYOUT-6`: App một màn hình có thể bỏ thanh tab nhưng giữ đủ 3 phần còn lại.
- [ ] `DV-DESIGN-3`: Màu vàng chỉ dùng cho việc chính và lựa chọn; mỗi vùng tối đa một nút vàng.
- [ ] `DV-DESIGN-4`: Vòng focus dùng màu trắng (nền tối) hoặc đen (nền sáng), không dùng vàng.
- [ ] `DV-DESIGN-5`: Tương phản chữ tối thiểu 4.5:1 ở cả hai theme và có test.
- [ ] `DV-DESIGN-6`: Mọi nút chỉ có icon đều có `.tooltip(...)`.
- [ ] `DV-DESIGN-7`: Trạng thái luôn kèm chữ/hình; chuyển động 160–260 ms và theo cài đặt giảm chuyển động.
- [ ] `DV-UX-1`: Trạng thái đang tải tách riêng khỏi trạng thái trống.
- [ ] `DV-UX-2`: Màn hình trống chỉ rõ chỗ này chứa gì và cách thêm mục đầu tiên.
- [ ] `DV-UX-3`: Lỗi đọc có `Retry`; lỗi ghi trả lại chữ đã gõ.
- [ ] `DV-UX-4`: Câu báo không lộ đường dẫn hay lỗi thô; chi tiết chỉ ghi log.
- [ ] `DV-UX-5`: Đang lưu thì khoá nút và bỏ qua bấm đúp/Enter.
- [ ] `DV-UX-6`: Việc nguy hiểm hỏi trước, `Esc` huỷ, nút chính bên phải.
- [ ] `DV-UX-7`: Chữ dài cắt gọn, không đẩy nút ra ngoài.
- [ ] `DV-UX-8`: Đóng tab/hộp thoại/bảng lệnh trả focus về workspace để phím tắt chạy tiếp.
- [ ] `DV-UX-9`: Mọi luồng chính dùng được bằng bàn phím.
- [ ] `DV-DATA-1`: Mỗi file dữ liệu có đúng một model dùng chung giữa các tab/trang.
- [ ] `DV-DATA-2`: Ghi cùng một file chạy tuần tự, qua file tạm rồi `rename`.
- [ ] `DV-DATA-3`: File hỏng hoặc `schema` mới hơn không bị `save` ghi đè.
- [ ] `DV-DATA-4`: Chữ gõ thêm khi đang lưu không bị mất nếu lưu xong hoặc lỗi.
- [ ] `DV-DATA-5`: Đang lưu cũng được tính là chưa lưu ở tab close, window close, nút đóng tự vẽ và `Quit`.
- [ ] `DV-DATA-6`: Mật khẩu/khoá không vào repo, log hay câu báo.
- [ ] `DV-TEST-1`: Mỗi trang có đủ test: đang tải, trống, lỗi, có dữ liệu và 800×500.
- [ ] `DV-TEST-2`: Test UI thao tác bằng click/gõ trong cửa sổ test thật.
- [ ] `DV-TEST-3`: Mỗi test hành vi đã từng chạy đỏ trước khi sửa.
- [ ] `DV-TEST-4`: Test dùng `isolate_config_dir()`, không chạm cấu hình thật.
- [ ] `DV-TEST-5`: Đã chạy `fmt`, `clippy`, `cargo test`, `scripts/den-vang check` và mở app thật (hoặc nêu rõ phần chưa làm).
