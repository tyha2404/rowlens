# Feature Specification: Mật độ lưới, chọn file SQLite và font giao diện

**Feature Branch**: `002-ui-density-font-sqlite`

**Created**: 2026-12-27

**Status**: Draft

**Input**: User description: "Three small UI settings and form improvements from the UI critique: (1) a grid density option in Settings with Comfortable (current, default) and Compact (24px rows); (2) the SQLite connection form gets a Browse… button to pick a database file, and the URL field shows an example for the chosen database type instead of always postgres://; (3) a separate UI font setting, so labels need not use the monospace editor font."

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Chọn file SQLite thay vì gõ đường dẫn (Priority: P1)

Người dùng tạo kết nối SQLite. Họ bấm Browse…, chọn file trong hộp thoại của hệ điều hành và thấy đường dẫn trong ô File. Ô URL
cho ví dụ đúng loại database đang chọn, nên không ai dán nhầm dạng của PostgreSQL.

**Why this priority**: Đây là bước đầu tiên khi dùng app. Gõ sai đường dẫn thì không kết nối được, hoặc mở nhầm một file mới rỗng.

**Independent Test**: Mở form kết nối mới, chọn SQLite, bấm Browse…, chọn một file có sẵn rồi kết nối được mà không gõ gì.

**Acceptance Scenarios**:

1. **US1/AC1** **Given** form kết nối đang ở loại SQLite, **When** bấm Browse… và chọn một file, **Then** ô File chứa đường dẫn
   đầy đủ của file đó.
2. **US1/AC2** **Given** ô File đã có đường dẫn, **When** bấm Browse… rồi huỷ hộp thoại, **Then** ô File giữ nguyên.
3. **US1/AC3** **Given** form ở loại khác SQLite, **When** xem form, **Then** không có nút Browse… của file database.
4. **US1/AC4** **Given** form đang mở, **When** đổi loại database, **Then** ví dụ trong ô URL đổi theo dạng URL của loại đó.
5. **US1/AC5** **Given** ô URL đã có chữ người dùng gõ, **When** đổi loại database, **Then** chữ đó không bị thay hay xoá.

---

### User Story 2 - Xem nhiều dòng hơn trong lưới (Priority: P2)

Người đọc nhiều dữ liệu chuyển lưới sang Compact trong Settings. Mỗi dòng thấp hơn nên cùng một cửa sổ hiện được nhiều dòng hơn.
Người không đổi gì thì thấy lưới như cũ.

**Why this priority**: Có lợi hằng ngày cho người dùng chính, nhưng app vẫn dùng được khi chưa có.

**Independent Test**: Mở một bảng nhiều dòng, đổi Grid density sang Compact và đếm số dòng nhìn thấy.

**Acceptance Scenarios**:

1. **US2/AC1** **Given** người dùng chưa đổi cài đặt, **When** mở một kết quả, **Then** lưới có chiều cao dòng như hiện nay
   (Comfortable, 32 px).
2. **US2/AC2** **Given** một kết quả đang mở, **When** chọn Compact và bấm Save, **Then** các dòng cao 24 px ngay, không phải chạy lại câu lệnh,
   và dòng, ô đang chọn, thay đổi chờ lưu vẫn còn.
3. **US2/AC3** **Given** đã chọn Compact, **When** mở lại app, **Then** lưới vẫn là Compact.
4. **US2/AC4** **Given** lưới Compact có ô sửa được, **When** sửa một ô, **Then** ô nhập nằm gọn trong dòng và đọc được cả chữ.

---

### User Story 3 - Font riêng cho giao diện (Priority: P3)

Người dùng thấy nhãn, menu và nút bằng font monospace vừa rộng vừa khó đọc. Họ chọn một font khác cho giao diện. SQL và dữ liệu
trong lưới vẫn dùng font của editor để các cột thẳng hàng.

**Why this priority**: Là sở thích, và giao diện một font hiện nay là chủ ý.

**Independent Test**: Chọn font giao diện khác, xem nhãn đổi font còn editor và ô dữ liệu thì không.

**Acceptance Scenarios**:

1. **US3/AC1** **Given** người dùng chưa đổi cài đặt, **When** mở app, **Then** giao diện dùng cùng font với editor như hiện nay.
2. **US3/AC2** **Given** Settings đang mở, **When** chọn font giao diện "System" và bấm Save, **Then** nhãn, nút, menu và cây Explorer đổi ngay
   sang font của hệ điều hành.
