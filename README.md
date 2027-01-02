# Chụp Nhanh

**Chụp ảnh, chú thích, ghim lên màn hình, chụp cuộn trang dài và quay video MP4 60fps — tất cả gói gọn trong đúng 1 file `.exe` nặng ~1,5 MB.**

Không cài đặt. Không Electron. Không cần FFmpeg. Mở là chạy, thả chuột là ảnh đã nằm sẵn trong clipboard.

[![Tải bản mới nhất](https://img.shields.io/github/v/release/khoadev99/ChupNhanh?label=T%E1%BA%A3i%20ChupNhanh.exe&style=for-the-badge&color=e11d74)](https://github.com/khoadev99/ChupNhanh/releases/latest)
![Windows 10/11](https://img.shields.io/badge/Windows-10%20%2F%2011-0078d4?style=for-the-badge)
![Rust Win32](https://img.shields.io/badge/Rust-Win32%20%2B%20tiny--skia-1f2328?style=for-the-badge)

---

## Vì sao lại viết thêm một app chụp màn hình?

- **Snipping Tool của Windows** mở hơi trễ, thiếu đồ chơi chú thích, không chụp cuộn, không ghim ảnh nổi.
- **Nhiều app nhiều tính năng hơn** thì nặng vài chục tới hàng trăm MB, bắt cài bộ cài đặt hoặc đòi tải thêm FFmpeg mới quay được video.
- **Chụp Nhanh** viết thuần Rust + Win32 + `tiny-skia` (chỉ 5 thư viện phụ thuộc): bật `Win+Shift+S` là đóng băng màn hình tức thì, **thả chuột là ảnh tự vào clipboard** — bấm `Ctrl+V` dán ngay, khỏi bấm thêm nút Copy.

---

## Làm được gì?

### 1. Chụp & Chú thích gọn tay
- **1 click chụp trọn cửa sổ**, kéo chọn vùng tự do, hoặc `Ctrl+A` chụp cả màn hình.
- **Tự động sao chép chạy nền**: vừa khoanh xong hoặc vừa sửa nét vẽ là clipboard tự cập nhật; lỡ bấm `Esc` thoát luôn cũng vẫn hiện thông báo vì ảnh đã sẵn để dán.
- **Giữ `Ctrl` để soi từng pixel**: kính lúp 15×15 hiện mã màu HEX, toạ độ và tự làm chậm chuột 0.25× khi cần cắt sát mép.
- **Bộ 10 công cụ vẽ sắc nét**: mũi tên (có *Kích thước* tự đo pixel & *Kèm chữ*), khung chữ nhật (có *Kèm chữ*), bút, đánh dấu, đánh số tự tăng, làm mờ/che đen thông tin nhạy cảm, chọn/xoay/nhân bản hình (`Ctrl+Kéo`).
- **Gõ tiếng Việt tự nhiên**: hỗ trợ cả Unikey lẫn Telex IME trực tiếp, tự bật viền chữ tương phản (smart halo) khi nền trùng màu chữ.
- **Thông báo kiểu Windows Snip & Sketch**: hiện ảnh xem trước, dung lượng cùng nút mở/lưu/ghim nhanh, không cướp focus và không bao giờ lọt vào ảnh chụp hay video.

### 2. Ghim ảnh nổi (`Ctrl+P`)
- Biến vùng vừa chụp thành cửa sổ nổi luôn nằm trên cùng để vừa nhìn vừa làm việc (hỗ trợ ghim nhiều ảnh cùng lúc).
- Cuộn chuột để phóng to/thu nhỏ (`0.25×` – `4×`), giữ `Ctrl+Cuộn` để chỉnh độ mờ (`20%` – `100%`), nhấp đúp hoặc bấm `Esc` để đóng.

### 3. Chụp cuộn trang dài (`Ctrl+D`)
- Kéo chọn vùng trình duyệt/tài liệu rồi cuộn xuống: app tự ghép liền mạch (tối đa `32.768 px`) và tự lọc bỏ thanh header/footer đứng yên để không bị lặp.

### 4. Quay video MP4 không cần FFmpeg (`Ctrl+R`)
- Xuất thẳng **MP4 (H.264 + AAC)** ở **30 / 60 fps** bằng Media Foundation & WASAPI có sẵn trong Windows, thu đồng thời **âm thanh hệ thống + micro**.
- **Vẽ & che mờ trực tiếp trong lúc đang quay**, tạm dừng/tiếp tục bằng `Alt+P`, hỗ trợ 6 hiệu ứng chuột + con trỏ to 6 màu (tự khôi phục con trỏ gốc khi dừng).

### 5. Quản lý gọn & Portable
- **Thư viện ảnh/video theo tháng/năm** ngay trong Cài đặt (`img_YYYYMMDD_HHmmss.png`, `video_YYYYMMDD_HHmmss.mp4`), hiển thị sẵn số tệp và tổng dung lượng từng thư mục.
- **Đồng bộ Dark / Light Mode** theo Windows 10/11, hỗ trợ đa màn hình (kể cả màn hình phụ đặt trái/trên có toạ độ âm).
- **Chế độ Portable**: chỉ cần đặt file trống `portable.txt` (hoặc `settings.txt`) cạnh `ChupNhanh.exe` để mang đi trên USB.
- **Tự kiểm tra & cập nhật** thẳng từ GitHub Releases ngay trong ứng dụng.

---

## Dùng ngay trong 10 giây

1. Tải `ChupNhanh.exe` tại [**Releases**](https://github.com/khoadev99/ChupNhanh/releases/latest).
2. Chạy thẳng — app nằm gọn ở khay hệ thống (bấm vào biểu tượng để mở **Cài đặt**).
3. Nhấn **`Win+Shift+S`** hoặc **`PrtSc`** để bắt đầu chụp.

---

## Phím tắt hay dùng

| Thao tác | Phím tắt |
|---|---|
| Chụp màn hình | `Win+Shift+S` hoặc `PrtSc` |
| Chép & đóng (cả khi đang gõ chữ) | `Enter` / `Ctrl+C` (`Ctrl+Enter`) |
| Lưu ảnh PNG | `Ctrl+S` |
| Ghim ảnh nổi lên trên cùng | `Ctrl+P` |
| Chụp cuộn trang dài | `Ctrl+D` |
| Quay video MP4 / Tạm dừng quay | `Ctrl+R` / `Alt+P` |
| Kính lúp HEX & làm chậm chuột 0.25× | Giữ `Ctrl` |
| Chọn cả màn hình | `Ctrl+A` |
| Nhân bản chú thích (khoá trục) | `Ctrl+Kéo` (+ `Shift`) |
| Dịch vùng chọn 1px / 10px | Phím mũi tên / `Shift+Mũi tên` |
| Đổi độ dày nét / cỡ chữ | Lăn chuột |
| Hoàn tác / Làm lại / Xoá hình chọn | `Ctrl+Z` / `Ctrl+Y` / `Delete` |
| Đóng phiên chụp | `Esc` hoặc chuột phải |

**Phím công cụ** *(đổi được trong Cài đặt, bấm lặp để chuyển kiểu)*: `V` di chuyển · `P` bút · `L` đường thẳng · `A` mũi tên · `R` chữ nhật · `O` ellipse · `M` đánh dấu · `T` chữ · `N` đánh số · `B` làm mờ/che đen.

---

## Cấu hình & Thư mục lưu

- **Cài đặt:** `%APPDATA%\ChupNhanh\settings.txt` *(hoặc ngay cạnh `ChupNhanh.exe` khi dùng Portable)*.
- **Ảnh & Video:** lưu trong thư mục bạn chọn (chia tự động theo thư mục tháng `YYYY-MM`). Nếu chưa đặt thư mục lưu nhanh, video mặc định vào `%USERPROFILE%\Videos\ChupNhanh` *(hoặc `Captures\` khi Portable)*.

---

## Build từ mã nguồn

```sh
# Trên Windows
cargo build --release

# Build chéo từ Linux (cần mingw-w64)
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu

# Chạy unit test phần lõi
cargo test
```

Xem chi tiết thay đổi qua từng phiên bản tại [**GitHub Releases**](https://github.com/khoadev99/ChupNhanh/releases).
