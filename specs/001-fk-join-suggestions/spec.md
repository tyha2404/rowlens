# Feature Specification: Gợi ý JOIN theo khoá ngoại

**Feature Branch**: `001-fk-join-suggestions`

**Created**: 2026-12-26

**Status**: Draft

**Input**: User description: "Gợi ý JOIN theo khoá ngoại khi gõ SQL trong console: sau JOIN đưa các bảng có quan hệ lên đầu và chèn bảng, alias, điều kiện ON; sau ON gợi ý điều kiện nối; xử lý khoá ngoại nhiều cột, nhiều khoá ngoại tới cùng một bảng, bảng tự tham chiếu, alias trùng, tên cần quote, bảng ở schema khác. Áp dụng cho PostgreSQL, MySQL/MariaDB, SQL Server, SQLite và các server tương thích. Ngoài phạm vi: đoán quan hệ theo tên cột, JOIN ... USING, MongoDB và Redis."

## User Scenarios & Testing *(mandatory)*

Các ví dụ dùng ba bảng: `customers(id)`, `orders(id, customer_id → customers.id)`, `order_items(id, order_id → orders.id)`.
Dấu `|` là vị trí con trỏ.

### User Story 1 - Chọn bảng liên quan sau JOIN (Priority: P1)

Người dùng đã có một bảng trong câu lệnh và gõ `JOIN`. Danh sách gợi ý đưa các bảng có quan hệ khoá ngoại lên đầu, mỗi mục
cho thấy điều kiện nối. Chọn một mục là có đủ tên bảng, alias và `ON`, không phải nhớ tên cột khoá.

**Why this priority**: Đây là phần tiết kiệm nhiều thao tác nhất và tự nó đã dùng được.

**Independent Test**: Mở console trên CSDL có khoá ngoại, gõ tới `JOIN`, chọn mục đầu tiên rồi chạy; câu lệnh trả về đúng các
dòng đã nối.

**Acceptance Scenarios**:

1. **US1/AC1** **Given** `SELECT * FROM orders o JOIN |`, **When** mở gợi ý, **Then** `customers` và `order_items` đứng trước mọi bảng
   không liên quan, và mỗi mục hiện điều kiện nối của nó.
2. **US1/AC2** **Given** danh sách ở kịch bản 1, **When** chọn mục `customers`, **Then** câu lệnh thành
   `SELECT * FROM orders o JOIN customers c ON c.id = o.customer_id` và chạy được ngay.
3. **US1/AC3** **Given** danh sách ở kịch bản 1, **When** chọn mục `order_items` (khoá ngoại theo chiều đến), **Then** phần chèn vào là
   `order_items oi ON oi.order_id = o.id`.
4. **US1/AC4** **Given** `SELECT * FROM orders JOIN |` (bảng không có alias), **When** chọn `customers`, **Then** điều kiện dùng tên bảng:
   `customers c ON c.id = orders.customer_id`.
5. **US1/AC5** **Given** `SELECT * FROM orders o JOIN cu|`, **When** gợi ý hiện ra, **Then** mục nối `customers` đứng đầu, mục
   `customers` thường vẫn còn bên dưới, và mục được chọn thay cho phần `cu` đã gõ.
6. **US1/AC6** **Given** câu đã có `orders o JOIN customers c ON c.id = o.customer_id JOIN |`, **When** mở gợi ý, **Then** có các bảng liên
   quan tới `orders` và cả các bảng liên quan tới `customers`.
7. **US1/AC7** **Given** bảng trong câu không có khoá ngoại nào, **When** mở gợi ý sau `JOIN`, **Then** danh sách giống hệt hiện nay.

---

### User Story 2 - Gợi ý điều kiện sau ON (Priority: P2)

Người dùng tự gõ tên bảng và alias, rồi gõ `ON`. Gợi ý đầu tiên là điều kiện nối hoàn chỉnh theo khoá ngoại.

