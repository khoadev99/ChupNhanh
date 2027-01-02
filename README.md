# Chụp Nhanh

App chụp màn hình, chụp cuộn & quay video cho Windows, viết bằng Rust (Win32 + tiny-skia). Phiên bản **0.10.0**.

Mã nguồn & phát hành: https://github.com/khoadev99/ChupNhanh

## Sửa lỗi & tối ưu ở 0.10.0
- **Sửa lỗi clipboard & đa màn hình**: chống race condition khi `auto_copy` chạy nền nén PNG song song với `Enter`/`Ctrl+C`; định vị thanh điều khiển chụp cuộn/quay video đúng trên màn hình phụ toạ độ âm (`SM_XVIRTUALSCREEN`/`SM_YVIRTUALSCREEN`); bổ sung xử lý `WM_CAPTURECHANGED` cho ảnh ghim, thanh quay và lớp phủ vẽ.
- **Sửa lỗi chụp cuộn**: ẩn thanh trạng thái và 4 viền khỏi ảnh chụp (`WDA_EXCLUDEFROMCAPTURE`); chỉ chốt header/footer cố định khi phát hiện dịch chuyển cuộn thật và bảo toàn footer khi chạm trần chiều cao hoặc mất dấu.
- **Sửa lỗi quay video & WASAPI**: đồng bộ danh sách kiểu vẽ trực tiếp (`live_tool_styles`), nối kiểu `Kích thước` cho mũi tên, chốt chữ đang gõ & reset kiểu khi đổi công cụ, xoá chữ đang gõ khi bấm *Xoá tất cả*; xoá tệp `.mp4` hỏng / 0 khung hình khi lỗi hoặc dừng ngay; kiểm tra `channels == 0` / `src_rate == 0` trong WASAPI và nạp font trước khi gắn mouse hook.
- **Tối ưu RAM & hiệu năng**: kính lúp video (`Ctrl`) chỉ copy vùng nhỏ quanh con trỏ thay vì cả khung hình; tái sử dụng `Pixmap` + `DibSurface` cho lớp phủ vẽ khi quay; ảnh ghim chỉ cấp phát bộ đệm nhỏ cho nút `×` và nhãn `%`; chỉ đăng ký `TrackMouseEvent` khi chuột mới đi vào ảnh ghim.
- **Dọn mã & tách module**: gộp `round_corners` về `paint.rs`, dùng chung `DibSurface` & `upload_layered_pixmap`, xoá mã chết (`Panel::image_at`, `render::tooltip_box`, `library::list`, `RecordState::Stopped`, `double_click_ms`), tách `src/win/updater.rs` và `src/win/media.rs`, bổ sung unit test cho `scroll`, `video`, `update`, `settings`.

## Tính năng mới ở 0.9.0
- **Hiệu năng & dung lượng**: chụp màn hình + làm mờ nền 1 lượt (SWAR), `DIBSection` bền vững chỉ `BitBlt` đúng vùng thay đổi (`RenderCache`), `auto_copy` chạy nền bất đồng bộ (gom thao tác 100ms), tối ưu kích thước binary (`opt-level = "s"`, `panic = "abort"`).
- **Chú thích & UX chụp ảnh**:
  - Giữ **`Ctrl`** để bật **kính lúp 15×15 pixel** (mã màu HEX, toạ độ), **làm chậm chuột 0.25×** khi kéo vùng chọn và **`Ctrl+Mũi tên`** nhích trỏ từng 1px.
  - **Viền chữ thông minh** (smart halo tự bật khi tương phản chữ/nền < 3.5:1), đường thẳng/khung **pixel-snapped** sắc nét.
  - **Mũi tên kèm chữ (`ArrowText`)** và **Khung kèm chữ (`RectText`)** (`Esc` giữ lại hình rỗng).
  - **`Ctrl+Kéo`** để nhân bản nhanh hình chú thích (kết hợp `Shift` khoá trục).
  - Đặt con trỏ chữ & kéo bôi đen bằng chuột, nhấp đúp chọn từ, hỗ trợ gõ **Telex IME** động qua `imm32.dll` (song song Unikey).
  - Thanh công cụ gọn 30px (ẩn bảng màu khi ở chế độ che đen `Pixelate`), bấm lại phím chụp khi chưa khoanh/vẽ để chụp khung mới.
  - Tuỳ chọn **Luôn hỏi nơi lưu**, tự đồng bộ đường dẫn khởi động cùng Windows khi cập nhật, báo lỗi rõ khi thư mục Portable chỉ đọc.
