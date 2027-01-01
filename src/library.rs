//! Ảnh đã lưu: thư mục theo tháng, danh sách ảnh gần đây và ảnh thu nhỏ. Không phụ thuộc Windows.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use tiny_skia::Pixmap;

/// Số ảnh hiện trên một trang.
pub const PAGE: usize = 8;
const THUMB_WIDTH: u32 = 400;
const THUMB_HEIGHT: u32 = 260;
/// Ảnh lớn hơn mức này (pixel) không được giải mã, tránh treo cửa sổ.
const MAX_PIXELS: u64 = 64_000_000;

/// Tên thư mục con theo tháng, kiểu ShareX: `2027-01`.
pub fn month_folder(year: u16, month: u16) -> String {
    format!("{year:04}-{month:02}")
}

fn is_month_folder(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 7 && b[4] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || c.is_ascii_digit())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub path: PathBuf,
    pub modified: SystemTime,
}

fn collect(folder: &Path, root: bool, out: &mut Vec<Saved>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            // Chỉ đi vào đúng các thư mục tháng do app tạo.
            if root && path.file_name().and_then(|n| n.to_str()).is_some_and(is_month_folder) {
                collect(&path, false, out);
            }
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
            out.push(Saved { path, modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH) });
        }
    }
}

/// Mọi ảnh PNG trong thư mục lưu (gồm các thư mục tháng), mới nhất trước.
pub fn list(folder: &str) -> Vec<Saved> {
    let mut out = Vec::new();
    if !folder.is_empty() {
        collect(Path::new(folder), true, &mut out);
    }
    out.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| b.path.cmp(&a.path)));
    out
}

/// Đọc file PNG thành Pixmap BGRA đục (phần trong suốt đặt lên nền trắng).
pub fn load(path: &Path) -> Option<Pixmap> {
    let file = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let mut decoder = png::Decoder::new(file);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.width as u64 * info.height as u64 > MAX_PIXELS {
        return None;
    }
    let mut data = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut data).ok()?;
    let channels = frame.color_type.samples();
    let mut out = Pixmap::new(frame.width, frame.height)?;
    for (target, source) in out.data_mut().chunks_exact_mut(4).zip(data[..frame.buffer_size()].chunks_exact(channels)) {
        let (r, g, b, a) = match *source {
            [v] => (v, v, v, 255),
            [v, a] => (v, v, v, a),
            [r, g, b] => (r, g, b, 255),
            [r, g, b, a] => (r, g, b, a),
            _ => return None,
        };
        let over = |c: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8;
        target.copy_from_slice(&[over(b), over(g), over(r), 255]);
    }
    Some(out)
}

/// Thu nhỏ bằng cách lấy trung bình từng ô; ảnh đã nhỏ thì giữ nguyên.
pub fn shrink(image: &Pixmap) -> Option<Pixmap> {
    let (w, h) = (image.width(), image.height());
    let ratio = (THUMB_WIDTH as f32 / w as f32).min(THUMB_HEIGHT as f32 / h as f32).min(1.0);
    let tw = ((w as f32 * ratio).round() as u32).max(1);
    let th = ((h as f32 * ratio).round() as u32).max(1);
    let mut out = Pixmap::new(tw, th)?;
    let span = |i: u32, from: u32, to: u32| {
        let a = (i as u64 * from as u64 / to as u64) as usize;
        let b = ((i as u64 + 1) * from as u64 / to as u64) as usize;
        a..b.max(a + 1)
    };
    let data = image.data();
    for (i, px) in out.data_mut().chunks_exact_mut(4).enumerate() {
        let (x, y) = (i as u32 % tw, i as u32 / tw);
        let mut sum = [0u64; 3];
        let mut count = 0u64;
        for sy in span(y, h, th) {
            for sx in span(x, w, tw) {
                let at = (sy * w as usize + sx) * 4;
                for k in 0..3 {
                    sum[k] += data[at + k] as u64;
                }
                count += 1;
            }
        }
        px.copy_from_slice(&[(sum[0] / count) as u8, (sum[1] / count) as u8, (sum[2] / count) as u8, 255]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_png(path: &Path, w: u32, h: u32) {
        let mut image = Pixmap::new(w, h).unwrap();
        image.fill(tiny_skia::Color::from_rgba8(10, 20, 30, 255));
        image.save_png(path).unwrap();
    }

    #[test]
    fn lists_root_and_month_folders_only() {
        let root = std::env::temp_dir().join(format!("chupnhanh-lib-{}", std::process::id()));
        std::fs::create_dir_all(root.join(month_folder(2027, 1))).unwrap();
        std::fs::create_dir_all(root.join("khac")).unwrap();
        write_png(&root.join("cu.png"), 4, 4);
        write_png(&root.join("2027-01/moi.PNG"), 800, 200);
        write_png(&root.join("khac/an.png"), 4, 4);
        std::fs::write(root.join("ghi-chu.txt"), "x").unwrap();
        let found = list(root.to_str().unwrap());
        let mut names: Vec<_> = found.iter().map(|s| s.path.file_name().unwrap().to_str().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["cu.png", "moi.PNG"]);

        let big = load(&root.join("2027-01/moi.PNG")).unwrap();
        assert_eq!(&big.data()[..4], &[30, 20, 10, 255], "BGRA");
        let small = shrink(&big).unwrap();
        assert_eq!((small.width(), small.height()), (400, 100));
        assert!(load(&root.join("ghi-chu.txt")).is_none());
        assert!(list("").is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn month_folder_is_zero_padded() {
        assert_eq!(month_folder(2027, 3), "2027-03");
        assert!(is_month_folder("2027-03"));
        assert!(!is_month_folder("2027-3a"));
    }
}
