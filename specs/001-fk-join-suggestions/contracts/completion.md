# Contract: gợi ý nối của `rowlens-sql`

`complete` và `complete_in` giữ nguyên chữ ký. Kiểu mới được export: `ForeignKeyMeta`, `ForeignKeyColumn` (một dòng driver trả về) và hàm gom
`ForeignKeyMeta::group(schema, rows)`.

## Bảo đảm

1. Không có khoá ngoại phù hợp: kết quả giống hệt khi `foreign_keys` rỗng.
2. `replace` không đổi: chỉ phủ phần tên đã gõ trước con trỏ.
3. Mục `Join` đứng trước các mục khác cùng mức khớp, kể cả khi cắt còn 300 mục.
4. `insert` luôn đầy đủ và đã quote; chỉ `label` và `detail` có thể bị rút gọn.
5. Không I/O, không panic với SQL dở dang.

## Ví dụ (PostgreSQL, schema mặc định `public`)

| Đầu vào | `insert` của mục `Join` |
|---|---|
| `FROM orders o JOIN \|` | `customers c ON c.id = o.customer_id` |
| `FROM orders o JOIN \|` | `order_items oi ON oi.order_id = o.id` |
| `FROM orders JOIN cu\|` | `customers c ON c.id = orders.customer_id` |
| `FROM orders o JOIN customers c ON \|` | `c.id = o.customer_id` |
| `FROM employees e JOIN \|` | `employees e2 ON e2.id = e.manager_id` |
| `FROM employees e JOIN \|` | `employees e2 ON e2.manager_id = e.id` |
| `FROM orders o JOIN \|` (bảng ở schema `crm`) | `crm.leads l ON l.id = o.lead_id` |
| `FROM orders o CROSS JOIN \|` | không có |
| `FROM orders o JOIN \| ON x = y` | không có |
