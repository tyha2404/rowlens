# Quickstart: kiểm tra gợi ý JOIN

## Chuẩn bị

```sh
eval "$(scripts/test-db.sh up)"
eval "$(scripts/test-db.sh compat)"
eval "$(scripts/test-db.sh mssql)"
eval "$(scripts/test-db.sh nosql)"     # chỉ cần cho gate
```

## Test tự động

```sh
cargo test -p rowlens-sql complete
cargo test -p rowlens-sql --test stress
cargo test -p rowlens-drivers join_suggestions
cargo test -p rowlens-app console_ui_tests
scripts/tdd.sh gate
```

Tất cả phải đạt và không có dòng "skipping" ở các test `join_suggestions`.

## Xem tay

```sh
sqlite3 /tmp/shop.db "CREATE TABLE customers(id INTEGER PRIMARY KEY, name TEXT);
CREATE TABLE orders(id INTEGER PRIMARY KEY, customer_id INTEGER REFERENCES customers(id));
INSERT INTO customers VALUES (1,'An'); INSERT INTO orders VALUES (10,1);"
ROWLENS_DATABASE_URL=sqlite:///tmp/shop.db cargo run -p rowlens-app
```

1. Gõ `SELECT * FROM orders o JOIN c`: mục đầu là `customers` kèm `ON c.id = o.customer_id`. Enter rồi `Ctrl+Enter`: 1 dòng.
2. Gõ `SELECT * FROM orders o JOIN customers c ON ` rồi `Alt+Space`: mục đầu là `c.id = o.customer_id`.
3. Thu cửa sổ về 800×500, đổi giao diện sáng và tối: tên bảng và điều kiện vẫn đọc được.
