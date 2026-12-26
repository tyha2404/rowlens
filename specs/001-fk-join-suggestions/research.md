# Research: Gợi ý JOIN theo khoá ngoại

## 1. Đưa khoá ngoại vào bộ gợi ý

- **Decision**: Thêm `foreign_keys: Vec<ForeignKeyMeta>` vào `Catalog`, đã gom theo ràng buộc. `metadata.rs` điền khi tải xong schema.
- **Rationale**: `Catalog` là ảnh chụp metadata duy nhất mà editor dùng và được chia sẻ bằng `Arc`, nên không tốn thêm khi gõ.
  `ensure_schema` đã gọi `list_foreign_keys`, không cần truy vấn mới.
- **Alternatives considered**: Tham số riêng cho `complete_in`: mọi nơi gọi phải mang thêm một danh sách luôn đi cùng `Catalog`. Đọc
  `table_foreign_keys` trong app: đưa logic vào app, trái nguyên tắc IV.

## 2. Gom các dòng của khoá nhiều cột

- **Decision**: Hàm gom ở `rowlens-sql`, nối dòng vào khoá liền trước nếu cùng schema, bảng nguồn và tên ràng buộc.
- **Rationale**: Các driver trả mỗi cột một dòng, liền nhau và đúng thứ tự cột; `check_foreign_keys` đã kiểm tra điều này. Gom một lượt
  là tuyến tính. App và integration test dùng chung hàm này.
- **Alternatives considered**: Gom bằng map: không cần và mất thứ tự.

## 3. Bảng nào được tính là "đã có trong câu"

- **Decision**: Từ con trỏ đi lùi tới `FROM` (hoặc `UPDATE` của MySQL) cùng độ sâu ngoặc. Dừng khi gặp ngoặc mở chưa đóng, `SELECT` hay
  `UNION`. Bỏ qua `FROM` của `IS DISTINCT FROM`. Rồi đọc tiến các bảng ở đúng độ sâu đó.
- **Rationale**: `table_refs` hiện lấy bảng của cả câu lệnh, gồm subquery và nhánh `UNION`. Dùng nó sẽ tạo ra điều kiện trỏ tới bảng không
  nhìn thấy được.
- **Alternatives considered**: Dùng `parser.rs`: câu đang gõ dở thường không parse được ở đúng chỗ con trỏ.

## 4. So khớp tên

- **Decision**: Tên trong câu được đổi thành tên thật trong `Catalog` theo quy tắc tìm bảng hiện có, rồi so chính xác với khoá ngoại. MySQL
  và SQLite so thêm không phân biệt hoa thường.
- **Rationale**: SQLite trả tên bảng đích đúng như người viết `REFERENCES` gõ, có thể khác hoa thường. PostgreSQL có thể có cả `Users` và
  `users`, nên không được bỏ qua hoa thường ở đó.

## 5. Alias

- **Decision**: Chữ cái đầu mỗi từ; từ tách ở `_`, ký tự không phải chữ số và chỗ đổi từ thường sang HOA (`OrderItems` → `oi`). Chỉ dùng
  chữ ASCII, không có thì dùng `t`. Bị coi là trùng nếu khớp tên hoặc alias của bất kỳ bảng nào trong câu, alias của bảng dẫn xuất, CTE,
  hay từ khoá trong `RESERVED`, `CLAUSE_WORDS` và danh sách từ khoá của dialect.
- **Rationale**: Alias không bao giờ cần quote. Xét cả câu thay vì chỉ `FROM` hiện tại tránh che alias của truy vấn ngoài.

## 6. Khi nào kèm schema

- **Decision**: Kèm schema khi khác schema mặc định của console, hoặc khi một CTE trong câu trùng tên bảng.
- **Rationale**: Không kèm trong trường hợp thứ hai thì tên sẽ trỏ vào CTE.

## 7. Xếp hạng và hiển thị

- **Decision**: Thêm `ItemKind::Join`, đứng đầu trong cùng mức khớp và giữ thứ tự sinh ra (bảng gần con trỏ, rồi tên bảng). Sau `JOIN`: nhãn
  là tên bảng, phần phụ là `ON …`. Sau `ON`: nhãn là điều kiện. Chuỗi hiển thị quá dài được rút ở **giữa**; phần chèn vào luôn đầy đủ.
- **Rationale**: Hai khoá tới cùng một bảng thường chỉ khác nhau ở cuối điều kiện (`o.billing_id`, `o.shipping_id`), nên cắt cuối sẽ làm
  chúng giống nhau. Danh sách mặc định rộng tối đa 320 px; nới lên 480 px bằng tuỳ chọn có sẵn, không vá thư viện.
- **Alternatives considered**: Hiện điều kiện ở khung tài liệu bên cạnh: chỉ thấy của mục đang chọn, không đạt FR-005.

## 8. Tránh chèn hai lần

- **Decision**: Không sinh mục nối nếu token ngay sau con trỏ là `ON`, `USING`, `AS` hoặc một tên không phải từ khoá mệnh đề.
- **Rationale**: Đó là phần còn lại của phép nối đang sửa.
