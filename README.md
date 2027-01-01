# Chụp Nhanh

App chụp màn hình cho Windows, viết bằng Rust (Win32 + tiny-skia). Phiên bản **0.8.0**.

Mã nguồn & phát hành: https://github.com/khoadev99/ChupNhanh

## Tính năng mới ở 0.8.0
- **Tab Lưu ảnh**: xem ảnh thu nhỏ của thư mục lưu nhanh, bấm để mở, chuột phải để chép. Ảnh lưu được xếp vào thư mục con theo tháng (`2027-01`).
- **Cài đặt dễ nhìn hơn**: chữ lớn hơn, thanh trượt kèm xem trước, hình minh hoạ cho từng kiểu vẽ.
- Bảng màu thanh công cụ thêm/bớt được (2–12 màu); độ tối ngoài vùng chọn mặc định 60%.

## Tính năng mới ở 0.7.0 (tối ưu hiệu năng & UX lấy cảm hứng từ UniCap)
- **Tối ưu tốc độ mở & RAM khi auto-copy**:
  - `render::export()` cắt trước đúng vùng chọn (`clone_rect`) rồi mới vẽ chú thích theo độ dịch `(-left, -top)`, giảm 10–30× băng thông bộ nhớ mỗi thao tác.
  - Cache font chữ theo chỉ số trong `App` (không đọc lại `.ttf` từ đĩa mỗi lần bấm phím chụp).
  - Bỏ `background.clone()` dư khi tạo khung `frame`.
- **Chụp 1 cửa sổ bằng 1 click**: rê chuột tới cửa sổ nào là làm sáng đúng khung viền thực tế (`DWMWA_EXTENDED_FRAME_BOUNDS`, bỏ qua cửa sổ `DWMWA_CLOAKED`), nhấp 1 cái để chụp ngay cả cửa sổ; kéo chuột vẫn chọn vùng tự do.
- **Chọn, dời, đổi kích thước, xoay & xoá hình đã vẽ**: ở công cụ **Di chuyển (`V`)**, bấm trực tiếp vào bất kỳ chú thích nào để dời, kéo đầu mút/góc, kéo nút tròn phía trên để xoay (giữ `Shift` bắt nấc **15°**), đổi màu/độ dày/kiểu trực tiếp trên thanh công cụ, nhấn `Delete` xoá riêng hình đó, hoàn tác/làm lại (`Ctrl+Z`/`Ctrl+Y`) đầy đủ tới 50 bước.
- **Sửa chữ tại chỗ & con trỏ văn bản đầy đủ**: nhấp vào chữ đã vẽ (khi ở `T`) hoặc nhấp đúp (khi ở `V`) để sửa ngay; hỗ trợ `Left`/`Right`/`Home`/`End`/`Delete`, giữ `Shift` bôi đen, `Ctrl+Mũi tên` nhảy từ, `Ctrl+A` chọn hết, `Ctrl+Enter` chép & đóng ngay cả khi đang gõ; vẫn tương thích hoàn toàn với Unikey/Telex.
- **Mũi tên ghi kích thước (`<-- 1200 mm -->`)**: kiểu thứ 4 của công cụ **Mũi tên** (`A` bấm lặp), có 2 vạch chặn vuông góc và nhãn tự xoay xuôi mắt đọc.
- **Thao tác nhanh & tiện ích**:
  - **Lăn chuột** đổi độ dày nét / cỡ chữ ngay lập tức (hoặc đổi trực tiếp trên hình đang chọn).
  - **Bấm lặp phím tắt công cụ** (vd `A`, `R`, `O`, `L`...) để xoay qua các kiểu vẽ.
  - **`Ctrl+A`** chọn cả màn hình đang trỏ chuột; **`Ctrl+Enter`** chép & đóng ngay.
  - **Ghi nhớ vùng chọn lần trước** (tuỳ chọn trong *Cài đặt → Chung*).
  - **Chế độ Portable**: nếu đặt `settings.txt` hoặc `portable.txt` cạnh `ChupNhanh.exe`, app tự lưu/đọc cấu hình ngay trong thư mục đó thay vì `%APPDATA%`.

## Tính năng nổi bật từ 0.6.0 & trước đó
- **Tự kiểm tra & cập nhật ngay trong app** (**Cài đặt → Chung → Phiên bản**): dùng **WinHTTP** gốc của Windows, tải `ChupNhanh.exe` kèm thanh tiến trình `%`, xác thực chữ ký PE (`MZ` + `PE\0\0`), đổi tên an toàn có rollback và tự khởi động lại.
- **Mặc định công cụ Mũi tên (`Tool::Arrow`)** và **tự động chép clipboard** sau khi chụp và sau mỗi thao tác chỉnh sửa (nhãn `· Đã chép`).
- **Ưu tiên `Win+Shift+S` cao hơn Snip & Sketch**: hybrid `RegisterHotKey` + hook `WH_KEYBOARD_LL` tránh bật Start Menu.
- **Dark Mode**: *Theo hệ thống* / *Sáng* / *Tối* đồng bộ thanh tiêu đề Windows 10/11; màu nhấn mặc định **Magenta (`#D91698`)**.
- **Bấm biểu tượng khay/taskbar để mở Cài đặt**; chuột phải ở khay để chụp nhanh, chụp sau 3 giây hoặc thoát.

## Dùng
- Chạy `ChupNhanh.exe`: app nằm ở khay hệ thống. Bấm biểu tượng (hoặc mở lại từ taskbar) để mở **Cài đặt**.
- Bấm **`Win+Shift+S`**, **`PrtSc`**, nút **Chụp ngay**, hoặc chuột phải ở khay > *Chụp màn hình* / *Chụp sau 3 giây*.
- Rê chuột nhấp vào một cửa sổ để chụp nhanh cửa sổ đó, hoặc kéo để chọn vùng, hoặc `Ctrl+A` chọn cả màn hình.
- Phím tắt khi đang chụp: `Enter`/`Ctrl+C` chép & đóng · `Ctrl+Enter` chép ngay khi đang gõ · `Ctrl+S` lưu PNG · `Ctrl+Z`/`Ctrl+Y` hoàn tác/làm lại · `Delete` xoá hình đang chọn · Mũi tên dịch 1px (`Shift`: 10px) · Lăn chuột đổi độ dày/cỡ chữ · `Esc`/chuột phải đóng.
- Phím công cụ (đổi được, bấm lặp để đổi kiểu): `V` chọn/di chuyển, `P` bút, `L` đường thẳng, `A` mũi tên (có *Kích thước*), `R` chữ nhật, `O` ellipse, `M` đánh dấu, `T` chữ, `N` đánh số, `B` làm mờ.
- Cấu hình nằm ở `%APPDATA%\ChupNhanh\settings.txt` (hoặc ngay cạnh `ChupNhanh.exe` nếu có file `settings.txt` / `portable.txt`).

## Build
```sh
rustup target add x86_64-pc-windows-gnu      # build chéo từ Linux (cần mingw-w64)
cargo build --release --target x86_64-pc-windows-gnu
```
Trên Windows: `cargo build --release`. Kiểm thử phần lõi: `cargo test`.
