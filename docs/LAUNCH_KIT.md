# Rowlens — Launch Kit

Tài liệu cho lần ra mắt công khai đầu tiên, viết theo **v1.3.0**. Mọi tuyên bố dưới đây phải đúng với bản đang phát hành: trước khi đăng, đọc lại một lượt và đối chiếu với README.

- Repo: https://github.com/tyha2404/rowlens
- Trang chủ: https://tyha2404.github.io/rowlens/

---

## 1. Checklist trước ngày launch

**Bắt buộc**

- [ ] Phát hành một bản mới có `LICENSE` và `THIRD_PARTY_LICENSES.txt` trong gói cài.
- [ ] Bật **Settings → Security → Private vulnerability reporting** (`SECURITY.md` dẫn link tới đây).
- [ ] Điền **About** của repo: mô tả, link trang chủ, topics (`database`, `sql`, `rust`, `gpui`, `postgresql`, `mysql`, `sql-client`).
- [ ] Tải ảnh lên **Settings → Social preview**.
- [ ] Tự cài bản phát hành trên máy sạch: macOS (Apple Silicon), Windows 11, Ubuntu 24.04. Kết nối và chạy thử một query trên từng máy.
- [ ] Quay video demo (mục 2).

**Nên có**

- [ ] Ký và notarize bản macOS: đăng ký Apple Developer, rồi thêm 6 secret `APPLE_*` ghi ở đầu `.github/workflows/release.yml`. Chưa ký thì phải nói rõ bước `xattr` trong bài đăng.
- [ ] Ký bản Windows. Workflow chưa có bước này; SignPath Foundation có chương trình ký cho dự án mã nguồn mở, cần nộp đơn. Chưa ký thì SmartScreen có thể cảnh báo.
- [ ] Ký `SHA256SUMS` bằng minisign: đặt biến `ROWLENS_UPDATE_PUBKEY` cùng hai secret `MINISIGN_SECRET_KEY`, `MINISIGN_PASSWORD`. Giữ khóa cẩn thận: mất khóa thì bản đã cài không tự cập nhật được nữa.
- [ ] Homebrew tap riêng (repo `homebrew-tap`), Scoop bucket riêng, và PR ba file winget vào `microsoft/winget-pkgs`. Manifest có sẵn trong mỗi release.

---

## 2. Video demo 45 giây

Chỉ dùng dữ liệu mẫu. Quay 1920x1080, chữ editor 15-16px, xuất MP4 dưới 15 MB.

| Thời gian | Cảnh quay | Chữ trên màn hình |
| :--- | :--- | :--- |
| 0:00 – 0:05 | Mở Rowlens | *A native database client. No Electron, no JVM.* |
| 0:05 – 0:13 | **File ▸ Import Connections…**, tick vài kết nối, nhập vào | *Bring your connections with you.* |
| 0:13 – 0:22 | Chạy `SELECT` trả về hàng chục nghìn dòng, cuộn, lọc, sắp xếp | *Results stream in while you work.* |
| 0:22 – 0:31 | Sửa một ô, xem trước SQL, lưu | *Preview the SQL of every edit.* |
| 0:31 – 0:39 | Gõ `DELETE FROM users;` trên kết nối Production, hộp thoại cảnh báo hiện ra | *It asks before you break production.* |
| 0:39 – 0:45 | Logo và link tải | *Open source. macOS, Linux, Windows.* |

---

## 3. Hacker News

Hãy viết lại bằng giọng của bạn trước khi đăng: người đọc HN muốn nghe chính tác giả. Đăng khi bạn rảnh để trả lời bình luận trong vài giờ sau đó.

**Title**

> Show HN: Rowlens – An open-source, native database client in Rust

**Body**

