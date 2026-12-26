# Data Model: Mật độ lưới, chọn file SQLite và font giao diện

## Appearance (mục `[appearance]` trong `settings.toml`)

| Trường | Kiểu | Mặc định | Quy tắc |
|---|---|---|---|
| `grid_density` | `comfortable` hoặc `compact` | `comfortable` | Thiếu thì dùng mặc định |
| `ui_font_family` | chuỗi | rỗng | Rỗng: như editor. `system`: font hệ điều hành. Khác: tên font |

Các trường đã có không đổi. File cũ không có hai trường này vẫn đọc được.

## Chiều cao dòng

| Mật độ | Chiều cao |
|---|---|
| Comfortable | 32 px |
| Compact | 24 px, hoặc chiều cao một dòng chữ cộng lề trên dưới nếu lớn hơn |

## Font đang dùng

| `ui_font_family` | Font giao diện |
|---|---|
| rỗng | font editor |
| `system` | font hệ điều hành |
| tên có trên máy | font đó |
| tên không có trên máy | font editor; giá trị đã lưu giữ nguyên |

## Ví dụ URL

Mỗi `Product` có đúng một ví dụ. Đọc ví dụ bằng `ConnectionConfig::from_url` phải ra đúng `Product` đó. SQLite dùng dạng đường dẫn,
các loại khác có host và cổng.