3. **US3/AC3** **Given** font giao diện khác font editor, **When** xem editor, ô dữ liệu và khối SQL trong hộp thoại, **Then** chúng
   vẫn dùng font của editor.
4. **US3/AC4** **Given** đã chọn font giao diện, **When** mở lại app, **Then** lựa chọn vẫn còn.

### Edge Cases

- **EC1** File được chọn có dấu cách, dấu tiếng Việt hoặc ký tự đặc biệt trong đường dẫn: kết nối vẫn mở đúng file đó.
- **EC2** Cỡ chữ giao diện lớn đến mức dòng 24 px không đủ chỗ: dòng cao thêm vừa đủ để chữ không bị cắt.
- **EC3** Font đã lưu không còn trên máy: app dùng font mặc định và vẫn đọc được, không báo lỗi khi khởi động.
- **EC4** File cài đặt của bản cũ chưa có các mục mới: app mở với giá trị mặc định và giữ mọi cài đặt khác.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Form SQLite MUST có nút Browse… mở hộp thoại chọn một file có sẵn và điền đường dẫn vào ô File.
- **FR-002**: Huỷ hộp thoại chọn file MUST không đổi gì trong form.
- **FR-003**: Người dùng MUST vẫn gõ được đường dẫn bằng tay, kể cả đường dẫn bắt đầu bằng `~/` và file chưa tồn tại.
- **FR-004**: Ví dụ trong ô URL MUST theo loại database đang chọn, cho mọi loại mà form cung cấp, và là URL mà app đọc được.
- **FR-005**: Settings MUST có mục Grid density gồm Comfortable (mặc định, dòng 32 px) và Compact (dòng 24 px).
- **FR-006**: Đổi mật độ MUST áp dụng ngay khi lưu cho mọi lưới kết quả đang mở mà không mất dữ liệu, vùng chọn hay thay đổi chờ lưu.
- **FR-007**: Settings MUST có mục font giao diện gồm "Same as editor" (mặc định), "System" và các font có trên máy.
- **FR-008**: Đổi font giao diện MUST không đổi font của editor, ô dữ liệu và khối SQL.
- **FR-009**: Cả hai cài đặt MUST được lưu và có hiệu lực ở lần mở sau.

### Key Entities

- **Cài đặt giao diện**: thêm mật độ lưới và font giao diện vào các mục đã có (theme, cỡ chữ, font editor).

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Người dùng kết nối được một file SQLite có sẵn mà không gõ ký tự nào.
- **SC-002**: Với cùng một cửa sổ, Compact hiện nhiều hơn Comfortable ít nhất 30% số dòng.
- **SC-003**: 100% loại database trong form có ví dụ URL đúng dạng của loại đó.
- **SC-004**: Người dùng cũ mở bản mới mà không đổi cài đặt thì lưới và font không khác bản trước.

## Assumptions

- Mặc định giữ nguyên giao diện hiện nay; hai tuỳ chọn mới là để người dùng tự bật.
- Compact chỉ đổi lưới kết quả và data view, không đổi cây Explorer, danh sách hay các nút.
- Dòng tiêu đề của lưới giữ chiều cao hiện nay vì có tên cột và kiểu dữ liệu.
- Tạo một file SQLite mới bằng hộp thoại nằm ngoài phạm vi; gõ đường dẫn mới vẫn tạo được như trước.
- Không kèm thêm font mới vào app.

## Checks *(mandatory)*

- **Data and permissions**: Chỉ ghi file cài đặt của người dùng. Lưu hỏng thì Settings báo lỗi thay vì hiện "Saved" (lỗi có sẵn, sửa riêng với id `BUG-settings-save`). Không ghi vào database.
- **States**: Nút Browse… bị khoá khi hộp thoại đang mở, nên không mở được hai hộp thoại. Hệ điều hành không mở được hộp thoại thì
  form báo lỗi và người dùng gõ đường dẫn.
- **Compatibility**: File cài đặt cũ vẫn đọc được. Kết nối đã lưu không đổi.

## Rowlens Checks *(mandatory)*

- **Databases**: Browse… chỉ có ở SQLite. Ví dụ URL có ở mọi loại, gồm các server tương thích. Mật độ và font không phụ thuộc
  database.
- **Data safety**: Not affected: không có thao tác ghi nào vào database.
- **UI states**: Ở cửa sổ 800×500, ô File thu hẹp còn nút Browse… luôn thấy đủ; form Settings vẫn cuộn được.
- **SPEC.md**: Sửa CONN-01 và CONN-04, thêm GRID-22 (mật độ lưới), thêm hai dòng vào bảng cài đặt mặc định.