- **Thông báo kiểu Windows Snip & Sketch**: chụp ảnh, chụp cuộn hoặc quay video xong sẽ hiện thẻ thông báo nổi (không cướp focus, ẩn khỏi ảnh chụp/video qua `WDA_EXCLUDEFROMCAPTURE`) kèm ảnh xem trước, dung lượng, tạm dừng tự ẩn khi rê chuột và 2 nút hành động nhanh (*Mở ảnh/Phát video/Lưu ảnh…* và *Mở thư mục/Ghim ảnh*).
- **Đặt tên tệp gọn gàng**: ảnh dùng `img_YYYYMMDD_HHmmss.png`, video dùng `video_YYYYMMDD_HHmmss.mp4`.
- **Giao diện tinh chỉnh & dễ đọc**: nền Light/Dark ngả nhẹ theo màu chủ đạo (tránh đen/trắng thuần), cỡ chữ tăng `+1px` toàn app, tab **Công cụ** thiết kế lại gọn gàng (loại bỏ khoảng trống lớn khi dùng màu chung, viền nhẹ hơn, icon sắc nét, ô xem trước bo góc đồng bộ nền).
- **Ghim ảnh nổi (`Ctrl+P`)**: nhiều cửa sổ topmost độc lập, kéo thả, cuộn zoom `0.25×..=4.0×`, `Ctrl+Cuộn` chỉnh độ mờ `20%..=100%`, nút `×` khi di chuột, nhấp đúp/`Esc` đóng, menu chuột phải & mục *Đóng tất cả ảnh ghim (N)* ở khay.
- **Chụp cuộn trang dài (`Ctrl+D`)**: tự động lọc header/footer đứng yên (sticky), 4 viền mảnh xuyên chuột, thanh trạng thái trực tiếp (cảnh báo cam khi cuộn quá nhanh), giới hạn an toàn 32.768 px.
- **Quay video MP4 H.264/AAC (`Ctrl+R`)**: dùng Media Foundation & WASAPI động (30/60 fps, âm thanh hệ thống + mic, luôn giữ luồng tiếng đồng bộ), **`Alt+P`** tạm dừng/tiếp tục (không tính khoảng dừng vào timeline), vẽ/làm mờ trực tiếp lên lớp phủ `WDA_EXCLUDEFROMCAPTURE`, 6 hiệu ứng chuột + con trỏ to 6 màu tự khôi phục `SPI_SETCURSORS`, chốt file an toàn khi Windows Sleep (`PBT_APMSUSPEND`).

## Tính năng nổi bật từ 0.8.0 & trước đó
- **Tab Lưu ảnh theo thư mục tháng/năm**: mặc định hiển thị các thư mục tháng (`Tháng 01/2027`...) kèm số ảnh/video và tổng dung lượng; bấm vào thư mục để xem tệp bên trong (kèm dung lượng từng tệp và nút *← Quay lại*), bấm để mở, chuột phải để chép ảnh (hoặc mở thư mục chứa video).
- **Cài đặt dễ nhìn hơn**: chữ lớn hơn, thanh trượt kèm xem trước, hình minh hoạ cho từng kiểu vẽ, bảng màu 2–12 màu.
- **Chụp 1 cửa sổ bằng 1 click**, **Chọn/dời/xoay/xoá hình đã vẽ** (`V`), **Mũi tên kích thước**, **Tự kiểm tra & cập nhật qua WinHTTP**, ưu tiên `Win+Shift+S`, **Dark Mode** đồng bộ Windows 10/11, **Chế độ Portable** (`settings.txt` hoặc `portable.txt` cạnh file exe).

## Dùng
- Chạy `ChupNhanh.exe`: app nằm ở khay hệ thống. Bấm biểu tượng (hoặc mở lại từ taskbar) để mở **Cài đặt**.
- Bấm **`Win+Shift+S`**, **`PrtSc`**, nút **Chụp ngay**, hoặc chuột phải ở khay > *Chụp màn hình* / *Chụp sau 3 giây*.
- Rê chuột nhấp vào một cửa sổ để chụp nhanh cửa sổ đó, hoặc kéo để chọn vùng, hoặc `Ctrl+A` chọn cả màn hình.
- Phím tắt khi đang chụp: `Enter`/`Ctrl+C` chép & đóng · `Ctrl+Enter` chép ngay khi đang gõ · `Ctrl+S` lưu PNG · **`Ctrl+P` ghim ảnh nổi** · **`Ctrl+D` chụp cuộn** · **`Ctrl+R` quay video MP4** (**`Alt+P`** tạm dừng/tiếp tục khi đang quay) · giữ `Ctrl` kính lúp & làm chậm chuột · `Ctrl+Kéo` nhân bản hình · `Ctrl+Z`/`Ctrl+Y` hoàn tác/làm lại · `Delete` xoá hình đang chọn · Mũi tên dịch 1px (`Shift`: 10px) · Lăn chuột đổi độ dày/cỡ chữ · `Esc`/chuột phải đóng.
- Phím công cụ (đổi được, bấm lặp để đổi kiểu): `V` chọn/di chuyển, `P` bút, `L` đường thẳng, `A` mũi tên (có *Kích thước* & *Kèm chữ*), `R` chữ nhật (có *Kèm chữ*), `O` ellipse, `M` đánh dấu, `T` chữ, `N` đánh số, `B` làm mờ.
- Cấu hình nằm ở `%APPDATA%\ChupNhanh\settings.txt` (hoặc ngay cạnh `ChupNhanh.exe` nếu có file `settings.txt` / `portable.txt`). Video mặc định lưu ở thư mục lưu nhanh (hoặc `Captures\` khi Portable, hoặc `%USERPROFILE%\Videos\ChupNhanh`).

## Build
```sh
rustup target add x86_64-pc-windows-gnu      # build chéo từ Linux (cần mingw-w64)
cargo build --release --target x86_64-pc-windows-gnu
```
Trên Windows: `cargo build --release`. Kiểm thử phần lõi: `cargo test`.
