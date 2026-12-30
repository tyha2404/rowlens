# Rowlens: Đặc tả tính năng hiện có

> Phiên bản ứng dụng: **1.7.0**, gồm các bản sửa lỗi ở mục 17 · Cập nhật: 2026-12-28
>
> Tài liệu mô tả những gì **mã nguồn đang làm**, không phải kế hoạch. Kế hoạch nằm ở
> [docs/SPEC-remaining-sprints.md](docs/SPEC-remaining-sprints.md).
>
> Nội dung được lập bằng cách đọc mã nguồn. Chỉ những mục ghi rõ ở mục 17 là đã được kiểm chứng khi chạy. Lỗi đã sửa
> và giới hạn còn lại ghi ở [mục 17](#17-sai-lệch-và-lỗi-đã-biết).

## Mục lục

1. [Tổng quan](#1-tổng-quan)
2. [CSDL hỗ trợ và ma trận khả năng](#2-csdl-hỗ-trợ-và-ma-trận-khả-năng)
3. [Kết nối (CONN)](#3-kết-nối-conn)
4. [Nhập kết nối từ công cụ khác (IMPC)](#4-nhập-kết-nối-từ-công-cụ-khác-impc)
5. [Explorer (EXP)](#5-explorer-exp)
6. [Console SQL (CON)](#6-console-sql-con)
7. [Hỗ trợ viết SQL (SQL)](#7-hỗ-trợ-viết-sql-sql)
8. [Lưới kết quả và sửa dữ liệu (GRID)](#8-lưới-kết-quả-và-sửa-dữ-liệu-grid)
9. [An toàn dữ liệu (SAFE)](#9-an-toàn-dữ-liệu-safe)
10. [Lịch sử và truy vấn đã lưu (HIST)](#10-lịch-sử-và-truy-vấn-đã-lưu-hist)
11. [Thiết kế schema (SCH)](#11-thiết-kế-schema-sch)
12. [Công cụ dữ liệu (DATA)](#12-công-cụ-dữ-liệu-data)
13. [Dashboard máy chủ (DASH)](#13-dashboard-máy-chủ-dash)
14. [Trợ lý AI (AI)](#14-trợ-lý-ai-ai)
15. [Ứng dụng, cài đặt và cập nhật (APP)](#15-ứng-dụng-cài-đặt-và-cập-nhật-app)
16. [Lưu trữ và bảo mật (SEC)](#16-lưu-trữ-và-bảo-mật-sec)
17. [Sai lệch và lỗi đã biết](#17-sai-lệch-và-lỗi-đã-biết)
18. [Ngoài phạm vi hiện tại](#18-ngoài-phạm-vi-hiện-tại)

---

## 1. Tổng quan

Rowlens là ứng dụng desktop native để làm việc với CSDL, viết bằng Rust, giao diện dùng GPUI. Ứng dụng
chạy trên macOS (Apple Silicon và Intel), Linux và Windows.

**Quy ước**

- Mỗi yêu cầu có mã riêng (ví dụ `CON-03`) để dẫn chiếu trong issue, test và commit.
- `Ctrl` trong tài liệu là `Cmd` trên macOS, trừ khi ghi khác.
- "CSDL SQL" gồm PostgreSQL, MySQL, SQL Server, SQLite và các sản phẩm tương thích.

**Thuật ngữ**

| Từ | Nghĩa |
|---|---|
| Sản phẩm | Loại CSDL người dùng chọn trong form (13 loại) |
| Driver | Phần nói chuyện với server (6 loại); nhiều sản phẩm dùng chung một driver |
| Console | Tab soạn và chạy câu lệnh, có phiên kết nối riêng |
| Data view | Tab mở từ một bảng: lưới dữ liệu với ô `WHERE` và `ORDER BY` |
| Thay đổi chờ lưu | Sửa đổi trên lưới chưa gửi xuống CSDL |

**Mã nguồn theo mảng**

| Mảng | Crate chính |
|---|---|
| Kết nối, driver, SSH, TLS | `rowlens-core`, `rowlens-drivers`, `rowlens-import` |
| Đọc schema, DDL | `rowlens-introspect`, `rowlens-meta` |
| Xử lý SQL | `rowlens-sql` |
| Nhập, xuất, chuyển, so sánh, báo cáo | `rowlens-transfer`, `rowlens-export`, `rowlens-compare`, `rowlens-report` |
| Sơ đồ, AI, cập nhật, cấu hình | `rowlens-diagram`, `rowlens-ai`, `rowlens-updater`, `rowlens-config` |
| Giao diện | `rowlens-app` |

---

## 2. CSDL hỗ trợ và ma trận khả năng

### 2.1 Sản phẩm

| Sản phẩm | Driver | Cổng mặc định | SSL mặc định |
|---|---|---|---|
| PostgreSQL | PostgreSQL | 5432 | `prefer` |
| CockroachDB | PostgreSQL | 26257 | `prefer` |
| YugabyteDB | PostgreSQL | 5433 | `prefer` |
| TimescaleDB | PostgreSQL | 5432 | `prefer` |
| Supabase, Neon | PostgreSQL | 5432 | `require` |
| MySQL / MariaDB | MySQL | 3306 | `prefer` |
| TiDB | MySQL | 4000 | `prefer` |
| PlanetScale | MySQL | 3306 | `require` |
| SQL Server / Azure SQL | SQL Server | 1433 | `prefer` |
| SQLite | SQLite | không có | không có |
| MongoDB | MongoDB | 27017 | `disable` |
| Redis | Redis | 6379 | `disable` |

CockroachDB, YugabyteDB và TiDB được nhận ra từ chuỗi phiên bản của server, kể cả khi kết nối được lưu là
PostgreSQL hoặc MySQL thường.

### 2.2 Ma trận khả năng

✓ có · ✗ không có · ◐ có giới hạn (xem ghi chú hoặc mục 17)

| Khả năng | PostgreSQL | MySQL | SQL Server | SQLite | MongoDB | Redis |
|---|---|---|---|---|---|---|
| Chạy lệnh, xem lưới kết quả | ✓ | ✓ | ✓ | ✓ | ✓ lệnh JSON | ✓ lệnh kiểu `redis-cli` |
| Transaction thủ công | ✓ | ✓ | ✓ | ✓ | ✗ | ✗ |
| Tham số truy vấn | ✓ | ✓ | ✓ | ✓ | ✗ | ✗ |
| Gợi ý code, kiểm tra SQL | ✓ | ✓ | ✓ | ✓ | ✗ | ✗ |
| EXPLAIN | ✓ | ✓ | ✗ | ✓ | ✗ | ✗ |
| EXPLAIN ANALYZE (chạy thật) | ✓ | ✗ | ✗ | ✗ | ✗ | ✗ |
| Sửa dữ liệu trên lưới | ✓ | ✓ | ✓ | ✓ | ✗ | ✗ |
| Read-only được cưỡng chế | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Table designer, DDL viewer, ER diagram | ✓ | ✓ | ✓ | ✓ | ✗ | ✗ |
| Query builder | ✓ | ✓ | ✓ | ✓ | ✗ | ✗ |
| Import, Data Transfer | ✓ | ✓ | ✓ | ✓ | ✗ | ✗ |
| Dump, Restore | ✓ | ✓ | ✓ | ✓ | ✗ | ✗ |
| Schema Compare, Data Compare | ✓ | ✓ | ✓ | ✓ | ✗ | ✗ |
| Dashboard | ✓ | ✓ | ✓ | ◐ | ✗ | ✗ |
| Huỷ truy vấn | ✓ | ✓ | ✓ | ✓ | ◐ chỉ ngừng chờ | ✓ |
| Kết thúc phiên trên server (Force stop) | ✓ | ✓ | ✓ | ✗ | ✗ | ✓ |

---

## 3. Kết nối (CONN)

### 3.1 Form kết nối

- **CONN-01** Mọi loại đều có: URL kèm nút "Fill form", tên, loại, database (là file với SQLite, là số với
  Redis), môi trường (Development, Staging, Production), nhóm, read-only. SQLite có nút **Browse…** để chọn file; đường dẫn gõ tay
  được bắt đầu bằng `~/`.
- **CONN-02** Loại qua mạng có thêm: host, cổng, user, mật khẩu, "Remember password", SSL mode, chứng chỉ CA,
  SSH tunnel. Timeout chỉ hiện khi driver áp dụng được (bảng ở 3.2). PostgreSQL có thêm idle transaction timeout và "Show all databases".
- **CONN-03** Mặc định: nhớ mật khẩu bật, read-only tắt, hiện mọi database bật.
- **CONN-04** Chọn loại sẽ điền sẵn cổng và SSL mode, và gợi ý user, database cùng ví dụ URL của loại đó.
- **CONN-05** Kiểm tra trước khi lưu:
  - phải có host (hoặc file với SQLite); cổng và timeout phải là số nguyên;
  - file CA phải tồn tại khi dùng `verify-ca` hoặc `verify-full`;
  - SSH cần host và user, và cần file khoá tồn tại nếu dùng khoá; SQLite không dùng được SSH;
  - SQL Server cần user; database của Redis phải là số từ 0 trở lên.
- **CONN-06** URL chấp nhận các tên khác như `postgresql`, `mariadb`, `mssql`, `mongo`. Không nhận
  `mongodb+srv` và `rediss`.
- **CONN-07** "Test Connection" hiện phiên bản server, thời gian, đường đi SSH và host key mới nếu có.
- **CONN-08** "Save & Connect" luôn lưu trước rồi mới kết nối. Xoá cần bấm lần thứ hai và cảnh báo nếu đang có
  transaction mở. Có thể nhân bản kết nối, bản sao có tên kèm "(copy)" và giữ mật khẩu đã lưu.
- **CONN-09** Kết nối đang mở nhưng chưa lưu nằm ở nhóm riêng và lưu được mà không mất phiên.

### 3.2 Vòng đời

- **CONN-10** Mở được nhiều kết nối cùng lúc.
- **CONN-11** Kết nối qua mạng không nhớ mật khẩu sẽ hỏi lại mật khẩu mỗi lần kết nối.
- **CONN-12** Ngắt kết nối khi có transaction mở phải xác nhận "Roll back and disconnect".
- **CONN-13** Tự kết nối lại: kiểm tra thụ động mỗi 5 giây (MySQL và SQL Server thêm ping mỗi 15 giây), tối đa 12 lần thử, tạm dừng khi console đang trong
  transaction. Lần kết nối đầu bị lỗi thì không tự thử lại.
- **CONN-14** `ROWLENS_DATABASE_URL` kết nối ngay khi mở mà không lưu. Nếu đã có kết nối lưu tới cùng nơi thì dùng
  kết nối đó.
- **CONN-15** Timeout kết nối 10 giây (đổi được bằng tuỳ chọn `connect_timeout` trong URL); SQLite chờ file bận 5 giây.
- **CONN-16** Kết nối Production mặc định có lock timeout 10 giây và idle transaction timeout 900 giây, không
  giới hạn thời gian câu lệnh. Giá trị `0` là tắt.

Mức áp dụng của các timeout trong form:

| | PostgreSQL | MySQL | SQL Server | MongoDB, Redis |
|---|---|---|---|---|
| Query | ✓ | ✓ (MySQL: chỉ `SELECT`) | ✗ | ✗ |
| Lock | ✓ | ✓ | ✓ | ✗ |
| Idle transaction | ✓ | ✗ | ✗ | ✗ |

### 3.3 TLS

| Mode | PostgreSQL, MySQL | SQL Server | MongoDB, Redis |
|---|---|---|---|
| `disable` | Không mã hoá | Không mã hoá | Không mã hoá |
| `prefer` | TLS nếu server hỗ trợ, không xác minh | Mã hoá, tin mọi chứng chỉ | Không mã hoá |
| `require` | TLS, không xác minh | TLS, không xác minh | TLS, không xác minh |
| `verify-ca` | Xác minh CA | Như `verify-full` | Như `verify-full` |
| `verify-full` | Xác minh CA và host | Xác minh CA và host | Xác minh CA và host |

### 3.4 SSH tunnel

- **CONN-20** Đăng nhập bằng SSH agent, mật khẩu, hoặc file khoá (có thể kèm passphrase).
- **CONN-21** Jump host nhập dạng `[user@]host[:port]`, cách nhau bằng dấu phẩy hoặc khoảng trắng, đi qua theo thứ tự.
- **CONN-22** Host key được đối chiếu với `~/.ssh/known_hosts` rồi tới `known_hosts` riêng của Rowlens. Key đã đổi
  thì từ chối. Host mới mặc định được tin và ghi nhớ; tắt được trong Settings.
- **CONN-23** Tunnel nghe ở cổng ngẫu nhiên trên `127.0.0.1`, keepalive 30 giây, timeout kết nối 15 giây. Tunnel bị
  đứt sẽ được mở lại cho phiên kế tiếp.

---

## 4. Nhập kết nối từ công cụ khác (IMPC)

- **IMPC-01** Mở từ File ▸ Import Connections… hoặc nút Import… trong form.
- **IMPC-02** Tự tìm trên máy: các IDE JetBrains (DataGrip…), DBeaver, pgAdmin, TablePlus, Valentina Studio,
  Beekeeper Studio, DbGate, MySQL Workbench, Azure Data Studio, VS Code (và Insiders, VSCodium, Cursor), Sequel Ace,
  Sequel Pro, MongoDB Compass, Robo 3T, RedisInsight, RESP.app, `.pgpass`, `.pg_service.conf`.
- **IMPC-03** Nhập từ file hoặc dán: Navicat `.ncx`, HeidiSQL `portable_settings.txt`, danh sách URL.
- **IMPC-04** Lấy host, cổng, database, user, TLS, và SSH nếu công cụ gốc có. Read-only chỉ lấy được từ DBeaver,
  Beekeeper và DbGate. Mục có nhiều host thì giữ host đầu.
- **IMPC-05** Mật khẩu:
  - lấy được nếu công cụ gốc có lưu: DBeaver, Valentina, Beekeeper, DbGate, Navicat, HeidiSQL, Robo 3T, RESP.app,
    `.pgpass`, `.pg_service.conf`, URL; RedisInsight nếu lưu dạng rõ;
  - không lấy được: TablePlus, Sequel Ace/Pro, pgAdmin; DataGrip và Compass chỉ khi mật khẩu nằm trong URL.
- **IMPC-06** Tên chứa từ `prod` hoặc `production` được đánh dấu Production.
- **IMPC-07** Trùng lặp xét theo driver, host, cổng, user và database. Kết nối giống nhau từ nhiều công cụ gộp một
  dòng. Mục đã lưu có nhãn "already saved" và không được chọn sẵn, nhưng vẫn chọn tay được.

---

## 5. Explorer (EXP)

- **EXP-01** Một cây cho mọi kết nối đã lưu: nhóm → kết nối → database → schema → loại đối tượng → đối tượng → cột và
  partition.
- **EXP-02** Loại đối tượng: bảng, view, trigger cho mọi CSDL SQL; function và procedure trừ SQLite; materialized view
  và sequence chỉ PostgreSQL; partition ở PostgreSQL và MySQL. MongoDB có collection và view, Redis có key (tối đa 1.000).
- **EXP-03** Tải dần: khi kết nối chỉ tải danh sách schema và schema hiện tại, phần còn lại tải khi mở ra. Database khác
  của PostgreSQL và SQL Server mở phiên riêng khi được mở lần đầu.
- **EXP-04** Tìm kiếm luôn hiện, không phân biệt hoa thường, hiểu `schema.table`, tô phần khớp và đếm kết quả. Enter mở
  bảng đầu tiên, hoặc chọn database, hoặc kết nối; Esc xoá. Database đang ẩn vẫn tìm được. Khi có nhiều database,
  chỉ tìm bảng trong các schema đã tải.
- **EXP-05** Thanh công cụ: New connection, Locate, bộ lọc database (luôn còn ít nhất một), Collapse all, Refresh.
- **EXP-06** Nhấp đúp vào bảng để mở, vào kết nối đang ngắt để kết nối. Nhấp đơn vào bảng chuyển tới tab đã mở của nó.
- **EXP-07** Menu chuột phải:

| Đối tượng | Mục |
|---|---|
| Kết nối | New Console, Refresh, hiện mọi database hoặc chỉ mặc định, lọc database, Connect/Disconnect, Edit |
| Database | New Console, New table, Dashboard, ER Diagram, Query Builder, Dump, Restore, Import, Refresh, Hide |
| Schema | Như database, trừ New Console, Dashboard và Hide |
| Bảng | Open, View DDL, Generate SQL (4 loại), Export all rows, Import, Dump, Copy name, Edit, Drop, Refresh |
| View | Như bảng, trừ Import, Dump, Edit; Generate SQL chỉ có SELECT |
| Routine, sequence, trigger | View DDL, Copy name |
| Cột | Copy name |
| Đối tượng MongoDB, Redis | Open, Copy name, Refresh |

- **EXP-08** Drop áp dụng cho bảng, view và materialized view. Hộp thoại hiện SQL và bắt gõ đúng tên đối tượng ở mọi
  môi trường; bị chặn trên kết nối read-only.
- **EXP-09** Có trạng thái rỗng (kèm nút tạo và nhập kết nối), đang tải, lỗi và không có kết quả tìm kiếm. Chấm xanh là
  đã kết nối, chấm đỏ là lỗi. Khi `connections.toml` có mà không đọc được thì báo lỗi kèm Retry và Show file, không hiện
  như danh sách rỗng; trong lúc đó không lưu được kết nối nào và file cũ không bị ghi đè.
- **EXP-10** Nút thao tác nhanh khi rê chuột nằm trên phần cuối của tên, không che badge phía sau: số lượng, trạng thái lỗi,
  RO, môi trường.

---

## 6. Console SQL (CON)

### 6.1 Chạy câu lệnh

- **CON-01** `Ctrl+Enter` chạy vùng chọn, hoặc câu lệnh tại con trỏ. `Ctrl+Shift+Enter` chạy cả script và dừng ở lỗi đầu
  tiên, có báo số câu bị bỏ qua.
- **CON-02** Tách câu hiểu dollar quote, thân routine, `DELIMITER` của MySQL và `GO` của T-SQL (bỏ qua số lần lặp).
- **CON-03** Tham số `?`, `:name`, `$1`, `$name`, `${name}` được hỏi giá trị qua hộp thoại và gửi dạng bind. Giá trị
  được nhớ theo tab, trong bộ nhớ.
- **CON-04** Kết quả về theo lô 500 dòng, tối đa 30 tab kết quả mỗi lần chạy. Giữ tối đa 100.000 dòng trong bộ nhớ
  (đổi được, `0` là không giới hạn).
- **CON-05** Tab Output ghi từng câu lệnh với trạng thái, số dòng và thời gian; chữ chọn và chép được.
- **CON-06** Khi lỗi, từ gây lỗi được bôi chọn trong editor và báo dòng, cột nếu xác định được.
- **CON-07** `Ctrl+.` huỷ; nút Cancel chỉ hiện khi đang chạy. Sau 3 giây chưa dừng thì hiện "Force stop": bỏ phiên và kết thúc nó trên server.
- **CON-08** DDL chạy thành công sẽ làm mới metadata.

### 6.2 Transaction

- **CON-10** Có hai chế độ "Tx: Auto" (mặc định) và "Tx: Manual". Kết nối Production bắt đầu ở Manual. Đổi được chế độ khi
  không có transaction mở.
- **CON-11** Ở Manual, lệnh mở transaction chỉ được gửi ngay trước câu ghi đầu tiên; câu đọc không mở transaction.
- **CON-12** `Ctrl+Alt+Enter` commit, `Ctrl+Alt+Backspace` rollback. `BEGIN`, `COMMIT`, `ROLLBACK`, `SAVEPOINT` gõ tay cũng
  được theo dõi. Hai nút Commit và Rollback chỉ hiện khi có transaction mở.
- **CON-13** Nhãn "TRANSACTION OPEN" hiện thời gian đã mở. Quá 5 phút (đổi được, `0` là tắt) thì cảnh báo một lần và
  nhãn chuyển đỏ.
- **CON-14** MongoDB và Redis luôn ở Auto: mỗi lệnh có hiệu lực ngay.
- **CON-15** Mất kết nối thì lần chạy sau tự kết nối lại và báo transaction đang mở đã bị rollback.

### 6.3 Tab và phiên

- **CON-20** Mỗi console có phiên riêng, mở khi chạy lần đầu. Không đổi được database khi đang chạy hoặc đang trong
  transaction.
- **CON-21** Tab được tự lưu 800 ms sau mỗi thay đổi và khi thoát: tiêu đề, SQL, database, bảng, bộ lọc, kết nối, thứ tự.
  Không lưu: kết quả, thay đổi chờ lưu, transaction, giá trị tham số, chế độ Tx.
- **CON-22** SQL của console đã đóng được giữ làm nháp theo kết nối và database (tối đa 200) và hiện lại ở console trống
  kế tiếp của đúng nơi đó.
- **CON-23** Đóng tab hoặc thoát ứng dụng phải xác nhận nếu có transaction mở hoặc thay đổi chưa lưu.
- **CON-24** Console, bảng và công cụ nằm chung một dãy tab: tab mới mở ở cuối bên phải; kéo thả hoặc
  `Ctrl+Shift+PageUp/PageDown` (cả trên macOS) đưa một tab tới bất kỳ chỗ nào. Đóng tab đang xem thì hiện tab bên trái
  nó; đóng tab khác thì tab đang xem giữ nguyên. Giữ tab đang kéo ở gần mép thì dãy tab tự cuộn.
- **CON-25** Tab công cụ mở lại đúng chỗ ở lần chạy sau, trừ tab bảng mới và tab của kết nối chưa lưu. Nội dung chỉ được dựng khi
  tab được xem và kết nối của nó đã mở; trước đó tab có nút Connect. Không lưu: những gì đã nhập trong tab và kết quả.

---

## 7. Hỗ trợ viết SQL (SQL)

- **SQL-01 Gợi ý code:** cột (kèm kiểu và khoá chính), alias, CTE, bảng, view, schema, hàm, từ khoá theo dialect, snippet.
  Tối đa 300 mục. Tự bật khi gõ (tắt được) hoặc bằng `Ctrl+Space` / `Alt+Space`. Theo khoá ngoại của các schema đã tải:
  - Sau `JOIN`: bảng liên quan (cả hai chiều) đứng đầu, bảng gần con trỏ trước; chọn thì chèn bảng, alias và `ON` đầy đủ.
    Alias là chữ cái đầu mỗi từ, thêm số nếu trùng hoặc là từ khoá. Không có sau `CROSS JOIN` và `NATURAL JOIN`.
  - Ngay sau `ON`: điều kiện nối hoàn chỉnh đứng đầu.
  - Chỉ xét các bảng cùng mệnh đề `FROM` và trước con trỏ; với `FROM a, b JOIN` thì chỉ xét `b`. Không đoán quan hệ theo tên cột, không gợi ý `USING`.
- **SQL-02 Snippet:** có sẵn `sel`, `ins`, `upd`, `join`. `snippets.toml` thêm hoặc ghi đè, đọc một lần mỗi lần mở ứng dụng.
- **SQL-03 Kiểm tra khi gõ** (300 ms sau khi ngừng gõ):

| Kiểm tra | Mức | Sửa nhanh |
|---|---|---|
| Ngoặc không khớp, dấu phẩy thừa trước `FROM` | Lỗi | không |
| Bảng không tồn tại | Lỗi | không |
| Cột không tồn tại | Lỗi | không |
| `UPDATE`/`DELETE` thiếu `WHERE` | Cảnh báo | không |
| `INSERT … SELECT *` | Cảnh báo | không |
| Alias trùng | Cảnh báo | không |
| Cột mơ hồ | Cảnh báo | không |
| So sánh `= NULL` | Cảnh báo | Đổi thành `IS NULL` / `IS NOT NULL` |

- **SQL-04** `Alt+Enter` còn có: mở rộng `*`, thêm tên bảng cho cột, định dạng câu lệnh.
- **SQL-05** `Shift+F6` đổi tên alias bảng hoặc CTE trong phạm vi câu lệnh.
- **SQL-06 Định dạng** (`Ctrl+Alt+L`) vùng chọn hoặc cả editor. Tuỳ chọn: kiểu chữ từ khoá (mặc định HOA), thụt lề (mặc
  định 4), dấu phẩy đầu dòng (mặc định tắt).
- **SQL-07 EXPLAIN:** `Ctrl+E` xem kế hoạch dạng cây với cost, số dòng, thời gian; node từ 50% cost lớn nhất tô đỏ; xem được
  bản gốc. `Ctrl+Shift+E` chạy ANALYZE thật chỉ trên PostgreSQL và luôn rollback; MySQL và SQLite hiện kế hoạch thường.

---

## 8. Lưới kết quả và sửa dữ liệu (GRID)

### 8.1 Xem

- **GRID-01** Cỡ trang: 100, 500, 1.000, 5.000 hoặc All. Data view luôn phân trang ở server, mặc định 500 dòng. Kết quả
  console bắt đầu không phân trang và chuyển sang server khi chọn cỡ trang. Khi chưa có dòng nào, data view báo đang kết
  nối, đang tải hoặc chưa kết nối.
- **GRID-02** Phân trang theo khoá chính nếu biết khoá và không có thứ tự riêng, nếu không thì dùng OFFSET.
- **GRID-03** Lọc cột bằng danh sách giá trị (tối đa 1.000 giá trị đã tải) hoặc 14 phép: chứa, không chứa, =, ≠, bắt đầu
  bằng, kết thúc bằng, <, ≤, >, ≥, NULL, khác NULL, đường dẫn JSON, mảng có phần tử.
- **GRID-04** Lọc và sắp xếp chạy ở server khi đang phân trang server, nếu không thì chạy trên dữ liệu đã tải. Ô "Filter
  rows…" luôn chỉ lọc dữ liệu đã tải.
- **GRID-05** Menu ô: lọc theo hoặc loại giá trị này, mở dòng được tham chiếu, xem các dòng tham chiếu tới dòng này.
- **GRID-06** JSON và mảng hiện dạng cây. Dữ liệu nhị phân hiện hex, tối đa 64 KiB, chỉ đọc.

### 8.2 Sửa

- **GRID-10** Chỉ sửa được khi kết nối không read-only và truy vấn là `SELECT` từ đúng một bảng, có đủ khoá chính, mọi cột
  là cột thật và không lặp. Không sửa được khi có JOIN, UNION, GROUP BY, HAVING, DISTINCT, WITH, subquery hoặc view. Lý do
  hiện ở tooltip "Read-only".
- **GRID-11** Sửa ô bằng `F2` hoặc nhấp đúp; `Esc` huỷ. JSON và mảng sửa trong panel có kiểm tra cú pháp. Có nút nhanh:
  true/false, Now, Today, New UUID, NULL.
- **GRID-12** Thêm, nhân bản (bỏ trống khoá chính), xoá, khôi phục, đặt NULL, hoàn tác từng dòng hoặc tất cả. Thao tác áp dụng
  cho mọi dòng đang chọn.
- **GRID-13** Xem trước SQL rồi lưu bằng "Submit" hoặc `Ctrl+S`.
- **GRID-14** Thứ tự lưu: xoá, sửa, thêm. Chạy trong transaction riêng và commit ngay, kể cả ở Tx: Manual; nếu đang có
  transaction mở thì dùng savepoint. Lỗi bất kỳ sẽ hoàn tác tất cả và giữ nguyên thay đổi chờ lưu.
- **GRID-15** Mỗi câu lệnh phải tác động đúng 1 dòng, nếu không thì báo xung đột. Mặc định còn so cả giá trị cũ để phát hiện
  người khác đã sửa (tắt được).
- **GRID-16** Không cho phân trang, lọc hay sắp xếp ở server khi còn thay đổi chờ lưu.

### 8.3 Sao chép và dán

- **GRID-20** Copy ô, vùng (TSV) hoặc cột. "Copy as": CSV, TSV, JSON, JSON Lines, SQL INSERT, Markdown, XML, HTML.
- **GRID-21** Dán dòng từ Excel (TSV): bỏ qua dòng tiêu đề trùng tên cột, ô trống lấy giá trị mặc định, thừa ô thì báo lỗi.
  Dòng dán chỉ là thay đổi chờ lưu.
- **GRID-22** Mật độ lưới chọn trong Settings: Comfortable (dòng 32 px, mặc định) hoặc Compact (24 px, cao thêm khi cỡ chữ lớn).
  Lưu là đổi ngay mọi lưới đang mở; vùng chọn và thay đổi chờ lưu vẫn còn, câu lệnh không chạy lại.

---

## 9. An toàn dữ liệu (SAFE)

- **SAFE-01 Lệnh nguy hiểm** phải xác nhận (tắt được trong Settings):
  - SQL: `UPDATE`/`DELETE` không `WHERE`, `DROP`, `TRUNCATE`, `ALTER … DROP`;
  - Redis: `FLUSHALL`, `FLUSHDB`, `SHUTDOWN`, `DEBUG`, `REPLICAOF`, `SLAVEOF`, `MIGRATE`, `CONFIG` (trừ `GET`);
  - MongoDB: `drop`, `dropDatabase`, `dropIndexes`, xoá/sửa với bộ lọc rỗng, `aggregate` có `$out`/`$merge`.
- **SAFE-02** Vùng chọn cắt ngang một câu ghi luôn được cảnh báo.
- **SAFE-03 Production:** mọi câu ghi từ editor phải xác nhận, kèm số dòng `UPDATE`/`DELETE` sẽ tác động (đếm tối đa 10
  giây). Hộp thoại đưa số dòng lên đầu và hiện câu lệnh một lần (nhiều câu thì có tổng và một dòng cho
  mỗi câu). Nếu câu đó cũng nguy hiểm thì phải gõ tên kết nối. Thanh công cụ của tab Production có nền và viền đỏ. Lưu lưới cũng phải xác nhận,
  và hộp thoại hiện đủ từng câu lệnh, kể cả `WHERE` (chỉ cắt giữa câu khi giá trị quá dài). Tắt được trong Settings.
- **SAFE-04** Trên MySQL, cảnh báo khi câu lệnh tự commit (DDL, `LOCK`…) sẽ chốt transaction đang mở.
- **SAFE-05 Read-only** cưỡng chế ở driver:

| Driver | Cách cưỡng chế |
|---|---|
| PostgreSQL | `default_transaction_read_only=on` |
| MySQL | `SET SESSION TRANSACTION READ ONLY` |
| SQLite | Mở file ở chế độ chỉ đọc |
| MongoDB | Danh sách lệnh cho phép; chặn `$out`, `$merge` |
| Redis | Chỉ lệnh server gắn cờ `readonly`, và `VIEW` |
| SQL Server | Phân tích câu lệnh, chỉ cho câu đọc |

  Với PostgreSQL và MySQL đây là mặc định của phiên, người dùng có thể tự đổi bằng câu lệnh. Ngoài ra giao diện chặn: sửa lưới,
  Drop, Apply của table designer, Import, Transfer, Schema Compare, Restore, và Cancel/Kill của dashboard. Đổi read-only hoặc môi
  trường của kết nối đang mở chỉ có hiệu lực sau khi kết nối lại; form nhắc điều này.
- **SAFE-06 Nhật ký thay đổi** ghi khi commit, bỏ khi rollback, kèm SQL hoàn tác. SQL hoàn tác mở trong console, không tự
  chạy.
  - Lưu từ lưới: luôn ghi giá trị trước và sau.
  - Câu lệnh trong console: chỉ `UPDATE`/`DELETE` một bảng, không JOIN, alias hay tham số, tối đa 1.000 dòng, có khoá chính.
- **SAFE-07** Lỗi khoá ngoại nêu tên ràng buộc và các bảng liên quan (PostgreSQL, MySQL, SQL Server), giữ nguyên thông báo gốc
  bên dưới.

---

## 10. Lịch sử và truy vấn đã lưu (HIST)

- **HIST-01** Lịch sử (`Ctrl+Alt+E`) giữ 5.000 câu lệnh gần nhất, bật mặc định. Tìm, lọc phạm vi, chép, chèn, chèn và
  chạy, xoá hết.
- **HIST-02** Nhật ký thay đổi giữ tối đa 5.000 mục và vẫn ghi khi lịch sử bị tắt.
- **HIST-03** Truy vấn đã lưu (`Ctrl+D`) có tên, thư mục, thẻ, kết nối và database. Lưu trùng tên thì thay thế; không có chức
  năng sửa riêng.

---

## 11. Thiết kế schema (SCH)

### 11.1 Table designer

- **SCH-01** Tạo hoặc sửa bảng: tên, comment, cột (tên, kiểu, mặc định, comment, nullable, PK, tự tăng), index, khoá ngoại,
  unique, check.
- **SCH-02** Kiểu cột chọn từ danh sách. Hành động ON DELETE/ON UPDATE của khoá ngoại có sẵn được giữ. SQLite không có ô comment.
- **SCH-03** Kiểm tra: phải có tên bảng và ít nhất một cột, tên cột không trùng, index và ràng buộc phải trỏ tới cột có thật.
- **SCH-04** SQL xem trước cập nhật trực tiếp: `CREATE` với bảng mới, `ALTER` với bảng cũ. Chép hoặc mở trong console được.
- **SCH-05** Apply hỏi xác nhận khi xoá cột hoặc khi là Production. Đổi tên cột giữ dữ liệu. Apply chạy trong một transaction, trừ MySQL chạy từng câu và giữ lại các câu đã chạy nếu lỗi.
- **SCH-06** Thay đổi SQLite không `ALTER` được sẽ dựng lại bảng: tạo bảng tạm, chép dữ liệu, đổi tên, tạo lại index và trigger.
- **SCH-07** Thêm cột NOT NULL không có mặc định sẽ tạo cột nullable kèm ghi chú bước tiếp theo.

### 11.2 DDL viewer

- **SCH-10** Xem DDL của bảng, view, materialized view, routine, trigger, sequence; chép hoặc mở trong console. DDL được **dựng
  lại từ metadata**, không phải nguyên văn của server.

### 11.3 ER diagram

- **SCH-20** Dựng sơ đồ từ một schema, lọc bảng theo tên (hỗ trợ `*`). Tự sắp theo chiều khoá ngoại, ký hiệu crow's foot, đánh
  dấu PK, FK và nullable.
- **SCH-21** Kéo bảng, kéo nền, zoom 0,08 đến 3,0, vừa khung, tự sắp lại, ẩn/hiện kiểu. Nhấp bảng để tô quan hệ của nó.
- **SCH-22** Xuất **SVG**. Lưu và mở bố cục bằng file `.rowlens-diagram` (thủ công).
- **SCH-23** Sơ đồ không sửa được schema.

### 11.4 Query builder

- **SCH-30** Dựng `SELECT` bằng chuột trên database mặc định của kết nối. Tự nối theo khoá ngoại; đổi được INNER, LEFT, RIGHT,
  FULL; bảng không nối thành CROSS JOIN.
- **SCH-31** Cột có alias, COUNT/SUM/AVG/MIN/MAX, sắp xếp, GROUP BY (tự động mặc định), DISTINCT, LIMIT. WHERE và HAVING lồng
  AND/OR hoặc viết SQL thô.
- **SCH-32** "Parse" dựng lại builder từ SQL. Phần không hỗ trợ (CTE, UNION, OFFSET, subquery trong FROM…) được liệt kê và giữ
  nguyên SQL của người dùng.
- **SCH-33** Preview tối đa 100 dòng. "Send to console" không tự chạy.

---

## 12. Công cụ dữ liệu (DATA)

Các công cụ này chỉ dành cho CSDL SQL. Đích của Transfer và hai bên so sánh có thể là kết nối hiện tại hoặc kết nối đã lưu.

### 12.1 Import

- **DATA-01** Một file mỗi lần: CSV, TSV, Excel/ODS (chọn sheet), JSON mảng, JSON Lines; nhận dạng theo phần mở rộng. Luôn coi
  dòng đầu là tiêu đề; CSV chỉ dùng dấu phẩy.
- **DATA-02** Xem trước 100 dòng và đoán kiểu từ các dòng đó. Cột tự khớp theo tên, bỏ qua được từng cột, chọn được phép chuyển
  kiểu.
- **DATA-03** Ghi vào bảng có sẵn hoặc tạo bảng mới với `CREATE TABLE` sửa được.
- **DATA-04** Chế độ: thêm (mặc định), xoá dòng cũ trước (`DELETE`), upsert theo khoá.
- **DATA-05** Lỗi: dừng và hoàn tác tất cả (mặc định), hoặc bỏ qua dòng lỗi, có danh sách và lưu ra CSV.
- **DATA-06** Toàn bộ dữ liệu nạp trong một transaction. Lô mặc định 1.000 dòng; mỗi `INSERT` tối đa 500 dòng.
- **DATA-07** Có preset. Đích Production phải xác nhận.

### 12.2 Export và báo cáo

- **DATA-10** "Export all rows…" chỉ nhận một câu đọc, chạy lại truy vấn ở phiên mới và ghi theo luồng, có tiến độ và huỷ. Định dạng: CSV, TSV, Excel,
  JSON, JSON Lines, SQL INSERT, SQL upsert, Markdown, XML, HTML. Tuỳ chọn dấu phân cách, chữ thay NULL, tiêu đề, gzip (trừ
  Excel). Huỷ hoặc lỗi không để lại file dở.
- **DATA-11** Xuất nhanh các dòng đã chọn hoặc đã tải từ lưới, thêm SQL UPDATE khi kết quả sửa được.
- **DATA-12** Báo cáo PDF hoặc HTML in được, từ **các dòng đã tải**. Khổ A4, tự xoay ngang khi trên 6 cột, có số trang và SQL.
- **DATA-13** Excel tự sang sheet mới ở 1.048.576 dòng.

### 12.3 Data Transfer

- **DATA-20** Chép nhiều bảng từ kết nối hiện tại sang kết nối khác, kể cả khác loại CSDL. Nguồn trùng đích thì bị từ chối.
- **DATA-21** Tuỳ chọn: tạo bảng thiếu (bật), chép khoá ngoại (bật, chỉ cho bảng vừa tạo), xoá dòng cũ (tắt), 1–8 bảng cùng lúc
  (mặc định 1), số dòng mỗi lô (mặc định 1.000).
- **DATA-22** Thứ tự theo khoá ngoại, bảng cha trước. Mỗi bảng có transaction riêng, bảng lỗi không chặn bảng khác. Đối chiếu số
  dòng đọc và ghi.
- **DATA-23** Xoá dòng cũ luôn phải xác nhận và commit trước khi chép, nên không khôi phục được nếu chép lỗi.
- **DATA-24** Khác loại CSDL: kiểu được chuyển đổi, kiểu lạ thành text, không chép DEFAULT và CHECK. Đích SQLite không nhận khoá
  ngoại. Sequence PostgreSQL được đặt lại sau khi chép.
- **DATA-25** Dừng: hoàn tác bảng đang chép, giữ bảng đã xong. Có tiến độ từng bảng và preset (không chứa mật khẩu). Chỉ chép bảng,
  không chép view, routine, trigger.

### 12.4 Dump và Restore

- **DATA-30** Dump ra SQL bằng engine riêng: cấu trúc và dữ liệu (mặc định), chỉ cấu trúc, hoặc chỉ dữ liệu; chọn schema và bảng;
  gzip tuỳ chọn.
- **DATA-31** Thứ tự file: bảng, dữ liệu, khoá ngoại và sequence, view (chỉ khi chọn hết bảng). Không gồm trigger, routine, `CREATE
  SCHEMA`, `DROP`.
- **DATA-32** Huỷ dump không ghi file. Một số bảng lỗi thì vẫn ghi file không có chúng, kèm cảnh báo.
- **DATA-33** Restore chạy `.sql` hoặc `.sql.gz` theo luồng. "Run in transaction" bật, "Continue on error" tắt theo mặc định; bật cả
  hai thì mỗi câu có savepoint riêng.
- **DATA-35** Restore đọc được file của `pg_dump` (dạng text, gồm `COPY`), `mysqldump` (gồm `DELIMITER`) và script T-SQL có `GO`. Lệnh `\connect`,
  `\i`, `\copy` của psql bị từ chối.
- **DATA-34** Restore vào Production phải gõ tên database (với SQLite là tên file, không cần đường dẫn); bị chặn trên kết nối read-only.

### 12.5 So sánh

- **DATA-40 Schema Compare:** bảng, view, materialized view, sequence, routine, trigger, giữa hai kết nối hoặc với snapshot JSON.
  Chọn khác biệt, sinh script sửa được, có `-- WARNING` ở câu có thể mất dữ liệu; lưu, mở trong console, hoặc Apply (luôn xác nhận,
  xong tự so sánh lại). Mọi khác biệt được chọn sẵn, kể cả `DROP`.
- **DATA-41 Data Compare:** hai bảng theo khoá, đọc luồng theo lô 5.000. Giữ chi tiết tối đa 100.000 khác biệt (đổi được); vượt quá
  thì chỉ đếm và script được ghi là chưa đủ. Script lưu hoặc mở trong console, không có Apply.
- **DATA-42 SQL Diff:** so hai console hoặc hai đoạn dán vào, tô khác biệt theo từ, đổi bên, bỏ qua khoảng trắng.

---

## 13. Dashboard máy chủ (DASH)

- **DASH-01** Tự làm mới mỗi 2 giây (tắt được), giữ 60 mẫu.
- **DASH-02** Thẻ: phiên bản, uptime, số kết nối, cache hit ratio, transaction. Biểu đồ: phiên, transaction/giây, tuple/giây, block
  I/O/giây.
- **DASH-03** Tab Sessions, Locks, Prepared Xacts, Configuration, có ô lọc. Tối đa 200 dòng, riêng Configuration 1.000 và chỉ đọc.
- **DASH-04** Sessions có cây "ai đang chặn ai". Cancel và Kill có hộp thoại kèm SQL; ẩn trên read-only và SQLite.

| | PostgreSQL | MySQL | SQL Server | SQLite |
|---|---|---|---|---|
| Số liệu và biểu đồ | ✓ | ✓ | ✓ (không có số rollback) | phiên bản, dung lượng, journal mode |
| Sessions | ✓ | ✓ | ✓ | database đã gắn |
| Locks, Prepared | ✓ | ✓ | ✓ | ✗ |
| Configuration | ✓ | ✓ | ✓ | 7 PRAGMA |
| Cancel / Kill | cả hai | cả hai | chỉ Kill | ✗ |

---

## 14. Trợ lý AI (AI)

- **AI-01** Tắt mặc định. Mở bằng `Ctrl+I`.
- **AI-02** Nhà cung cấp và model mặc định; model và base URL đổi được:

| Nhà cung cấp | Model mặc định |
|---|---|
| Claude | `claude-opus-5-5` |
| Gemini | `gemini-2.5-flash` |
| Tương thích OpenAI | `gpt-4o` |
| Local (`http://localhost:11434`) | `qwen2.5-coder:7b` |

- **AI-03** Chế độ: hỏi/viết SQL, giải thích, sửa lỗi, tối ưu, rà soát an toàn Production, chuyển sang PostgreSQL/MySQL/SQLite.
- **AI-04 Dữ liệu gửi đi:**
  - luôn gửi: nội dung người dùng nhập, dialect, tên database, các lượt trước;
  - chỉ khi bật "Send the schema and the console statement" (mặc định bật): bảng, cột, kiểu, khoá, index, default, CHECK, comment, và
    4.000 ký tự đầu của câu lệnh trong console;
  - **không bao giờ đính kèm kết quả truy vấn.**
- **AI-05** Bị chặn trên kết nối Production, trừ khi cho phép trong Settings.
- **AI-06** Giới hạn ngữ cảnh: 300 bảng, 30.000 ký tự schema. Database lớn thì chọn bảng liên quan theo từ khoá (cả tiếng Việt) và khoá
  ngoại.
- **AI-07** Trả lời theo luồng, có Stop và Retry. SQL trả về được gắn nhãn chỉ đọc hoặc có ghi, và báo lỗi cú pháp, bảng hoặc cột không
  tồn tại.
- **AI-08** AI không tự chạy SQL; người dùng tự chép vào console.
- **AI-09** Hội thoại lưu theo kết nối và database (tắt được), tối đa 200 hội thoại, mỗi hội thoại 200 lượt. Tìm, ghim, chép, xoá.
- **AI-10** API key nằm trong kho mã hoá, hoặc lấy từ biến môi trường như `ANTHROPIC_API_KEY`.

---

## 15. Ứng dụng, cài đặt và cập nhật (APP)

### 15.1 Khung ứng dụng

- **APP-01** Thanh menu native trên macOS, vẽ trong cửa sổ trên Linux và Windows.
- **APP-02** Command palette (`Ctrl+Shift+P`) tìm mọi lệnh trong menu.
- **APP-03** Quick Open (`Ctrl+P`) tìm mờ bảng và view của các schema đã tải, và truy vấn đã lưu.
- **APP-04** Cửa sổ nhỏ nhất 800 × 500, nhớ kích thước lần trước. Giao diện tiếng Anh, theme sáng, tối hoặc theo hệ thống.
- **APP-05** Dòng lệnh: `--version`, `--help`. Log ghi vào `rowlens.log`, mở từ menu Help.

Danh sách phím tắt đầy đủ nằm ở [README](README.md#keyboard-shortcuts).

### 15.2 Cài đặt và giá trị mặc định

| Nhóm | Tuỳ chọn | Mặc định |
|---|---|---|
| Giao diện | Theme (cài đặt đã lưu được giữ nguyên) | Tối |
| | Cỡ chữ giao diện / editor | 14 / 13 |
| | Font editor (SQL và dữ liệu) | JetBrains Mono NL |
| | Font giao diện: như editor, của hệ thống, hoặc một font trên máy (không còn trên máy thì dùng font editor) | như editor |
| | Mật độ lưới: Comfortable / Compact | Comfortable |
| Editor | Số dòng / xuống dòng tự động / gợi ý khi gõ | bật / tắt / bật |
| | Từ khoá / thụt lề / phẩy đầu dòng | HOA / 4 / tắt |
| Truy vấn | Số dòng khi mở bảng | 500 |
| | Số dòng tối đa của kết quả | 100.000 |
| | Cảnh báo transaction mở | 5 phút |
| | Xác nhận lệnh nguy hiểm / ghi Production | bật / bật |
| | Console mới dùng transaction thủ công | tắt |
| | Phát hiện thay đổi đồng thời | bật |
| | Mở bảng dạng console | tắt |
| Lịch sử | Ghi lịch sử | bật |
| SSH | Tin host mới | bật |
| AI | Bật AI / cho phép Production | tắt / tắt |
| | Gửi schema / lưu hội thoại | bật / bật |
| Cập nhật | Kiểm tra khi khởi động | bật |

### 15.3 Cập nhật

- **APP-10** Kiểm tra GitHub Releases một lần khi khởi động (tắt được) hoặc thủ công. Chỉ lấy bản phát hành chính thức.
- **APP-11** Banner có Release Notes, Skip, Update & Restart, Dismiss.
- **APP-12** Chỉ tải qua HTTPS và bắt buộc khớp `SHA256SUMS`. Nếu bản build có nhúng khoá công khai thì bắt buộc có chữ ký minisign. Trên
  macOS, bản có ký phải cùng Team ID.
- **APP-13** Không tự thay bản cài bởi Homebrew, Scoop, WinGet, gói Linux, hoặc trong Program Files.
- **APP-14** Có transaction đang mở thì hỏi trước khi khởi động lại. Thay file thất bại thì khôi phục bản cũ.

### 15.4 Gói phát hành

macOS universal (`.dmg`, `.zip`), Linux (`.deb`, `.tar.gz`), Windows (`-setup.exe`, `.zip`), kèm `SHA256SUMS`. Có script cài nhanh cho macOS
và Linux.

---

## 16. Lưu trữ và bảo mật (SEC)

- **SEC-01** Thư mục cấu hình: `~/Library/Application Support/rowlens` (macOS), `~/.config/rowlens` (Linux), `%APPDATA%\rowlens` (Windows).
  `ROWLENS_CONFIG_DIR` đổi được.

| File | Nội dung |
|---|---|
| `connections.toml` | Kết nối, không có mật khẩu |
| `secrets.enc`, `.secrets.key` | Mật khẩu, passphrase, API key đã mã hoá, và khoá |
| `settings.toml` | Cài đặt |
| `consoles.toml`, `console_drafts.toml` | Tab đang mở, nháp |
| `history.jsonl`, `changes.jsonl` | Lịch sử, nhật ký thay đổi (có thể chứa dữ liệu dòng) |
| `bookmarks.toml`, `snippets.toml` | Truy vấn đã lưu, snippet |
| `ai_chats.json` | Hội thoại AI |
| `presets/` | Preset của công cụ dữ liệu |
| `known_hosts` | Host key SSH đã tin |

- **SEC-02** Bí mật mã hoá AES-256-GCM, khoá trộn từ file khoá ngẫu nhiên và mã máy, nên chép thư mục sang máy khác không đọc được. Cách này
  không chống được chương trình khác chạy cùng tài khoản. Không dùng keychain của hệ điều hành.
- **SEC-03** Bí mật không ghi dạng rõ ra file hay log.
- **SEC-04** Trên macOS và Linux, các file cấu hình chính có quyền 0600. Cài đặt, kết nối, tab và bí mật được ghi nguyên tử (file tạm rồi đổi tên).
- **SEC-05** File cấu hình hỏng được chép sang `.bak`, ứng dụng vẫn khởi động.
- **SEC-06** Ứng dụng chỉ tự gọi mạng tới GitHub để kiểm tra cập nhật; ngoài ra là CSDL, SSH và nhà cung cấp AI do người dùng cấu hình.

---

## 17. Sai lệch và lỗi đã biết

Bản SPEC đầu tiên (theo commit `33f6b9a`) liệt kê 19 lỗi. Tất cả đã được sửa trong mã nguồn hiện tại. Cột "Kiểm chứng": **App** là đã thử
trong ứng dụng đang chạy; **CSDL** là có test tự động trên CSDL thật; **UI** là test tự động dựng cửa sổ của ứng dụng; **Đơn vị** là
test logic.

### 17.1 Đã sửa

| Mã | Vấn đề cũ | Hành vi hiện tại | Kiểm chứng |
|---|---|---|---|
| BUG-01 | Read-only trên SQL Server không chặn ghi | Driver từ chối mọi câu ghi; Import, Transfer, Schema Compare báo sớm | App, CSDL |
| BUG-02 | Đổi tên cột sinh `DROP` + `ADD` | Sinh lệnh đổi tên, giữ dữ liệu | App, CSDL |
| BUG-03 | Apply của table designer không xác nhận | Hỏi khi mất dữ liệu hoặc khi là Production | App, đơn vị |
| BUG-04 | "Insert & Run" bỏ qua xác nhận | Dùng cùng các xác nhận như editor | App, UI |
| BUG-05 | Dựng lại bảng SQLite mất metadata | Giữ hành động khoá ngoại, index có điều kiện, cột sinh | CSDL |
| BUG-06 | "Export all rows" chạy cả câu ghi | Chỉ nhận đúng một câu chỉ đọc | Đơn vị |
| BUG-10 | Import/Transfer gửi `SAVEPOINT` cho SQL Server | Dùng `SAVE TRANSACTION` | CSDL |
| BUG-11 | Dump SQL Server ghi `TRUE`, `X'…'` | Ghi `1/0`, `0x…`, `N'…'`, `IDENTITY_INSERT` | App, CSDL |
| BUG-12 | Query builder sinh `LIMIT` cho SQL Server | Sinh và đọc được `TOP (n)` | App (không đặt `TOP`), đơn vị |
| BUG-13 | Lưu lưới SQL Server dùng `SAVEPOINT`, `LAST_INSERT_ID()` | Dùng cú pháp T-SQL và `SCOPE_IDENTITY()` | CSDL |
| BUG-14 | Upsert SQL Server không chạy | Upsert bằng `MERGE` | CSDL |
| BUG-15 | Dashboard SQL Server thiếu số liệu | Đủ thẻ, biểu đồ, Locks, Prepared | App, CSDL |
| BUG-20 | "Count all rows" không có tác dụng | Tự đếm khi bật; khi tắt có nút "Count rows" | App, UI |
| BUG-21 | Refresh ở node database không tải lại | Tải lại metadata của database | UI |
| BUG-22 | "Dump Table…" mở sai schema | Mở đúng schema và chọn sẵn bảng | UI |
| BUG-23 | Restore không hiểu `DELIMITER`, `COPY`, `GO` | Đọc được file của `pg_dump`, `mysqldump` và script T-SQL | CSDL |
| BUG-24 | Không phát hiện mất kết nối MySQL | Ping mỗi 15 giây (MySQL, SQL Server) rồi tự kết nối lại | CSDL |
| BUG-25 | Nhân bản kết nối không chép mật khẩu | Chép mật khẩu | App, đơn vị |
| BUG-26 | Form hiện timeout không dùng được | Chỉ hiện timeout mà driver áp dụng | App |

Các lỗi khác tìm thấy và sửa trong lúc kiểm thử:

- **BUG-30** Đánh dấu Read-only hoặc đổi môi trường cho kết nối **đang mở**: Explorer hiện nhãn mới nhưng phiên vẫn theo cấu hình cũ nên
  vẫn ghi được. Nay nhãn theo phiên đang mở, và form nhắc bấm "Save & Connect" để áp dụng (App, đơn vị).
- **BUG-31** Restore làm hỏng dữ liệu nhị phân thô trong file `mysqldump`. Nay giữ nguyên; file có byte không đọc được thì bị từ chối (CSDL).
- **BUG-32** Danh sách phiên SQL Server đôi khi lỗi tràn số với phiên chưa chạy lệnh nào (CSDL).
- **BUG-33** Table designer đưa ra kiểu không có trong SQL Server (`BOOLEAN`, `DOUBLE`…). Nay có danh sách riêng (App, CSDL).
- **BUG-34** Transfer từ SQL Server đổi `float` (8 byte) thành kiểu 4 byte, làm giảm độ chính xác (đơn vị).

### 17.2 Giới hạn còn lại

- SQL Server không cung cấp bộ đếm rollback, nên đường Rollbacks của dashboard luôn là 0.
- Phần gọi `pg_dump`, `mysqldump`, `sqlite3` có trong mã nhưng giao diện không dùng.
- Transfer từ SQL Server chuyển `datetime2` và `uniqueidentifier` thành text.

---

## 18. Ngoài phạm vi hiện tại

Những mục sau **chưa có**, dù một số được nêu trong roadmap:

- DuckDB, ClickHouse; `mongodb+srv://`; đăng nhập Windows cho SQL Server; trình duyệt document/key riêng cho MongoDB và Redis.
- EXPLAIN cho SQL Server; đi tới định nghĩa.
- Sửa schema trên ER diagram; xuất sơ đồ PNG hoặc PDF.
- Thiết kế báo cáo, biểu đồ từ kết quả truy vấn; quản lý user và quyền; VACUUM và bảo trì.
- Đổi tên hoặc TRUNCATE từ Explorer; tạo và xoá database hoặc schema.
- Project, mở/lưu file `.sql`, tuỳ biến phím tắt, tác vụ định kỳ, giao diện tiếng Việt.