**Why this priority**: Phục vụ người tự gõ bảng và các câu lệnh có sẵn. Có ích nhưng đi sau US1.

**Independent Test**: Gõ `... JOIN customers c ON`, mở gợi ý, chọn mục đầu tiên rồi chạy.

**Acceptance Scenarios**:

1. **US2/AC1** **Given** `SELECT * FROM orders o JOIN customers c ON |`, **When** mở gợi ý, **Then** mục đầu tiên là
   `c.id = o.customer_id`, các cột vẫn nằm bên dưới, và chọn mục đó sẽ chèn nguyên điều kiện.
2. **US2/AC2** **Given** `SELECT * FROM orders o JOIN customers c ON c|`, **When** gợi ý hiện ra, **Then** điều kiện nối vẫn đứng đầu và thay
   cho chữ `c` đã gõ.
3. **US2/AC3** **Given** ba bảng đã có trong câu và bảng vừa nối liên quan tới hai bảng trước nó, **When** mở gợi ý sau `ON`, **Then** có
   một mục cho mỗi quan hệ, bảng gần con trỏ hơn đứng trước.
4. **US2/AC4** **Given** bảng vừa nối không liên quan tới bảng nào trước nó, **When** mở gợi ý sau `ON`, **Then** danh sách giống hệt hiện
   nay.

---

### User Story 3 - Đúng với các schema phức tạp (Priority: P3)

Trên schema thật có khoá nhiều cột, nhiều khoá tới cùng một bảng, bảng tự tham chiếu và tên cần quote, gợi ý vẫn tạo ra SQL
chạy đúng, không cần sửa tay.

**Why this priority**: US1 và US2 đủ cho trường hợp thường gặp; phần này giữ cho gợi ý đáng tin ở mọi schema.

**Independent Test**: Dựng schema có đủ các trường hợp trên, chọn từng gợi ý và chạy câu lệnh tạo ra trên từng CSDL.

**Acceptance Scenarios**:

1. **US3/AC1** **Given** khoá ngoại gồm hai cột, **When** chọn gợi ý, **Then** điều kiện có đủ các cặp cột nối bằng `AND`, đúng thứ tự khai
   báo của khoá.
2. **US3/AC2** **Given** `orders` có `billing_address_id` và `shipping_address_id` cùng trỏ tới `addresses`, **When** mở gợi ý sau `JOIN`
   hoặc `ON`, **Then** có hai mục riêng, phân biệt được bằng điều kiện hiện trên mục.
3. **US3/AC3** **Given** `employees e` có `manager_id → employees.id`, **When** mở gợi ý sau `JOIN`, **Then** có hai mục cho hai chiều:
   `employees e2 ON e2.id = e.manager_id` và `employees e2 ON e2.manager_id = e.id`.
4. **US3/AC4** **Given** alias định dùng đã có trong câu, **When** chọn gợi ý, **Then** alias mới được thêm số (`c2`, `c3`…) và không trùng.
5. **US3/AC5** **Given** bảng có tên mà alias viết tắt là từ khoá (`order_notes` → `on`), **When** chọn gợi ý, **Then** alias được đổi để câu
   lệnh vẫn hợp lệ.
6. **US3/AC6** **Given** tên bảng hoặc cột có chữ hoa, dấu cách hay là từ khoá, **When** chọn gợi ý, **Then** tên được quote đúng kiểu của
   CSDL đang dùng.
7. **US3/AC7** **Given** bảng liên quan nằm ở schema khác schema mặc định của console, **When** chọn gợi ý, **Then** tên bảng có kèm schema.

### Edge Cases

- **EC1** Câu lệnh có subquery hoặc `UNION`: chỉ xét các bảng cùng mệnh đề `FROM` với con trỏ và đứng trước nó. Bảng ở truy vấn trong,
  truy vấn ngoài hay nhánh `UNION` khác không tạo ra gợi ý nối.
