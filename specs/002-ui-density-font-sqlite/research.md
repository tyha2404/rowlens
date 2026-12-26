# Research: Mật độ lưới, chọn file SQLite và font giao diện

## R1. Chiều cao dòng

- **Decision**: `GridDensity::row_height(ui_font_size)` ở `rowlens-config`. Comfortable luôn trả 32. Compact trả 24, hoặc cao hơn khi
  cỡ chữ cần. Lưới truyền số này vào `DataTable` qua kích thước tuỳ ý (`Size::Size`).
- **Rationale**: `Size::table_row_height` đã trả đúng số được truyền, nên không phải sửa `vendor/`. Dòng tiêu đề đặt riêng 44 px nên
  không đổi. Lưới đọc cài đặt mỗi lần vẽ, nên không dựng lại bảng và giữ được vùng chọn, thay đổi chờ lưu.
- **Alternatives considered**: `Size::XSmall` có sẵn (26 px, không phải 24 như spec); thanh trượt cho chiều cao bất kỳ (quá nhiều lựa
  chọn cho nhu cầu này).

## R2. Ô nhập trong dòng 24 px

- **Decision**: Ở Compact, ô sửa dùng cỡ `.xsmall()`; Comfortable giữ `.small()`.
- **Rationale**: Ô `.small()` cao hơn phần trống của dòng 24 px. Đây là control trong dòng dày, đúng ngoại lệ mà CLAUDE.md đã nêu cho
  nút icon; ghi thêm ngoại lệ này vào CLAUDE.md.
- **Alternatives considered**: Cho dòng đang sửa cao lên: lưới ảo cần mọi dòng cao bằng nhau.

## R3. Lưu font giao diện

- **Decision**: `ui_font_family: String`. Rỗng là "Same as editor", `system` là font hệ điều hành, còn lại là tên font.
- **Rationale**: Cùng kiểu với `editor_font_family` hiện có (rỗng là mặc định), file cũ tự có giá trị đúng.
- **Alternatives considered**: Enum có dữ liệu: khó đọc hơn trong TOML mà không thêm được gì.

## R4. Font không còn trên máy

- **Decision**: `resolve_ui_font(setting, editor_font, installed)` trả font của editor khi tên không có trong danh sách. File cài đặt
  không bị sửa.
- **Rationale**: Cài lại font là lựa chọn cũ có hiệu lực lại.
- **Alternatives considered**: Để hệ thống tự chọn font thay thế: kết quả khác nhau theo máy, và không kiểm tra được bằng test.

## R5. Danh sách font

- **Decision**: Đọc danh sách ở luồng nền khi mở Settings, hiện trong ô chọn có tìm kiếm. Trước khi có danh sách vẫn chọn được
  "Same as editor" và "System".
- **Rationale**: Máy có nhiều font có thể mất thời gian đọc, mà luồng giao diện không được chờ.
- **Alternatives considered**: Ô gõ tên như font editor: dễ gõ sai và không biết máy có gì.

## R6. Font của dữ liệu

- **Decision**: Đặt `mono_font_family` cho lưới kết quả và editor. Rà các chỗ hiện SQL hoặc dữ liệu mà đang dùng font chung.
- **Rationale**: Hiện nay ô lưới thừa hưởng font chung, và font chung đang trùng với font editor nên chưa ai thấy.
- **Alternatives considered**: Không có: thiếu bước này thì FR-008 sai.

## R7. Ví dụ URL

- **Decision**: `Product::example_url()` ở `rowlens-core`, ghép từ scheme và cổng đã có; form đặt nó làm chữ gợi ý trong
  `update_placeholders`.
- **Rationale**: Hàm đó đã chạy khi mở form và khi đổi loại. Đổi chữ gợi ý không chạm vào nội dung người dùng gõ. Test đọc lại từng ví
  dụ bằng `ConnectionConfig::from_url`.
- **Alternatives considered**: Bảng chuỗi trong `rowlens-app`: logic nằm sai crate và dễ thiếu khi thêm loại mới.

## R8. Hộp thoại chọn file

- **Decision**: Dùng `prompt_for_paths` như màn hình Restore, thêm cờ "đang mở" và thông báo khi hộp thoại lỗi. Đường dẫn đặt thẳng vào
  ô File, không đi qua URL.
- **Rationale**: Không đi qua URL nên các ký tự `%`, `#`, `?` không bị giải mã. Test trả lời được hộp thoại qua
  `simulate_path_prompt_response`, nên phần này có e2e thật.
- **Alternatives considered**: Lọc theo đuôi `.db`, `.sqlite`: file SQLite có thể có đuôi bất kỳ.
