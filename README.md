# Chụp Nhanh

App chụp màn hình cho Windows, viết bằng Rust (Win32 + tiny-skia). Phiên bản **0.6.0**.

Mã nguồn & phát hành: https://github.com/khoadev99/ChupNhanh

## Tính năng mới ở 0.6.0
- **Tự kiểm tra & cập nhật ngay trong ứng dụng** (**Cài đặt → Chung → Phiên bản**):
  - Hiển thị phiên bản hiện tại (`v0.6.0`) và nút **Kiểm tra cập nhật** tra cứu trực tiếp GitHub Releases qua **WinHTTP** gốc của Windows (không thêm crate mạng nặng, file `.exe` vẫn gọn nhẹ).
  - Khi có phiên bản mới, nút **Cập nhật ngay** tải `ChupNhanh.exe` trực tiếp trong nền kèm thanh tiến trình `%`, kiểm tra chữ ký Windows PE (`MZ` + `PE\0\0`), đổi tên an toàn sang bản mới (có rollback nếu lỗi), tự khởi động lại và dọn file `.old` cũ.
  - Nếu chạy trong thư mục không có quyền ghi (ví dụ `C:\Program Files`), app tự báo lỗi gọn gàng và mở trang tải bản phát hành trên trình duyệt.

## Tính năng nổi bật từ 0.5, 0.4 & 0.3
- **Mặc định chọn sẵn công cụ Mũi tên (`Tool::Arrow`)** và **tự động chép vào clipboard** ngay sau khi chụp và sau mỗi thao tác chỉnh sửa (kèm nhãn **`· Đã chép`**; có thể bật/tắt trong *Cài đặt → Chung*).
- **Ưu tiên `Win+Shift+S` cao hơn Snip & Sketch**: hybrid `RegisterHotKey` + hook `WH_KEYBOARD_LL` tự chặn trước Windows Shell và gửi phím ảo vô hại (`0xE8`) tránh bật Start Menu. Có công tắc bật/tắt nhanh trong thẻ *Phím tắt*.
  - *Lưu ý UIPI*: khi cửa sổ đang focus chạy bằng quyền Administrator, Windows sẽ không chuyển sự kiện phím tới hook mức user (cần chạy `ChupNhanh.exe` bằng quyền Admin nếu muốn bắt cả ở đó).
- **Dark Mode**: chọn *Theo hệ thống* / *Sáng* / *Tối* hoặc bấm nút chuyển nhanh góc phải cửa sổ Cài đặt; đồng bộ thanh tiêu đề Windows 10/11.
- **Màu mặc định Magenta (`#D91698`)**: cho màu nhấn, viền vùng chọn, biểu tượng khay/taskbar, nút Sao chép và nét vẽ mặc định.
- **Bấm biểu tượng để mở Cài đặt**: chuột trái ở khay hoặc bấm lại trên taskbar sẽ mở Cài đặt; chuột phải ở khay để chụp nhanh, chụp sau 3 giây hoặc thoát.
- **Kaizen UI / UX**: giao diện dạng thẻ, thanh công cụ nổi bo góc có bóng đổ & nút đổi kiểu trực tiếp, đường gióng chữ thập kèm tọa độ, khung nét đứt khi gõ chữ, `Shift+Mũi tên` dịch 10 px, chuột phải để huỷ gõ / bỏ vùng chọn rỗng / thoát.

## Dùng
- Chạy `ChupNhanh.exe`: app nằm ở khay hệ thống. Bấm biểu tượng (hoặc mở lại từ taskbar) để mở **Cài đặt**.
- Bấm **`Win+Shift+S`**, **`PrtSc`**, nút **Chụp ngay** trong Cài đặt, hoặc chuột phải biểu tượng ở khay > *Chụp màn hình* / *Chụp sau 3 giây*.
- Kéo để chọn vùng (tự chép vào clipboard, sẵn công cụ **Mũi tên**), kéo 8 nút tròn để chỉnh, mũi tên bàn phím để dịch 1 px (`Shift+Mũi tên` để dịch 10 px).
- `Enter` / `Ctrl+C`: chép & đóng. `Ctrl+S`: lưu PNG. `Ctrl+Z` / `Ctrl+Y`: hoàn tác, làm lại. `Esc` / chuột phải: đóng.
- Công cụ chữ: `Enter` xong (tự cập nhật clipboard), `Shift+Enter` xuống dòng, `Ctrl+V` dán.
- Phím công cụ (đổi được): `V` di chuyển, `P` bút, `L` đường thẳng, `A` mũi tên, `R` chữ nhật, `O` ellipse, `M` đánh dấu, `T` chữ, `N` đánh số, `B` làm mờ.
- Cấu hình nằm ở `%APPDATA%\ChupNhanh\settings.txt`. Xoá file này để về mặc định (tuỳ chọn `update_repo=owner/repo` nếu muốn trỏ sang kho GitHub khác).

## Build
```sh
rustup target add x86_64-pc-windows-gnu      # build chéo từ Linux (cần mingw-w64)
cargo build --release --target x86_64-pc-windows-gnu
```
Trên Windows: `cargo build --release`. Kiểm thử phần lõi: `cargo test`.

## Cấu trúc
- `src/editor.rs`: vùng chọn, công cụ, chú thích, trạng thái đồng bộ clipboard tự động (không phụ thuộc Windows).
- `src/render.rs`, `src/paint.rs`: vẽ giao diện nổi, nhãn `· Đã chép`, và chú thích.
- `src/settings.rs`: cấu hình (Theme, bảng màu 8 ô, Magenta, `Win+Shift+S`, `default_tool = Arrow`, `auto_copy = true`, `update_repo`).
- `src/update.rs`: kiểm tra phiên bản semver, đọc JSON GitHub Releases có nhận biết độ sâu, xác thực URL HTTPS & header PE (`MZ`/`PE\0\0`).
- `src/panel.rs`: giao diện cửa sổ cài đặt & thẻ cập nhật phiên bản.
- `src/win.rs`: khay hệ thống, `RegisterHotKey` + hook `WH_KEYBOARD_LL`, DWM Dark Mode, chụp màn hình, clipboard nhanh, lưu file, WinHTTP downloader & tự thay thế exe.