- **EC2** Tên trong câu là CTE hoặc bảng dẫn xuất trùng tên với bảng thật: không coi là bảng thật, không gợi ý nối.
- **EC3** Sau `CROSS JOIN` và `NATURAL JOIN`: không có mục nối vì hai kiểu này không nhận `ON`; danh sách như hiện nay.
- **EC4** `LEFT`, `RIGHT`, `FULL`, `INNER JOIN`: hoạt động như `JOIN`; kiểu nối người dùng đã gõ được giữ nguyên.
- **EC5** Phía sau con trỏ đã có alias, `ON` hoặc `USING` của chính phép nối này: không có mục nối sau `JOIN`, để không chèn hai lần.
- **EC6** Đã gõ dấu chấm (`ON c.|`, `JOIN sales.|`): giữ cách gợi ý hiện nay.
- **EC7** Sau `AND` trong điều kiện `ON`: giữ cách gợi ý hiện nay.
- **EC8** Khoá ngoại chưa tải xong, hoặc không đọc được vì thiếu quyền: gợi ý như hiện nay, không báo lỗi và không chặn việc gõ.
- **EC9** Khoá ngoại từ một schema chưa tải trỏ đến bảng trong câu: chưa hiện cho tới khi schema đó được tải.
- **EC10** Hai khoá ngoại khai báo trùng nhau: chỉ hiện một mục.
- **EC11** `FROM a, b JOIN |`: chỉ xét các bảng sau dấu phẩy cuối. PostgreSQL và MySQL không cho điều kiện gọi tên bảng đứng trước dấu phẩy.
- **EC12** `UPDATE orders o JOIN |` của MySQL: có mục nối như trong `FROM`. Phép nối trong `UPDATE … FROM` không nối vào bảng được sửa.
- **EC13** Con trỏ gần mép phải của cửa sổ nhỏ: danh sách dịch sang trái, không bị cắt.
- **EC14** Bảng có gợi ý cho bộ tối ưu mà không có alias (`orders WITH (NOLOCK)`, `orders USE INDEX (…)`, `orders INDEXED BY …`): từ khoá
  đó không phải alias, điều kiện gọi bảng bằng tên.
- **EC15** Đang gõ tên trong dấu nháy chưa đóng (`JOIN "cu|`, `ON "c|`): không có mục nối, vì phần chèn vào sẽ nằm trong dấu nháy.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Khi con trỏ ở vị trí tên bảng sau `JOIN`, hệ thống MUST thêm một mục nối cho mỗi khoá ngoại, ở cả hai chiều, giữa
  một bảng khác hoặc chính bảng đó và các bảng đứng trước con trỏ trong cùng mệnh đề `FROM`.
- **FR-002**: Chọn mục nối MUST chèn tên bảng, alias và `ON` với điều kiện đầy đủ, thay cho phần chữ đã gõ.
- **FR-003**: Khi con trỏ ở ngay sau `ON`, hệ thống MUST gợi ý một điều kiện hoàn chỉnh cho mỗi khoá ngoại giữa bảng vừa nối và
  các bảng trước nó trong cùng mệnh đề `FROM`.
- **FR-004**: Mục nối MUST đứng trước các mục khác có cùng mức khớp với chữ đã gõ. Các mục nối xếp theo bảng gần con trỏ nhất
  trước, rồi theo tên bảng. Các mục đang có MUST không bị mất đi, trừ khi vượt giới hạn 300 mục.
- **FR-005**: Mỗi mục nối MUST hiện tên bảng và điều kiện nối, để phân biệt các khoá tới cùng một bảng.
- **FR-006**: Alias MUST là chữ cái đầu của mỗi từ trong tên bảng, viết thường (`order_items` → `oi`). Nếu trùng với alias hoặc tên
  bảng trong câu, hay là từ khoá, thì thêm số nhỏ nhất còn trống, bắt đầu từ 2.
