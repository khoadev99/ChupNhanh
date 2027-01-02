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

/// Nhãn hiển thị tiếng Việt cho thư mục tháng (`2027-01` -> `Tháng 01/2027`, rỗng -> `Thư mục gốc`).
pub fn format_month_label(folder_name: &str) -> String {
    if folder_name.is_empty() {
        return "Thư mục gốc".into();
    }
    if is_month_folder(folder_name) {
        let year = &folder_name[0..4];
        let month = &folder_name[5..7];
        return format!("Tháng {month}/{year}");
    }
    folder_name.to_string()
}

/// Tên tệp chuẩn: `img_YYYYMMDD_HHmmss.png` hoặc `video_YYYYMMDD_HHmmss.mp4`.
pub fn media_filename(
    kind: MediaKind,
    year: u16,
    month: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
) -> String {
    let (prefix, ext) = match kind {
        MediaKind::Image => ("img", "png"),
        MediaKind::Video => ("video", "mp4"),
    };
    format!("{prefix}_{year:04}{month:02}{day:02}_{hour:02}{minute:02}{second:02}.{ext}")
}

/// Định dạng dung lượng tệp hoặc thư mục dễ đọc (`B`, `KB`, `MB`, `GB`).
pub fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < 100 * KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else if bytes < MB {
        format!("{} KB", (bytes as f64 / KB as f64).round() as u64)
    } else if bytes < GB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else {
        format!("{:.2} GB", bytes as f64 / GB as f64)
    }
}

fn is_month_folder(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 7 && b[4] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || c.is_ascii_digit())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub path: PathBuf,
    pub modified: SystemTime,
    pub kind: MediaKind,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonthGroup {
    pub key: String,
    pub label: String,
    pub path: PathBuf,
    pub file_count: usize,
    pub image_count: usize,
    pub video_count: usize,
    pub total_bytes: u64,
}

fn media_kind_of(path: &Path) -> Option<MediaKind> {
    let ext = path.extension()?;
    if ext.eq_ignore_ascii_case("png") {
        Some(MediaKind::Image)
    } else if ext.eq_ignore_ascii_case("mp4") {
        Some(MediaKind::Video)
    } else {
        None
    }
}

fn collect(folder: &Path, recurse_months: bool, out: &mut Vec<Saved>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            // Chỉ đi vào đúng các thư mục tháng do app tạo.
            if recurse_months && path.file_name().and_then(|n| n.to_str()).is_some_and(is_month_folder) {
                collect(&path, false, out);
            }
        } else if let Some(kind) = media_kind_of(&path) {
            out.push(Saved {
                path,
                modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                kind,
                size: meta.len(),
            });
        }
    }
}

/// Mọi ảnh PNG và video MP4 trong thư mục lưu (gồm các thư mục tháng), mới nhất trước.
pub fn list(folder: &str) -> Vec<Saved> {
    let mut out = Vec::new();
    if !folder.is_empty() {
        collect(Path::new(folder), true, &mut out);
    }
    out.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| b.path.cmp(&a.path)));
    out
}

/// Liệt kê các thư mục tháng/năm có chứa ảnh hoặc video (mới nhất trước), kèm tổng số lượng và dung lượng.
/// Nếu có tệp lẻ nằm trực tiếp ở thư mục gốc thì gom thành một mục `"Thư mục gốc"` ở cuối.
pub fn list_folders(folder: &str) -> Vec<MonthGroup> {
    if folder.is_empty() {
        return Vec::new();
    }
    let root = Path::new(folder);
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut months = Vec::new();
    let mut root_group = MonthGroup {
        key: String::new(),
        label: format_month_label(""),
        path: root.to_path_buf(),
        file_count: 0,
        image_count: 0,
        video_count: 0,
        total_bytes: 0,
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
            if !is_month_folder(name) {
                continue;
            }
            let mut items = Vec::new();
            collect(&path, false, &mut items);
            if items.is_empty() {
                continue;
            }
            let mut group = MonthGroup {
                key: name.to_string(),
                label: format_month_label(name),
                path,
                file_count: items.len(),
                image_count: 0,
                video_count: 0,
                total_bytes: 0,
            };
            for item in items {
                group.total_bytes += item.size;
                match item.kind {
                    MediaKind::Image => group.image_count += 1,
                    MediaKind::Video => group.video_count += 1,
                }
            }
            months.push(group);
        } else if let Some(kind) = media_kind_of(&path) {
            root_group.file_count += 1;
            root_group.total_bytes += meta.len();
            match kind {
                MediaKind::Image => root_group.image_count += 1,
                MediaKind::Video => root_group.video_count += 1,
            }
        }
    }

    months.sort_by(|a, b| b.key.cmp(&a.key));
    if root_group.file_count > 0 {
        months.push(root_group);
    }
    months
}

