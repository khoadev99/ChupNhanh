//! Hàm vẽ cơ bản trên Pixmap thứ tự BGRA.

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform,
};
use unicode_normalization::UnicodeNormalization;

use crate::editor::{Area, Point};
use crate::settings::Rgb;

pub struct Fonts {
    pub regular: FontVec,
    pub bold: FontVec,
    /// Font người dùng chọn cho công cụ chữ; không có thì dùng `bold`.
    pub text: Option<FontVec>,
}

/// Đổi chỗ đỏ và xanh dương để khớp bộ đệm BGRA.
pub fn color(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::from_rgba8(b, g, r, a)
}

pub fn color_rgb(rgb: Rgb, a: u8) -> Color {
    color(rgb.0, rgb.1, rgb.2, a)
}

/// Trộn tuyến tính giữa hai màu RGB theo hệ số `t` trong `[0.0, 1.0]`.
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let lerp = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    (lerp(a.0, b.0), lerp(a.1, b.1), lerp(a.2, b.2))
}

/// Độ chói tương đối chuẩn WCAG 2.1 (sRGB linearization).
pub fn relative_luminance(rgb: Rgb) -> f32 {
    let ch = |c: u8| {
        let v = c as f32 / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(rgb.0) + 0.7152 * ch(rgb.1) + 0.0722 * ch(rgb.2)
}

/// Tỷ lệ tương phản WCAG 2.1 giữa hai màu RGB (`1.0..=21.0`).
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Điều chỉnh màu nhấn khi dùng làm chữ/biểu tượng trên nền `bg` để đạt tối thiểu `min_ratio`.
pub fn text_on_bg(accent: Rgb, bg: Rgb, dark: bool, min_ratio: f32) -> Rgb {
    let goal = if dark { (255, 255, 255) } else { (20, 20, 26) };
    for step in 0..=20 {
        let cand = mix(accent, goal, step as f32 * 0.05);
        if contrast_ratio(cand, bg) >= min_ratio {
            return cand;
        }
    }
    goal
}

/// Điều chỉnh màu nhấn khi dùng làm chữ/biểu tượng để đạt chuẩn WCAG AA (`>= 5.2:1`) trên nền sáng/tối.
pub fn accent_for_text(accent: Rgb, dark: bool) -> Rgb {
    let bg = if dark { (28, 28, 34) } else { (252, 252, 254) };
    text_on_bg(accent, bg, dark, 5.2)
}

fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = true;
    p
}

pub fn fill_area(pixmap: &mut Pixmap, a: Area, c: Color) {
    if let Some(r) = Rect::from_ltrb(a.left, a.top, a.right, a.bottom) {
        pixmap.fill_rect(r, &paint(c), Transform::identity(), None);
    }
}

pub fn fill(pixmap: &mut Pixmap, path: Option<Path>, c: Color) {
    fill_transform(pixmap, path, c, Transform::identity());
}

pub fn fill_transform(pixmap: &mut Pixmap, path: Option<Path>, c: Color, transform: Transform) {
    if let Some(path) = path {
        pixmap.fill_path(&path, &paint(c), FillRule::Winding, transform, None);
    }
}

pub fn stroke(pixmap: &mut Pixmap, path: Option<Path>, width: f32, c: Color) {
    stroke_transform(pixmap, path, width, c, Transform::identity());
}

pub fn stroke_transform(pixmap: &mut Pixmap, path: Option<Path>, width: f32, c: Color, transform: Transform) {
    if let Some(path) = path {
        let s = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        pixmap.stroke_path(&path, &paint(c), &s, transform, None);
    }
}

pub fn polyline(points: &[Point], closed: bool) -> Option<Path> {
    let mut b = PathBuilder::new();
    let first = points.first()?;
    b.move_to(first.x, first.y);
    if points.len() == 1 {
        b.line_to(first.x + 0.01, first.y);
    }
    for p in &points[1..] {
        b.line_to(p.x, p.y);
    }
    if closed {
        b.close();
    }
    b.finish()
}