- **FR-007**: Điều kiện MUST viết cột của bảng mới ở bên trái, và gọi bảng đã có bằng alias, hoặc bằng tên nếu không có alias.
- **FR-008**: Khoá ngoại nhiều cột MUST tạo đúng một mục với đủ các cặp cột, nối bằng `AND`.
- **FR-009**: Tên bảng, cột và alias MUST được quote theo quy tắc của CSDL khi cần; bảng ngoài schema mặc định MUST kèm schema.
- **FR-010**: Khi không có khoá ngoại phù hợp, hoặc ở các trường hợp loại trừ trong Edge Cases, gợi ý MUST giống hệt trước khi có
  tính năng này.
- **FR-011**: Tính năng MUST dùng metadata đã tải, không gửi thêm truy vấn tới server mỗi lần gõ.
- **FR-012**: Tính năng MUST theo cài đặt tự bật gợi ý hiện có, và luôn mở được bằng `Ctrl+Space` / `Alt+Space`.

### Key Entities

- **Khoá ngoại**: tên, bảng nguồn và bảng đích (kèm schema), các cặp cột theo thứ tự.
- **Bảng trong câu**: schema, tên, alias và vị trí trong mệnh đề `FROM`.
- **Mục nối**: bảng mới, alias, điều kiện và phần chữ sẽ chèn.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Từ lúc gõ xong `JOIN ` tới khi có đủ bảng, alias và `ON`, người dùng cần tối đa 2 lần nhấn phím khi bảng cần nối là
  mục đầu tiên.
- **SC-002**: 100% câu lệnh tạo từ gợi ý trong bộ schema kiểm thử (một cột, nhiều cột, nhiều khoá, tự tham chiếu, tên cần quote,
  khác schema nếu CSDL có) chạy không lỗi và trả về đúng dòng, trên cả PostgreSQL, MySQL, SQL Server và SQLite.
- **SC-003**: Với 10.000 bảng và 10.000 khoá ngoại, danh sách gợi ý có kết quả trong 100 ms.
- **SC-004**: Mọi test gợi ý code đang có vẫn đạt mà không phải sửa kết quả mong đợi.

## Assumptions

- Luôn chèn alias, kể cả khi các bảng khác trong câu không dùng alias.
- Danh sách tự bật khi gõ chữ như hiện nay. Gõ dấu cách sau `JOIN` hay `ON` không tự bật; người dùng gõ một chữ hoặc nhấn
  `Ctrl+Space`.
- Từ khoá `ON` và `AND` chèn vào được viết HOA. Theo kiểu chữ của người dùng là việc để sau.
- Người dùng xem và tự chạy câu lệnh; tính năng không tự chạy gì.
- Ngoài phạm vi: đoán quan hệ theo tên cột, `JOIN … USING`, nối qua bảng trung gian (nhiều–nhiều) trong một lần chọn,
  `STRAIGHT_JOIN`, gợi ý sau dấu phẩy trong `FROM a, |`.
- Dựa vào danh sách khoá ngoại mà ứng dụng đã tải cho từng schema.

## Rowlens Checks *(mandatory)*

- **Databases**: PostgreSQL, MySQL/MariaDB, SQL Server, SQLite và các server tương thích. Server không khai báo khoá ngoại thì gợi ý
  như hiện nay. MongoDB và Redis không bị ảnh hưởng vì không có gợi ý SQL.
- **Data safety**: Not affected: tính năng chỉ chèn chữ vào editor, không gửi lệnh ghi nào và không tự chạy câu lệnh.
- **UI states**: Đang tải hoặc lỗi metadata: gợi ý như hiện nay, không chặn việc gõ. Không có quan hệ: không có mục nối, danh sách
  còn lại giữ nguyên. Cửa sổ nhỏ nhất: điều kiện dài được rút gọn, tên bảng vẫn đọc được.
- **SPEC.md**: Sửa SQL-01 (thêm gợi ý nối); bỏ "gợi ý điều kiện JOIN" khỏi mục 18.