```text
Hi HN,

I built Rowlens, an open-source (Apache-2.0) desktop client for PostgreSQL, MySQL/MariaDB, SQL Server, SQLite, MongoDB and Redis. It is written in Rust with GPUI, the UI framework behind Zed, and runs on macOS, Linux and Windows.

I wanted a client that feels native on all three systems, without Electron or a JVM, and that is careful with production databases.

- Results stream into the grid; filtering, sorting and paging run on the server
- Edit rows, preview the SQL, then save in one transaction
- Connections are tagged Development, Staging or Production. Production asks before it writes, and there is a warning for UPDATE/DELETE without WHERE
- Schema and data compare, ER diagrams, import/export, dump and restore
- SSH tunnels with jump hosts
- Imports your connections from DataGrip, DBeaver, pgAdmin, TablePlus and others
- An optional AI assistant with your own key. It is off by default and never sends query results

There is no account and no telemetry. The app makes one request on startup to check for updates, which you can turn off.

What does not work yet: the macOS and Windows builds are not signed (the README explains how to open them), MongoDB Atlas mongodb+srv:// addresses, and EXPLAIN and Windows authentication for SQL Server.

It is a young project and I would love to know what is missing for your daily work.

https://github.com/tyha2404/rowlens
```

**Câu hỏi nên chuẩn bị trước**

| Câu hỏi | Ý trả lời |
| :--- | :--- |
| Khác gì DBeaver, DataGrip, TablePlus? | Native và mã nguồn mở trên cả ba hệ điều hành, chú trọng an toàn trên production. Nói thẳng những gì họ còn làm tốt hơn. |
| Mật khẩu lưu ở đâu? | File `secrets.enc` mã hóa AES-GCM, khóa gắn với máy. **Không** dùng OS keychain. Giới hạn bảo vệ ghi trong `SECURITY.md`. |
| Có dùng AI để viết code không? | Trả lời thật: lịch sử commit có ghi `Co-Authored-By: Claude`. Nói về phần test và cách bạn kiểm tra. |
| Kiếm tiền bằng cách nào? | Trả lời đúng dự định hiện tại. Đừng hứa "miễn phí mãi mãi" nếu sau này có thể bán bản Pro. |
| Nhanh hơn bao nhiêu? | Chỉ nêu con số đã đo, kèm cách đo. Chưa đo thì không nêu. |

---

## 4. Reddit

Đọc quy định tự quảng bá của từng subreddit. Đăng cách nhau vài ngày, mỗi nơi một góc nhìn riêng.

- **r/rust** — `Rowlens: an open-source database client built with GPUI`. Nói về kỹ thuật: GPUI chạy trên main thread còn driver chạy trên runtime Tokio riêng, kết quả truyền theo lô, logic nằm trong các crate có test.
- **r/PostgreSQL** — `I built an open-source native client with guardrails for production`. Nói về nhãn môi trường, xem trước SQL, cây partition, SSH tunnel và TLS.
- **r/selfhosted** — Nói về việc không cần tài khoản, không telemetry, và jump host.

---

## 5. X / Twitter

**Bài 1 (kèm video)**

> Rowlens is an open-source, native database client written in Rust.
>
> PostgreSQL, MySQL, SQL Server, SQLite, MongoDB and Redis in one app. No Electron, no JVM, no account.
>
> https://github.com/tyha2404/rowlens

**Bài 2**

> Tag a connection as Production and Rowlens asks before every write. Run a DELETE without WHERE and it warns you first. Every grid edit shows its SQL before you save.

**Bài 3**

> Moving from another client? Rowlens finds the connections saved in DataGrip, DBeaver, pgAdmin, TablePlus and more. Tick the ones you want.

---

## 6. Sau khi launch

- Trả lời mọi issue trong 24 giờ trong tuần đầu, và phát hành bản sửa lỗi nhanh.
- Theo dõi mỗi tuần: star, lượt tải theo hệ điều hành, số issue từ người lạ. App không có telemetry, nên lượt tải chỉ là số gần đúng.
- Hỏi chuyện 10-20 người dùng: họ thay thế công cụ nào, còn thiếu gì, công ty họ có trả tiền cho công cụ database không. Câu trả lời quyết định bản trả phí gồm những gì.