/// Liệt kê trực tiếp tệp ảnh/video trong một thư mục con (`key == ""` là các tệp lẻ ở thư mục gốc).
pub fn list_in_folder(folder: &str, key: &str) -> Vec<Saved> {
    if folder.is_empty() {
        return Vec::new();
    }
    let target = if key.is_empty() { Path::new(folder).to_path_buf() } else { Path::new(folder).join(key) };
    let mut out = Vec::new();
    collect(&target, false, &mut out);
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
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(month_folder(2027, 1))).unwrap();
        std::fs::create_dir_all(root.join("khac")).unwrap();
        write_png(&root.join("cu.png"), 4, 4);
        write_png(&root.join("2027-01/moi.PNG"), 800, 200);
        std::fs::write(root.join("2027-01/quay.MP4"), b"fake").unwrap();
        write_png(&root.join("khac/an.png"), 4, 4);
        std::fs::write(root.join("ghi-chu.txt"), "x").unwrap();
        let found = list(root.to_str().unwrap());
        let mut names: Vec<_> = found
            .iter()
            .map(|s| (s.path.file_name().unwrap().to_str().unwrap(), s.kind))
            .collect();
        names.sort_by_key(|(n, _)| *n);
        assert_eq!(
            names,
            [
                ("cu.png", MediaKind::Image),
                ("moi.PNG", MediaKind::Image),
                ("quay.MP4", MediaKind::Video),
            ]
        );
        assert!(found.iter().all(|s| s.size > 0));

        let big = load(&root.join("2027-01/moi.PNG")).unwrap();
        assert_eq!(&big.data()[..4], &[30, 20, 10, 255], "BGRA");
        let small = shrink(&big).unwrap();
        assert_eq!((small.width(), small.height()), (400, 100));
        assert!(load(&root.join("ghi-chu.txt")).is_none());
        assert!(list("").is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn lists_folders_sorted_with_sizes_and_filters_per_folder() {
        let root = std::env::temp_dir().join(format!("chupnhanh-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("2026-12")).unwrap();
        std::fs::create_dir_all(root.join("2027-01")).unwrap();
        std::fs::create_dir_all(root.join("2027-02")).unwrap(); // thư mục rỗng bị bỏ qua
        let p_dec = root.join("2026-12/img_20261231_235959.png");
        let p_jan_img = root.join("2027-01/img_20270102_090000.png");
        let p_jan_vid = root.join("2027-01/video_20270102_091500.mp4");
        let p_root = root.join("img_20260101_000000.png");
        write_png(&p_dec, 10, 10);
        write_png(&p_jan_img, 10, 10);
        std::fs::write(&p_jan_vid, vec![0u8; 2048]).unwrap();
        write_png(&p_root, 10, 10);

        let folders = list_folders(root.to_str().unwrap());
        assert_eq!(folders.len(), 3);
        assert_eq!(folders[0].key, "2027-01");
        assert_eq!(folders[0].label, "Tháng 01/2027");
        assert_eq!((folders[0].file_count, folders[0].image_count, folders[0].video_count), (2, 1, 1));
        assert_eq!(
            folders[0].total_bytes,
            std::fs::metadata(&p_jan_img).unwrap().len() + 2048
        );
        assert_eq!(folders[1].key, "2026-12");
        assert_eq!(folders[1].label, "Tháng 12/2026");
        assert_eq!(folders[2].key, "");
        assert_eq!(folders[2].label, "Thư mục gốc");

        let jan = list_in_folder(root.to_str().unwrap(), "2027-01");
        assert_eq!(jan.len(), 2);
        let root_only = list_in_folder(root.to_str().unwrap(), "");
        assert_eq!(root_only.len(), 1);
        assert_eq!(root_only[0].path, p_root);

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn media_filename_and_format_size() {
        assert_eq!(
            media_filename(MediaKind::Image, 2027, 1, 2, 15, 4, 9),
            "img_20270102_150409.png"
        );
        assert_eq!(
            media_filename(MediaKind::Video, 2027, 1, 2, 15, 4, 9),
            "video_20270102_150409.mp4"
        );
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(256 * 1024), "256 KB");
        assert_eq!(format_size(3 * 1024 * 1024 + 512 * 1024), "3.5 MB");
        assert_eq!(format_month_label("2027-01"), "Tháng 01/2027");
        assert_eq!(format_month_label(""), "Thư mục gốc");
    }

    #[test]
    fn month_folder_is_zero_padded() {
        assert_eq!(month_folder(2027, 3), "2027-03");
        assert!(is_month_folder("2027-03"));
        assert!(!is_month_folder("2027-3a"));
    }
}
