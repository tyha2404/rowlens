# UI Contract

## Form kết nối

| Phần tử | Hành vi |
|---|---|
| Nút **Browse…** (`browse-database`) | Chỉ có khi loại là SQLite, nằm bên phải ô File. Bị khoá khi hộp thoại đang mở |
| Ô **File** | Nhận đường dẫn đã chọn; huỷ thì giữ nguyên; vẫn gõ tay được |
| Ô **URL** | Chữ gợi ý là ví dụ của loại đang chọn |
| Hộp thoại không mở được | Dòng trạng thái: "The file dialog could not be opened. Type the path instead." Lỗi gốc vào log |

## Settings, mục APPEARANCE

| Nhãn | Lựa chọn | Có hiệu lực |
|---|---|---|
| **UI font** | Same as editor, System, các font trên máy (tìm được) | Khi lưu |
| **Editor font** | như ô "Font (whole app)" hiện nay, đổi nhãn vì không còn áp dụng cho cả app | Khi lưu |
| **Grid density** | Comfortable, Compact | Khi lưu |

## Không đổi

Dòng tiêu đề lưới, cây Explorer, chiều cao các nút, và mọi thứ khi người dùng chưa đổi cài đặt.