pub fn circle(center: Point, radius: f32) -> Option<Path> {
    PathBuilder::from_circle(center.x, center.y, radius)
}

pub fn text_width(font: &FontVec, size: f32, text: &str) -> f32 {
    let scaled = font.as_scaled(PxScale::from(size));
    let mut width = 0.0;
    let mut previous = None;
    for c in text.nfc() {
        let id = scaled.glyph_id(c);
        if let Some(p) = previous {
            width += scaled.kern(p, id);
        }
        width += scaled.h_advance(id);
        previous = Some(id);
    }
    width
}

pub fn line_height(font: &FontVec, size: f32) -> f32 {
    let scaled = font.as_scaled(PxScale::from(size));
    scaled.height() + scaled.line_gap()
}

/// Vẽ một dòng chữ, (x, y) là góc trên trái của dòng (dành cho nền đục).
pub fn text(pixmap: &mut Pixmap, font: &FontVec, size: f32, x: f32, y: f32, content: &str, rgb: (u8, u8, u8)) {
    text_alpha(pixmap, font, size, x, y, content, rgb);
}

/// Vẽ một dòng chữ có trộn alpha nhân sẵn (premultiplied BGRA), an toàn cho cả Pixmap trong suốt khi xoay chữ.
pub fn text_alpha(pixmap: &mut Pixmap, font: &FontVec, size: f32, x: f32, y: f32, content: &str, rgb: (u8, u8, u8)) {
    let scaled = font.as_scaled(PxScale::from(size));
    let baseline = y + scaled.ascent();
    let mut pen = x;
    let mut previous = None;
    let (width, height) = (pixmap.width() as i32, pixmap.height() as i32);
    let data = pixmap.data_mut();
    let source = [rgb.2 as f32, rgb.1 as f32, rgb.0 as f32];
    for c in content.nfc() {
        let id = scaled.glyph_id(c);
        if let Some(p) = previous {
            pen += scaled.kern(p, id);
        }
        previous = Some(id);
        let glyph = id.with_scale_and_position(PxScale::from(size), point(pen, baseline));
        pen += scaled.h_advance(id);
        let Some(outline) = font.outline_glyph(glyph) else { continue };
        let bounds = outline.px_bounds();
        outline.draw(|gx, gy, coverage| {
            let px = bounds.min.x as i32 + gx as i32;
            let py = bounds.min.y as i32 + gy as i32;
            if px < 0 || py < 0 || px >= width || py >= height {
                return;
            }
            let i = ((py * width + px) * 4) as usize;
            let a = coverage.clamp(0.0, 1.0);
            let inv = 1.0 - a;
            let dst_a = data[i + 3] as f32 / 255.0;
            for k in 0..3 {
                data[i + k] = (source[k] * a + data[i + k] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            }
            data[i + 3] = ((a + dst_a * inv) * 255.0).round().clamp(0.0, 255.0) as u8;
        });
    }
}

/// Làm mờ kiểu pixel: mỗi ô vuông được thay bằng màu trung bình của ô.
pub fn pixelate(pixmap: &mut Pixmap, area: Area, block: usize) {
    let width = pixmap.width() as usize;
    let height = pixmap.height() as usize;
    let left = area.left.max(0.0) as usize;
    let top = area.top.max(0.0) as usize;
    let right = (area.right.max(0.0) as usize).min(width);
    let bottom = (area.bottom.max(0.0) as usize).min(height);
    let block = block.max(2);
    let data = pixmap.data_mut();
    // Ô cuối được gộp vào ô liền trước để không còn ô quá nhỏ (dễ lộ nội dung).
    let edges = |from: usize, to: usize| {
        let mut list: Vec<usize> = (from..to).step_by(block).collect();
        if list.len() > 1 && to - list[list.len() - 1] < block {
            list.pop();
        }
        list.push(to);
        list
    };
    if left >= right || top >= bottom {
        return;
    }
    let xs = edges(left, right);
    for row in edges(top, bottom).windows(2) {
        for column in xs.windows(2) {
            let mut sum = [0u32; 3];
            let mut count = 0u32;
            for y in row[0]..row[1] {
                for x in column[0]..column[1] {
                    let i = (y * width + x) * 4;
                    for k in 0..3 {
                        sum[k] += data[i + k] as u32;
                    }
                    count += 1;
                }
            }
            for y in row[0]..row[1] {
                for x in column[0]..column[1] {
                    let i = (y * width + x) * 4;
                    for k in 0..3 {
                        data[i + k] = (sum[k] / count) as u8;
                    }
                }
            }
        }
    }
}

/// Làm tối ảnh nền BGRA và chép nền gốc (ép alpha = 255) trong MỘT lượt duyệt bộ nhớ (SWAR u32).
pub fn dim_bgra_into(src_bgra: &[u8], bg_out: &mut [u8], dim_out: &mut [u8], percent: u32) {
    let keep = (100 - percent.min(100)) * 256 / 100;
    for ((src, bg), dim) in src_bgra
        .chunks_exact(4)
        .zip(bg_out.chunks_exact_mut(4))
        .zip(dim_out.chunks_exact_mut(4))
    {
        let px = u32::from_le_bytes([src[0], src[1], src[2], 255]);
        bg.copy_from_slice(&px.to_le_bytes());
        // SWAR: nhân kênh B và R song song, nhân G riêng, ép alpha = 255.
        let br = (((px & 0x00FF_00FF) * keep) >> 8) & 0x00FF_00FF;
        let g = (((px & 0x0000_FF00) * keep) >> 8) & 0x0000_FF00;
        let dpx = br | g | 0xFF00_0000;
        dim.copy_from_slice(&dpx.to_le_bytes());
    }
}

/// Làm tối một bộ đệm BGRA tại chỗ (dùng cho `render::dimmed`).
pub fn dim_bgra_slice(src_bgra: &[u8], dim_out: &mut [u8], percent: u32) {
    let keep = (100 - percent.min(100)) * 256 / 100;
    for (src, dim) in src_bgra.chunks_exact(4).zip(dim_out.chunks_exact_mut(4)) {
        let px = u32::from_le_bytes([src[0], src[1], src[2], 255]);
        let br = (((px & 0x00FF_00FF) * keep) >> 8) & 0x00FF_00FF;
        let g = (((px & 0x0000_FF00) * keep) >> 8) & 0x0000_FF00;
        dim.copy_from_slice(&(br | g | 0xFF00_0000).to_le_bytes());
    }
}

/// Căn toạ độ theo tâm pixel cho nét lẻ và biên pixel cho nét chẵn để đường ngang/dọc sắc nét.
pub fn snap_coord(v: f32, stroke_width: f32) -> f32 {
    let w = stroke_width.round().max(1.0) as i32;
    if w % 2 == 1 {
        v.floor() + 0.5
    } else {
        v.round()
    }
}

/// Vẽ nét có đầu vuông cho đường ngang/dọc hoặc khung chữ nhật không xoay (không mờ mép).
pub fn stroke_crisp(pixmap: &mut Pixmap, path: Option<Path>, width: f32, c: Color) {
    if let Some(path) = path {
        let s = Stroke {
            width,
            line_cap: LineCap::Square,
            line_join: LineJoin::Miter,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint(c), &s, Transform::identity(), None);
    }
}

/// Lấy mẫu màu RGB trung bình của vùng ảnh nền dưới chữ (lấy thưa để cực nhanh).
pub fn sample_bg_rgb(pixmap: &Pixmap, area: Area) -> Option<Rgb> {
    let w = pixmap.width() as i32;
    let h = pixmap.height() as i32;
    let x0 = (area.left.floor() as i32).clamp(0, w);
    let y0 = (area.top.floor() as i32).clamp(0, h);
    let x1 = (area.right.ceil() as i32).clamp(0, w);
    let y1 = (area.bottom.ceil() as i32).clamp(0, h);
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let step_x = ((x1 - x0) / 16).max(1);
    let step_y = ((y1 - y0) / 12).max(1);
    let data = pixmap.data();
    let stride = pixmap.width() as usize * 4;
    let (mut sr, mut sg, mut sb, mut n) = (0u64, 0u64, 0u64, 0u64);
    let mut y = y0;
    while y < y1 {
        let mut x = x0;
        while x < x1 {
            let i = y as usize * stride + x as usize * 4;
            if data[i + 3] > 200 {
                sb += data[i] as u64;
                sg += data[i + 1] as u64;
                sr += data[i + 2] as u64;
                n += 1;
            }
            x += step_x;
        }
        y += step_y;
    }
    Some((sr.checked_div(n)? as u8, (sg / n) as u8, (sb / n) as u8))
}

/// Tự chọn màu viền chữ khi tương phản với nền < 3.5:1; nền đã rõ thì không vẽ viền.
pub fn smart_halo_color(ink: Rgb, bg: Rgb) -> Option<Rgb> {
    if contrast_ratio(ink, bg) >= 3.5 {
        return None;
    }
    let white = (255, 255, 255);
    let dark = (18, 18, 24);
    if contrast_ratio(ink, white) >= contrast_ratio(ink, dark) {
        Some(white)
    } else {
        Some(dark)
    }
}

/// Vẽ chữ có viền halo 8 hướng tuỳ chọn để luôn đọc rõ trên mọi nền.
#[allow(clippy::too_many_arguments)]
pub fn text_alpha_halo(
    pixmap: &mut Pixmap,
    font: &FontVec,
    size: f32,
    x: f32,
    y: f32,
    content: &str,
    rgb: Rgb,
    halo: Option<Rgb>,
    scale: f32,
) {
    if let Some(h) = halo {
        let r = (1.3 * scale).clamp(1.0, 2.5);
        let d = r * std::f32::consts::FRAC_1_SQRT_2;
        for (ox, oy) in [
            (-r, 0.0),
            (r, 0.0),
            (0.0, -r),
            (0.0, r),
            (-d, -d),
            (d, -d),
            (-d, d),
            (d, d),
        ] {
            text_alpha(pixmap, font, size, x + ox, y + oy, content, h);
        }
    }
    text_alpha(pixmap, font, size, x, y, content, rgb);
}

/// Tìm chỉ số ký tự gần hoành độ tương đối `rel_x` nhất trên một dòng chữ (hỗ trợ tiếng Việt NFC).
pub fn char_index_at(font: &FontVec, size: f32, line: &str, rel_x: f32) -> usize {
    if rel_x <= 0.0 {
        return 0;
    }
    let scaled = font.as_scaled(PxScale::from(size));
    let mut pen = 0.0f32;
    let mut prev = None;
    // Duyệt theo chuỗi gốc để chỉ số khớp với `text_cursor` (char index).
    let chars: Vec<char> = line.chars().collect();
    for (idx, &ch) in chars.iter().enumerate() {
        let mut advance = 0.0f32;
        for nfc_c in ch.to_string().nfc() {
            let id = scaled.glyph_id(nfc_c);
            if let Some(p) = prev {
                advance += scaled.kern(p, id);
            }
            advance += scaled.h_advance(id);
            prev = Some(id);
        }
        if rel_x < pen + advance * 0.5 {
            return idx;
        }
        pen += advance;
    }
    chars.len()
}

/// Trả về khoảng ký tự `(start, end)` của từ chứa vị trí `char_idx` (dùng khi nhấp đúp bôi đen).
pub fn word_range_at(text: &str, char_idx: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return (0, 0);
    }
    let idx = char_idx.min(chars.len() - 1);
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    if is_word(chars[idx]) {
        let mut start = idx;
        while start > 0 && is_word(chars[start - 1]) {
            start -= 1;
        }
        let mut end = idx + 1;
        while end < chars.len() && is_word(chars[end]) {
            end += 1;
        }
        (start, end)
    } else if chars[idx] == '\n' {
        (idx, idx + 1)
    } else {
        let mut start = idx;
        while start > 0 && !is_word(chars[start - 1]) && chars[start - 1] != '\n' {
            start -= 1;
        }
        let mut end = idx + 1;
        while end < chars.len() && !is_word(chars[end]) && chars[end] != '\n' {
            end += 1;
        }
        (start, end)
    }
}

