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
