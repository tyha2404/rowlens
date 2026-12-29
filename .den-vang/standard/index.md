# Bộ chuẩn Đen Vàng

Bộ chuẩn xây dựng ứng dụng desktop bằng Rust + GPUI (`gpui-kit`) với giao diện Đen Vàng, kiến trúc ba crate và kiểm thử UI tự động.

## Đọc gì khi nào

- **Khởi tạo app mới**: đọc toàn bộ thư mục này (`tech-stack.md`, `architecture.md`, `layout.md`, `design-system.md`, `ux-states.md`, `data.md`, `testing.md`, `checklist.md`).
- **Thêm hoặc sửa một trang**: đọc `ux-states.md`, `data.md`, `testing.md`, và xem `notes.rs` / `notes_model.rs` / `notes_ui_tests.rs` trong `.den-vang/example/`.
- **Kiểm tra trước khi giao**: chạy `scripts/den-vang check`, rồi rà `checklist.md`.

## Bắt đầu app

Chép khung app mẫu từ `.den-vang/example/` ra gốc repo (không chép `LICENSE`, không đè file đã có, gộp `.gitignore` để `target/` được bỏ qua), đổi đủ bảy dạng tên giữ chỗ theo đúng thứ tự, rồi chạy `cargo metadata` và `cargo fmt`:

```sh
for item in Cargo.toml Cargo.lock rust-toolchain.toml crates; do
  if [ -e "$item" ]; then
    echo "Refusing to overwrite existing $item" >&2
    exit 1
  fi
done
cp -R .den-vang/example/Cargo.toml .den-vang/example/Cargo.lock .den-vang/example/rust-toolchain.toml .den-vang/example/crates .
python3 -B - <<'PY'
from pathlib import Path

root = Path(".")
src_gi = Path(".den-vang/example/.gitignore")
dst_gi = root / ".gitignore"
if src_gi.is_file():
    src_lines = src_gi.read_text(encoding="utf-8").splitlines()
    if not dst_gi.exists():
        dst_gi.write_text("\n".join(src_lines) + "\n", encoding="utf-8")
    else:
        existing = dst_gi.read_text(encoding="utf-8").splitlines()
        existing_set = {line.strip() for line in existing}
        added = [line for line in src_lines if line.strip() and line.strip() not in existing_set]
        if added:
            merged = existing + added
            dst_gi.write_text("\n".join(merged) + "\n", encoding="utf-8")

pairs = [
    ("starter-owner/starter-app", "<owner>/<app>"),
    ("app.starter.desktop", "<app.bundle.id>"),
    ("Starter App", "<App Name>"),
    ("StarterApp", "<AppPascal>"),
    ("STARTER_APP", "<APP_UPPER>"),
    ("starter_app", "<app_snake>"),
    ("starter-app", "<app-kebab>"),
]

def rename_text(s: str) -> str:
    for old, new in pairs:
        s = s.replace(old, new)
    return s

for p in sorted(root.rglob("*"), key=lambda x: len(x.parts), reverse=True):
    if any(part in (".den-vang", "vendor", "target", ".git") for part in p.parts):
        continue
    if p.is_file() and p.suffix in (".rs", ".toml", ".json", ".md", ".lock", ".yml", ".yaml"):
        try:
            raw = p.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            raw = None
        if raw is not None:
            upd = rename_text(raw)
            if upd != raw:
                p.write_text(upd, encoding="utf-8")
    new_name = rename_text(p.name)
    if new_name != p.name:
        p.rename(p.with_name(new_name))
PY
cargo metadata --format-version 1 > /dev/null
cargo fmt --all
```

## Những gì chưa có

- Bộ chuẩn chỉ kiểm tra tĩnh và chạy test UI trên nền tảng đang build; không thay thế việc mở app thật trên macOS, Linux (Wayland/X11) và Windows để kiểm tra trực quan.
- Tự động cập nhật (`updater`) chưa nằm trong bộ chuẩn hiện tại.