/// Cắt bo góc mềm (anti-aliased) trên 4 góc của Pixmap nguồn.
pub fn round_corners(pixmap: &mut Pixmap, radius: f32) {
    let (w, h) = (pixmap.width() as f32, pixmap.height() as f32);
    let r = radius.max(0.0).min(w * 0.5).min(h * 0.5);
    if r <= 0.5 {
        return;
    }
    let wi = pixmap.width() as usize;
    let hi = pixmap.height() as usize;
    let data = pixmap.data_mut();
    let max_y = (r.ceil() as usize).min(hi / 2);
    let max_x = (r.ceil() as usize).min(wi / 2);
    for y in 0..max_y {
        let fy = y as f32 + 0.5;
        if fy >= r {
            continue;
        }
        for x in 0..max_x {
            let fx = x as f32 + 0.5;
            if fx >= r {
                continue;
            }
            let cov = (r + 0.5 - (r - fx).hypot(r - fy)).clamp(0.0, 1.0);
            if cov >= 1.0 {
                continue;
            }
            for (px, py) in [
                (x, y),
                (wi - 1 - x, y),
                (x, hi - 1 - y),
                (wi - 1 - x, hi - 1 - y),
            ] {
                let i = (py * wi + px) * 4;
                for c in &mut data[i..i + 4] {
                    *c = (*c as f32 * cov).round() as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_font() -> FontVec {
        FontVec::try_from_vec(
            std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf").unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn dim_bgra_into_matches_reference_and_forces_opaque_alpha() {
        let src = [200u8, 100, 50, 0, 255, 0, 128, 17, 10, 20, 30, 255];
        let mut bg = [0u8; 12];
        let mut dim = [0u8; 12];
        dim_bgra_into(&src, &mut bg, &mut dim, 60);
        let keep = (100 - 60) * 256 / 100;
        for i in 0..3 {
            let at = i * 4;
            assert_eq!(&bg[at..at + 4], &[src[at], src[at + 1], src[at + 2], 255]);
            for k in 0..3 {
                assert_eq!(dim[at + k], ((src[at + k] as u32 * keep) >> 8) as u8);
            }
            assert_eq!(dim[at + 3], 255);
        }
    }

    #[test]
    fn snap_coord_distinguishes_odd_and_even_widths() {
        assert_eq!(snap_coord(10.2, 1.0), 10.5);
        assert_eq!(snap_coord(10.9, 3.0), 10.5);
        assert_eq!(snap_coord(10.2, 2.0), 10.0);
        assert_eq!(snap_coord(10.6, 4.0), 11.0);
    }

    #[test]
    fn smart_halo_only_triggers_when_low_contrast() {
        assert_eq!(smart_halo_color((255, 255, 255), (20, 20, 26)), None);
        assert_eq!(smart_halo_color((20, 20, 26), (255, 255, 255)), None);
        assert_eq!(smart_halo_color((250, 250, 250), (255, 255, 255)), Some((18, 18, 24)));
        assert_eq!(smart_halo_color((30, 30, 35), (20, 20, 25)), Some((255, 255, 255)));
    }

    #[test]
    fn char_index_and_word_range_handle_vietnamese() {
        let font = test_font();
        let line = "Xin chào Việt Nam";
        assert_eq!(char_index_at(&font, 20.0, line, -5.0), 0);
        assert_eq!(char_index_at(&font, 20.0, line, 10_000.0), line.chars().count());
        let mid_x = text_width(&font, 20.0, "Xin ch");
        let idx = char_index_at(&font, 20.0, line, mid_x);
        assert!((5..=7).contains(&idx));
        assert_eq!(word_range_at(line, 5), (4, 8)); // "chào"
        assert_eq!(word_range_at(line, 10), (9, 13)); // "Việt"
    }
}
