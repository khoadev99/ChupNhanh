# Chụp Nhanh

**Chụp ảnh, chú thích, ghim màn hình, chụp cuộn và quay video MP4 60fps — gọn trong đúng 1 file `.exe` ~1,5 MB.**

Không cài đặt · Không Electron · Không cần FFmpeg · Thả chuột là ảnh sẵn trong clipboard.

[![Tải bản mới nhất](https://img.shields.io/github/v/release/khoadev99/ChupNhanh?label=T%E1%BA%A3i%20ChupNhanh.exe&style=for-the-badge&color=047857)](https://github.com/khoadev99/ChupNhanh/releases/latest)
![Windows 10/11](https://img.shields.io/badge/Windows-10%20%2F%2011-0078d4?style=for-the-badge)
![Rust Win32](https://img.shields.io/badge/Rust-Win32%20%2B%20tiny--skia-1f2328?style=for-the-badge)

![Chụp Nhanh — chụp vùng chọn, chú thích và thanh công cụ](docs/demo-capture.png)

## Tính năng chính

- **Chụp & chú thích tức thì** — 1 click chọn cửa sổ, tự chép clipboard khi thả chuột, giữ `Ctrl` bật kính lúp lấy mã HEX, gõ tiếng Việt (Unikey & Telex IME), 10 công cụ vẽ kèm *Kích thước*, *Kèm chữ*, *Làm mờ/Che đen* và *Viền chữ thông minh*.
- **Ghim ảnh nổi (`Ctrl+P`)** — nhiều cửa sổ nổi trên cùng, cuộn zoom `0.25×–4×`, `Ctrl+Cuộn` chỉnh độ mờ.
- **Chụp cuộn trang dài (`Ctrl+D`)** — tự lọc header/footer đứng yên, ghép mượt tới `32.768 px`.
- **Quay video MP4 (`Ctrl+R`)** — H.264 + AAC 30/60fps dùng sẵn Media Foundation & WASAPI (loa + mic), vẽ & làm mờ trực tiếp khi đang quay, `Alt+P` tạm dừng, 6 hiệu ứng chuột.
- **Gọn & Portable** — thông báo kiểu Windows Snip & Sketch, thư viện ảnh/video theo tháng kèm dung lượng, Dark/Light theo Windows, chạy Portable với `portable.txt`, tự cập nhật từ GitHub Releases.

| Cài đặt công cụ & kiểu vẽ | Thư viện ảnh / video theo tháng |
| :---: | :---: |
| ![Cài đặt công cụ](docs/demo-settings.png) | ![Thư viện lưu ảnh](docs/demo-library.png) |

<p align="center">
  <img src="docs/demo-toast.png" width="340" alt="Thông báo nổi kiểu Snip & Sketch" /><br />
  <sub>Thông báo nổi sau khi chụp/quay — xem trước, lưu hoặc ghim nhanh trong 1 click</sub>
</p>

## Dùng nhanh

1. Tải [`ChupNhanh.exe`](https://github.com/khoadev99/ChupNhanh/releases/latest) và chạy thẳng (app nằm ở khay hệ thống).
2. Bấm **`Win+Shift+S`** hoặc **`PrtSc`** để chụp.

| Phím tắt | Thao tác |
|---|---|
| `Win+Shift+S` / `PrtSc` | Chụp màn hình |
| `Enter` / `Ctrl+C` / `Ctrl+S` | Chép & đóng / Lưu PNG |
| `Ctrl+P` / `Ctrl+D` / `Ctrl+R` | Ghim ảnh / Chụp cuộn / Quay MP4 (`Alt+P` tạm dừng) |
| Giữ `Ctrl` / `Ctrl+Kéo` | Kính lúp HEX & chậm chuột / Nhân bản hình |
| `Ctrl+A` / `Ctrl+Z` / `Esc` | Cả màn hình / Hoàn tác / Đóng |
| `V` `P` `L` `A` `R` `O` `M` `T` `N` `B` | Chọn công cụ *(bấm lặp để đổi kiểu)* |

## Build từ mã nguồn

```sh
cargo build --release                                  # Windows
cargo build --release --target x86_64-pc-windows-gnu   # Cross-compile từ Linux (mingw-w64)
cargo test                                             # Chạy unit test
```

Cấu hình lưu ở `%APPDATA%\ChupNhanh\settings.txt` (hoặc cạnh `.exe` nếu có `portable.txt`). Lịch sử phiên bản xem tại [**Releases**](https://github.com/khoadev99/ChupNhanh/releases).
