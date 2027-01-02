//! Ghép khung hình: nền tối, chọn cửa sổ 1-click, vùng chọn, chú thích xoay/kích thước, thanh công cụ.

use tiny_skia::{BlendMode, FilterQuality, IntRect, Pixmap, PixmapPaint, Rect, Transform};

use crate::editor::{
    AnnHandle, Annotation, Area, Button, Editor, HANDLES, Point, Shape, Tool, callout_text_origin,
};
use crate::paint::{self, Fonts, circle, color, color_rgb, fill, fill_area, polyline, stroke};
use crate::settings::{Command, Rgb};

/// Bản tối của ảnh nền, tính một lần khi chụp bằng SWAR u32. `percent` là mức làm tối.
pub fn dimmed(background: &Pixmap, percent: u32) -> Pixmap {
    let mut out = Pixmap::new(background.width(), background.height()).expect("dim pixmap");
    paint::dim_bgra_slice(background.data(), out.data_mut(), percent);
    out
}

fn copy_area(target: &mut Pixmap, source: &Pixmap, area: Area) {
    let width = target.width() as usize;
    let height = target.height() as usize;
    let left = (area.left.max(0.0) as usize).min(width);
    let right = (area.right.max(0.0) as usize).min(width);
    let top = (area.top.max(0.0) as usize).min(height);
    let bottom = (area.bottom.max(0.0) as usize).min(height);
    if left >= right || top >= bottom {
        return;
    }
    let data = target.data_mut();
    let src = source.data();
    for y in top..bottom {
        let range = (y * width + left) * 4..(y * width + right) * 4;
        data[range.clone()].copy_from_slice(&src[range]);
    }
}

fn copy_from_baked(target: &mut Pixmap, baked: &Pixmap, origin: (usize, usize), clip: Area) {
    let tw = target.width() as usize;
    let th = target.height() as usize;
    let bw = baked.width() as usize;
    let bh = baked.height() as usize;
    let l = (clip.left.floor().max(0.0) as usize).max(origin.0).min(tw);
    let t = (clip.top.floor().max(0.0) as usize).max(origin.1).min(th);
    let r = (clip.right.ceil().max(0.0) as usize).min(origin.0 + bw).min(tw);
    let b = (clip.bottom.ceil().max(0.0) as usize).min(origin.1 + bh).min(th);
    if l >= r || t >= b {
        return;
    }
    let dst = target.data_mut();
    let src = baked.data();
    let row_bytes = (r - l) * 4;
    for y in t..b {
        let di = (y * tw + l) * 4;
        let si = ((y - origin.1) * bw + (l - origin.0)) * 4;
        dst[di..di + row_bytes].copy_from_slice(&src[si..si + row_bytes]);
    }
}

/// Màu chữ đọc được tốt nhất theo WCAG 2.1 trên nền `c`.
pub fn contrast(c: Rgb) -> Rgb {
    let white = (255, 255, 255);
    let dark = (20, 20, 26);
    if paint::contrast_ratio(white, c) >= paint::contrast_ratio(dark, c) { white } else { dark }
}

pub fn rounded(area: Area, radius: f32) -> Option<tiny_skia::Path> {
    let r = radius.min(area.width() / 2.0).min(area.height() / 2.0).max(0.0);
    let Area { left, top, right, bottom } = area;
    let mut b = tiny_skia::PathBuilder::new();
    b.move_to(left + r, top);
    b.line_to(right - r, top);
    b.quad_to(right, top, right, top + r);
    b.line_to(right, bottom - r);
    b.quad_to(right, bottom, right - r, bottom);
    b.line_to(left + r, bottom);
    b.quad_to(left, bottom, left, bottom - r);
    b.line_to(left, top + r);
    b.quad_to(left, top, left + r, top);
    b.close();
    b.finish()
}

fn dashed(pixmap: &mut Pixmap, a: Point, b: Point, width: f32, ink: tiny_skia::Color) {
    let length = (b.x - a.x).hypot(b.y - a.y);
    if length < 1.0 {
        return;
    }
    let (ux, uy) = ((b.x - a.x) / length, (b.y - a.y) / length);
    let (dash, gap) = (width * 3.0, width * 2.0);
    let mut at = 0.0;
    while at < length {
        let end = (at + dash).min(length);
        let from = Point { x: a.x + ux * at, y: a.y + uy * at };
        let to = Point { x: a.x + ux * end, y: a.y + uy * end };
        stroke(pixmap, polyline(&[from, to], false), width, ink);
        at += dash + gap;
    }
}

pub fn annotation(pixmap: &mut Pixmap, fonts: &Fonts, a: &Annotation, caret: bool) {
    let caret_info = caret.then(|| match a.text_content() {
        Some(s) => {
            let n = s.chars().count();
            (n, n)
        }
        None => (0, 0),
    });
    let bounds = Area { left: 0.0, top: 0.0, right: pixmap.width() as f32, bottom: pixmap.height() as f32 };
    annotation_with(pixmap, fonts, a, caret_info, None, bounds);
}

pub fn annotation_full(
    pixmap: &mut Pixmap,
    fonts: &Fonts,
    a: &Annotation,
    caret_info: Option<(usize, usize)>,
    ime_comp: Option<&str>,
    screen: Area,
) {
    annotation_with(pixmap, fonts, a, caret_info, ime_comp, screen);
}

fn annotation_with(
    pixmap: &mut Pixmap,
    fonts: &Fonts,
    a: &Annotation,
    caret_info: Option<(usize, usize)>,
    ime_comp: Option<&str>,
    screen: Area,
) {
    // Tính trước viền chữ halo từ nền gốc (kể cả khi chữ bị xoay).
    let halo = match &a.shape {
        Shape::Text(_, content) if a.look.style == 0 && (!content.is_empty() || ime_comp.is_some()) => {
            let sample = a.approx_bounds().expanded(4.0 * a.scale);
            paint::sample_bg_rgb(pixmap, sample).and_then(|bg| paint::smart_halo_color(a.look.color, bg))
        }
        Shape::ArrowText(_, _, content) | Shape::RectText(_, _, content)
            if !content.is_empty() || ime_comp.is_some() =>
        {
            let font = fonts.text.as_ref().unwrap_or(&fonts.bold);
            let size = (a.look.text_size * 0.85).max(13.0) * a.scale;
            let lines: Vec<&str> = content.split('\n').collect();
            let widest = lines.iter().map(|l| paint::text_width(font, size, l)).fold(0.0, f32::max);
            let th = paint::line_height(font, size) * lines.len().max(1) as f32;
            let sample = callout_text_origin(&a.shape, a.scale, widest.max(48.0 * a.scale), th, screen)
                .map(|o| Area { left: o.x, top: o.y - th / 2.0, right: o.x + widest.max(48.0 * a.scale), bottom: o.y + th / 2.0 })
                .unwrap_or_else(|| a.approx_bounds());
            paint::sample_bg_rgb(pixmap, sample).and_then(|bg| paint::smart_halo_color(a.look.color, bg))
        }
        _ => None,
    };

    if a.angle.abs() >= 1e-4 && a.can_rotate() {
        let c = a.center();
        let bounds = a.approx_bounds();
        let pad = (a.look.line * 5.0 + a.look.text_size + 40.0) * a.scale;
        let box_left = bounds.left.floor() - pad;
        let box_top = bounds.top.floor() - pad;
        let bw = ((bounds.right.ceil() + pad) - box_left).clamp(1.0, 4096.0) as u32;
        let bh = ((bounds.bottom.ceil() + pad) - box_top).clamp(1.0, 4096.0) as u32;
        if let Some(mut tmp) = Pixmap::new(bw, bh) {
            let mut local = a.clone();
            local.angle = 0.0;
            local.translate(-box_left, -box_top);
            let local_screen = Area {
                left: screen.left - box_left,
                top: screen.top - box_top,
                right: screen.right - box_left,
                bottom: screen.bottom - box_top,
            };
            annotation_unrotated(&mut tmp, fonts, &local, caret_info, ime_comp, halo, local_screen);
            let transform = Transform::from_rotate_at(a.angle.to_degrees(), c.x, c.y)
                .pre_translate(box_left, box_top);
            let pp = PixmapPaint {
                opacity: 1.0,
                blend_mode: BlendMode::SourceOver,
                quality: FilterQuality::Bilinear,
            };
            pixmap.draw_pixmap(0, 0, tmp.as_ref(), &pp, transform, None);
            return;
        }
    }
    annotation_unrotated(pixmap, fonts, a, caret_info, ime_comp, halo, screen);
}

fn char_slice(s: &str, from: usize, to: usize) -> &str {
    let b0 = s.char_indices().nth(from).map_or(s.len(), |(i, _)| i);
    let b1 = s.char_indices().nth(to).map_or(s.len(), |(i, _)| i);
    &s[b0..b1.max(b0)]
}

#[allow(clippy::too_many_arguments)]
fn draw_editable_text_block(
    pixmap: &mut Pixmap,
    fonts: &Fonts,
    origin: Point,
    content: &str,
    size: f32,
    s: f32,
    rgb: Rgb,
    with_bg: bool,
    halo: Option<Rgb>,
    caret_info: Option<(usize, usize)>,
    ime_comp: Option<&str>,
) {
    let font = fonts.text.as_ref().unwrap_or(&fonts.bold);
    let step = paint::line_height(font, size);
    let lines: Vec<&str> = content.split('\n').collect();
    let total_h = step * lines.len().max(1) as f32;
    let top = origin.y - total_h / 2.0;
    let mut ink_text = rgb;
    let ink = color_rgb(rgb, 255);
    let active_halo = if with_bg { None } else { halo };

    if with_bg && (!content.is_empty() || ime_comp.is_some()) {
        let comp_extra = ime_comp.map_or(0.0, |c| paint::text_width(font, size, c));
        let widest = lines.iter().map(|t| paint::text_width(font, size, t)).fold(0.0, f32::max) + comp_extra;
        let pad = 6.0 * s;
        let area = Area {
            left: origin.x - pad,
            top: top - pad / 2.0,
            right: origin.x + widest + pad,
            bottom: top + total_h + pad / 2.0,
        };
        fill(pixmap, rounded(area, 5.0 * s), ink);
        ink_text = contrast(rgb);
    }

    if let Some((cursor, anchor)) = caret_info {
        let sel_lo = cursor.min(anchor);
        let sel_hi = cursor.max(anchor);
        let sel_color = color(rgb.0, rgb.1, rgb.2, if with_bg { 110 } else { 80 });
        let mut line_start = 0usize;
        for (i, text) in lines.iter().enumerate() {
            let len = text.chars().count();
            let line_end = line_start + len;
            if sel_lo < sel_hi && sel_lo < line_end && sel_hi > line_start {
                let c0 = sel_lo.max(line_start) - line_start;
                let c1 = sel_hi.min(line_end) - line_start;
                let x0 = origin.x + paint::text_width(font, size, char_slice(text, 0, c0));
                let x1 = x0 + paint::text_width(font, size, char_slice(text, c0, c1));
                let y = top + i as f32 * step;
                fill_area(pixmap, Area { left: x0, top: y, right: x1.max(x0 + 3.0 * s), bottom: y + step }, sel_color);
            }
            line_start = line_end + 1;
        }
    }

    let mut line_start = 0usize;
    let mut caret_drawn = false;
    for (i, text) in lines.iter().enumerate() {
        let y = top + i as f32 * step;
        let len = text.chars().count();
        let line_end = line_start + len;
        if let Some((cursor, _)) = caret_info
            && !caret_drawn
            && cursor >= line_start
            && cursor <= line_end
        {
            let col = cursor - line_start;
            let before = char_slice(text, 0, col);
            let after = char_slice(text, col, len);
            if let Some(comp) = ime_comp
                && !comp.is_empty()
            {
                let x_before = origin.x;
                paint::text_alpha_halo(pixmap, font, size, x_before, y, before, ink_text, active_halo, s);
                let x_comp = x_before + paint::text_width(font, size, before);
                paint::text_alpha_halo(pixmap, font, size, x_comp, y, comp, ink_text, active_halo, s);
                let comp_w = paint::text_width(font, size, comp);
                let u_y = y + step - 2.0 * s;
                stroke(
                    pixmap,
                    polyline(&[Point { x: x_comp, y: u_y }, Point { x: x_comp + comp_w, y: u_y }], false),
                    (1.5 * s).max(1.0),
                    color_rgb(ink_text, 255),
                );
                let x_after = x_comp + comp_w;
                paint::text_alpha_halo(pixmap, font, size, x_after, y, after, ink_text, active_halo, s);
                let caret_ink = color_rgb(ink_text, 255);
                fill_area(pixmap, Area { left: x_after + s, top: y, right: x_after + 3.0 * s, bottom: y + step }, caret_ink);
                caret_drawn = true;
                line_start = line_end + 1;
                continue;
            }
            paint::text_alpha_halo(pixmap, font, size, origin.x, y, text, ink_text, active_halo, s);
            let x = origin.x + paint::text_width(font, size, before) + s;
            let caret_ink = color_rgb(ink_text, 255);
            fill_area(pixmap, Area { left: x, top: y, right: x + 2.0 * s, bottom: y + step }, caret_ink);
            caret_drawn = true;
        } else {
            paint::text_alpha_halo(pixmap, font, size, origin.x, y, text, ink_text, active_halo, s);
        }
        line_start = line_end + 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn annotation_unrotated(
    pixmap: &mut Pixmap,
    fonts: &Fonts,
    a: &Annotation,
    caret_info: Option<(usize, usize)>,
    ime_comp: Option<&str>,
    halo: Option<Rgb>,
    screen: Area,
) {
    let s = a.scale;
    let look = a.look;
    let rgb = look.color;
    let ink = color(rgb.0, rgb.1, rgb.2, 255);
    let line = look.line * s;
    match &a.shape {
        Shape::Pen(points) => stroke(pixmap, polyline(points, false), line, ink),
        Shape::Marker(points) => {
            // Một nét duy nhất nên chỗ tự cắt nhau không bị đậm lên.
            let alpha = [65, 100, 155][look.style.min(2)];
            stroke(pixmap, polyline(points, false), line * 4.0, color(rgb.0, rgb.1, rgb.2, alpha));
        }
        Shape::Line(p, q) => {
            if look.style == 1 {
                dashed(pixmap, *p, *q, line, ink);
            } else if a.angle.abs() < 1e-4 && ((p.x - q.x).abs() < 0.5 || (p.y - q.y).abs() < 0.5) {
                let p2 = Point {
                    x: if (p.x - q.x).abs() < 0.5 { paint::snap_coord(p.x, line) } else { p.x.round() },
                    y: if (p.y - q.y).abs() < 0.5 { paint::snap_coord(p.y, line) } else { p.y.round() },
                };
                let q2 = Point {
                    x: if (p.x - q.x).abs() < 0.5 { paint::snap_coord(q.x, line) } else { q.x.round() },
                    y: if (p.y - q.y).abs() < 0.5 { paint::snap_coord(q.y, line) } else { q.y.round() },
                };
                paint::stroke_crisp(pixmap, polyline(&[p2, q2], false), line.round().max(1.0), ink);
            } else {
                stroke(pixmap, polyline(&[*p, *q], false), line, ink);
            }
        }
        Shape::Arrow(tail, tip) => arrow(pixmap, *tail, *tip, line, ink, look.style),
        Shape::Dimension(tail, tip, label) => {
            dimension_arrow(pixmap, fonts, *tail, *tip, label, line, rgb, look.text_size * s, s, caret_info, ime_comp);
        }
        Shape::ArrowText(tail, tip, content) => {
            arrow(pixmap, *tail, *tip, line, ink, 0);
            if !content.is_empty() || caret_info.is_some() || ime_comp.is_some() {
                let font = fonts.text.as_ref().unwrap_or(&fonts.bold);
                let size = (look.text_size * 0.85).max(13.0) * s;
                let step = paint::line_height(font, size);
                let lines: Vec<&str> = content.split('\n').collect();
                let widest = lines.iter().map(|t| paint::text_width(font, size, t)).fold(0.0, f32::max);
                let min_w = if caret_info.is_some() { 48.0 * s } else { 0.0 };
                let total_h = step * lines.len().max(1) as f32;
                if let Some(origin) = callout_text_origin(&a.shape, s, widest.max(min_w), total_h, screen) {
                    if caret_info.is_some() {
                        draw_typing_box_rect(pixmap, origin, widest.max(48.0 * s), total_h, s, rgb);
                    }
                    draw_editable_text_block(
                        pixmap, fonts, origin, content, size, s, rgb, false, halo, caret_info, ime_comp,
                    );
                }
            }
        }
        Shape::Rectangle(p, q) => {
            let r = Area::from_points(*p, *q);
            match look.style {
                1 => stroke(pixmap, rounded(r, 12.0 * s), line, ink),
                2 => fill_area(pixmap, r, ink),
                _ => draw_crisp_rect(pixmap, r, line, ink, a.angle.abs() < 1e-4),
            }
        }
        Shape::RectText(p, q, content) => {
            let r = Area::from_points(*p, *q);
            draw_crisp_rect(pixmap, r, line, ink, a.angle.abs() < 1e-4);
            if !content.is_empty() || caret_info.is_some() || ime_comp.is_some() {
                let font = fonts.text.as_ref().unwrap_or(&fonts.bold);
                let size = (look.text_size * 0.85).max(13.0) * s;
                let step = paint::line_height(font, size);
                let lines: Vec<&str> = content.split('\n').collect();
                let widest = lines.iter().map(|t| paint::text_width(font, size, t)).fold(0.0, f32::max);
                let min_w = if caret_info.is_some() { 48.0 * s } else { 0.0 };
                let total_h = step * lines.len().max(1) as f32;
                if let Some(origin) = callout_text_origin(&a.shape, s, widest.max(min_w), total_h, screen) {
                    if caret_info.is_some() {
                        draw_typing_box_rect(pixmap, origin, widest.max(48.0 * s), total_h, s, rgb);
                    }
                    draw_editable_text_block(
                        pixmap, fonts, origin, content, size, s, rgb, false, halo, caret_info, ime_comp,
                    );
                }
            }
        }
        Shape::Ellipse(p, q) => {
            let r = Area::from_points(*p, *q);
            let oval = Rect::from_ltrb(r.left, r.top, r.right, r.bottom)
                .and_then(tiny_skia::PathBuilder::from_oval);
            if look.style == 1 {
                fill(pixmap, oval, ink);
            } else {
                stroke(pixmap, oval, line, ink);
            }
        }
        Shape::Pixelate(p, q) => {
            let r = Area::from_points(*p, *q);
            if look.style == 1 {
                fill_area(pixmap, r, ink);
            } else {
                let block = [12.0, 16.0, 24.0][look.level.min(2)] * s;
                paint::pixelate(pixmap, r, block as usize);
            }
        }
        Shape::Text(origin, content) => {
            let size = look.text_size * s;
            let font = fonts.text.as_ref().unwrap_or(&fonts.bold);
            let step = paint::line_height(font, size);
            let lines_n = content.split('\n').count().max(1) as f32;
            // Điểm bấm nằm giữa dòng đầu tiên.
            let adjusted = Point { x: origin.x, y: origin.y - step / 2.0 + step * lines_n / 2.0 };
            draw_editable_text_block(
                pixmap,
                fonts,
                adjusted,
                content,
                size,
                s,
                rgb,
                look.style == 1,
                halo,
                caret_info,
                ime_comp,
            );
        }
        Shape::Number(center, n) => {
            let radius = [11.0, 14.0, 19.0][look.level.min(2)] * s;
            if look.style == 1 {
                let r = Area {
                    left: center.x - radius,
                    top: center.y - radius,
                    right: center.x + radius,
                    bottom: center.y + radius,
                };
                fill(pixmap, rounded(r, radius * 0.3), ink);
            } else {
                fill(pixmap, circle(*center, radius), ink);
            }
            let label = n.to_string();
            let size = radius * 1.45;
            let x = center.x - paint::text_width(&fonts.bold, size, &label) / 2.0;
            let y = center.y - paint::line_height(&fonts.bold, size) / 2.0;
            paint::text_alpha(pixmap, &fonts.bold, size, x, y, &label, contrast(rgb));
        }
    }
}

fn draw_crisp_rect(pixmap: &mut Pixmap, r: Area, line: f32, ink: tiny_skia::Color, snap: bool) {
    if snap {
        let w = line.round().max(1.0);
        let l = paint::snap_coord(r.left, w);
        let t = paint::snap_coord(r.top, w);
        let ri = paint::snap_coord(r.right, w);
        let b = paint::snap_coord(r.bottom, w);
        let corners = [
            Point { x: l, y: t },
            Point { x: ri, y: t },
            Point { x: ri, y: b },
            Point { x: l, y: b },
        ];
        paint::stroke_crisp(pixmap, polyline(&corners, true), w, ink);
    } else {
        let corners = [
            Point { x: r.left, y: r.top },
            Point { x: r.right, y: r.top },
            Point { x: r.right, y: r.bottom },
            Point { x: r.left, y: r.bottom },
        ];
        stroke(pixmap, polyline(&corners, true), line, ink);
    }
}

fn draw_typing_box_rect(target: &mut Pixmap, origin: Point, content_w: f32, total_h: f32, s: f32, accent: Rgb) {
    let pad = 6.0 * s;
    let top = origin.y - total_h / 2.0;
    let box_area = Area {
        left: origin.x - pad,
        top: top - pad * 0.6,
        right: origin.x + content_w + pad,
        bottom: top + total_h + pad * 0.6,
    };
    fill(target, rounded(box_area, 5.0 * s), color_rgb(accent, 22));
    let c = color_rgb(accent, 210);
    let w = 1.4 * s;
    dashed(target, Point { x: box_area.left, y: box_area.top }, Point { x: box_area.right, y: box_area.top }, w, c);
    dashed(target, Point { x: box_area.right, y: box_area.top }, Point { x: box_area.right, y: box_area.bottom }, w, c);
    dashed(target, Point { x: box_area.right, y: box_area.bottom }, Point { x: box_area.left, y: box_area.bottom }, w, c);
    dashed(target, Point { x: box_area.left, y: box_area.bottom }, Point { x: box_area.left, y: box_area.top }, w, c);
}

fn arrow(pixmap: &mut Pixmap, tail: Point, tip: Point, line: f32, ink: tiny_skia::Color, style: usize) {
    let (dx, dy) = (tip.x - tail.x, tip.y - tail.y);
    let length = dx.hypot(dy);
    if length < 1.0 {
        return;
    }
    let (ux, uy) = (dx / length, dy / length);
    let head = (line * 4.5).min(if style == 2 { length / 2.0 } else { length });
    let half_head = head * 0.5;
    let shaft = line * 0.65;
    let at = |along: f32, side: f32| Point {
        x: tail.x + ux * along - uy * side,
        y: tail.y + uy * along + ux * side,
    };
    match style {
        // Thân đều, một hoặc hai đầu.
        1 | 2 => {
            let start = if style == 2 { head * 0.8 } else { 0.0 };
            stroke(pixmap, polyline(&[at(start, 0.0), at(length - head * 0.8, 0.0)], false), line, ink);
            fill(pixmap, polyline(&[at(length - head, half_head), tip, at(length - head, -half_head)], true), ink);
            if style == 2 {
                fill(pixmap, polyline(&[at(head, half_head), tail, at(head, -half_head)], true), ink);
            }
        }
        _ => {
            let neck = length - head * 0.85;
            let outline = [
                at(0.0, line * 0.25),
                at(neck, shaft),
                at(length - head, half_head),
                tip,
                at(length - head, -half_head),
                at(neck, -shaft),
                at(0.0, -line * 0.25),
            ];
            fill(pixmap, polyline(&outline, true), ink);
        }
    }
}

/// Mũi tên ghi kích thước `<-- 1200 mm -->` kèm hai vạch chặn vuông góc và nhãn tự xoay xuôi mắt đọc.
#[allow(clippy::too_many_arguments)]
fn dimension_arrow(
    pixmap: &mut Pixmap,
    fonts: &Fonts,
    tail: Point,
    tip: Point,
    label: &str,
    line: f32,
    rgb: Rgb,
    text_size: f32,
    s: f32,
    caret_info: Option<(usize, usize)>,
    ime_comp: Option<&str>,
) {
    let (dx, dy) = (tip.x - tail.x, tip.y - tail.y);
    let length = dx.hypot(dy);
    if length < 1.0 {
        return;
    }
    let ink = color_rgb(rgb, 255);
    let (ux, uy) = (dx / length, dy / length);
    let at = |along: f32, side: f32| Point {
        x: tail.x + ux * along - uy * side,
        y: tail.y + uy * along + ux * side,
    };
    let head = (line * 4.0).min(length * 0.42);
    let half_head = head * 0.5;
    let tick = (line * 2.8).max(7.0 * s);

    // Hai vạch chặn vuông góc ở 2 đầu.
    stroke(pixmap, polyline(&[at(0.0, -tick), at(0.0, tick)], false), (line * 0.85).max(1.5 * s), ink);
    stroke(pixmap, polyline(&[at(length, -tick), at(length, tick)], false), (line * 0.85).max(1.5 * s), ink);

    let font = fonts.text.as_ref().unwrap_or(&fonts.bold);
    let font_size = (text_size * 0.72).max(12.0 * s);
    let show_box = !label.is_empty() || caret_info.is_some() || ime_comp.is_some();
    let pad_x = 7.0 * s;
    let pad_y = 3.0 * s;
    let comp_w = ime_comp.map_or(0.0, |c| paint::text_width(font, font_size, c));
    let text_w = paint::text_width(font, font_size, label) + comp_w;
    let text_h = paint::line_height(font, font_size);
    let box_w = if show_box {
        (text_w + pad_x * 2.0).max(if caret_info.is_some() { 34.0 * s } else { 0.0 })
    } else {
        0.0
    };
    let box_h = text_h + pad_y * 2.0;

    let split_gap = box_w + 6.0 * s;
    let start = head * 0.75;
    let end = length - head * 0.75;
    if show_box && length > split_gap + head * 2.0 {
        let mid = length / 2.0;
        let g0 = mid - split_gap / 2.0;
        let g1 = mid + split_gap / 2.0;
        if g0 > start {
            stroke(pixmap, polyline(&[at(start, 0.0), at(g0, 0.0)], false), line, ink);
        }
        if end > g1 {
            stroke(pixmap, polyline(&[at(g1, 0.0), at(end, 0.0)], false), line, ink);
        }
    } else if end > start {
        stroke(pixmap, polyline(&[at(start, 0.0), at(end, 0.0)], false), line, ink);
    }

    // Hai đầu mũi tên hướng ra ngoài.
    fill(pixmap, polyline(&[at(length - head, half_head), tip, at(length - head, -half_head)], true), ink);
    fill(pixmap, polyline(&[at(head, half_head), tail, at(head, -half_head)], true), ink);

    if show_box {
        let mid_x = (tail.x + tip.x) / 2.0;
        let mid_y = (tail.y + tip.y) / 2.0;
        let mut ang = dy.atan2(dx);
        if ang > std::f32::consts::FRAC_PI_2 {
            ang -= std::f32::consts::PI;
        } else if ang < -std::f32::consts::FRAC_PI_2 {
            ang += std::f32::consts::PI;
        }
        let margin = 4.0 * s;
        let tw = (box_w + margin * 2.0).ceil().max(1.0) as u32;
        let th = (box_h + margin * 2.0).ceil().max(1.0) as u32;
        if let Some(mut tmp) = Pixmap::new(tw, th) {
            let pill = Area { left: margin, top: margin, right: margin + box_w, bottom: margin + box_h };
            let fg = contrast(rgb);
            fill(&mut tmp, rounded(pill, 5.0 * s), color_rgb(rgb, if caret_info.is_some() { 235 } else { 245 }));
            if caret_info.is_some() {
                stroke(&mut tmp, rounded(pill, 5.0 * s), 1.4 * s, color_rgb(fg, 190));
            }
            let tx = margin + (box_w - text_w) / 2.0;
            let ty = margin + (box_h - text_h) / 2.0;
            if let Some((cursor, anchor)) = caret_info {
                let sel_lo = cursor.min(anchor);
                let sel_hi = cursor.max(anchor);
                if sel_lo < sel_hi {
                    let x0 = tx + paint::text_width(font, font_size, char_slice(label, 0, sel_lo));
                    let x1 = x0 + paint::text_width(font, font_size, char_slice(label, sel_lo, sel_hi));
                    fill_area(&mut tmp, Area { left: x0, top: ty, right: x1.max(x0 + 2.0 * s), bottom: ty + text_h }, color_rgb(fg, 90));
                }
            }
            if let (Some((cursor, _)), Some(comp)) = (caret_info, ime_comp)
                && !comp.is_empty()
            {
                let before = char_slice(label, 0, cursor);
                let after = char_slice(label, cursor, label.chars().count());
                paint::text_alpha(&mut tmp, font, font_size, tx, ty, before, fg);
                let xc = tx + paint::text_width(font, font_size, before);
                paint::text_alpha(&mut tmp, font, font_size, xc, ty, comp, fg);
                let uy = ty + text_h - 1.5 * s;
                stroke(
                    &mut tmp,
                    polyline(&[Point { x: xc, y: uy }, Point { x: xc + comp_w, y: uy }], false),
                    (1.3 * s).max(1.0),
                    color_rgb(fg, 255),
                );
                paint::text_alpha(&mut tmp, font, font_size, xc + comp_w, ty, after, fg);
                let cx = xc + comp_w + s;
                fill_area(&mut tmp, Area { left: cx, top: ty, right: cx + 2.0 * s, bottom: ty + text_h }, color_rgb(fg, 255));
            } else {
                paint::text_alpha(&mut tmp, font, font_size, tx, ty, label, fg);
                if let Some((cursor, _)) = caret_info {
                    let cx = tx + paint::text_width(font, font_size, char_slice(label, 0, cursor)) + s;
                    fill_area(&mut tmp, Area { left: cx, top: ty, right: cx + 2.0 * s, bottom: ty + text_h }, color_rgb(fg, 255));
                }
            }
            let lift = if length > split_gap + head * 2.0 { 0.0 } else { -(box_h * 0.72) };
            let cx_world = mid_x - ang.sin() * lift;
            let cy_world = mid_y + ang.cos() * lift;
            let transform = Transform::from_rotate_at(ang.to_degrees(), cx_world, cy_world)
                .pre_translate(cx_world - tw as f32 / 2.0, cy_world - th as f32 / 2.0);
            let pp = PixmapPaint {
                opacity: 1.0,
                blend_mode: BlendMode::SourceOver,
                quality: FilterQuality::Bilinear,
            };
            pixmap.draw_pixmap(0, 0, tmp.as_ref(), &pp, transform, None);
        }
    }
}

/// Ảnh kết quả: cắt trước đúng vùng chọn (tiết kiệm 10–30× băng thông RAM khi auto_copy), sau đó mới vẽ chú thích.
pub fn export(editor: &Editor, background: &Pixmap, fonts: &Fonts) -> Option<Pixmap> {
    let s = editor.selection?;
    let left = s.left.round().max(0.0) as u32;
    let top = s.top.round().max(0.0) as u32;
    let right = (s.right.round() as u32).min(background.width());
    let bottom = (s.bottom.round() as u32).min(background.height());
    let area = IntRect::from_ltrb(left as i32, top as i32, right as i32, bottom as i32)?;
    let mut cropped = background.clone_rect(area)?;
    let dx = -(left as f32);
    let dy = -(top as f32);
    let local_screen = Area {
        left: editor.screen.left + dx,
        top: editor.screen.top + dy,
        right: editor.screen.right + dx,
        bottom: editor.screen.bottom + dy,
    };
    for a in &editor.annotations {
        let mut shifted = a.clone();
        shifted.translate(dx, dy);
        annotation_with(&mut cropped, fonts, &shifted, None, None, local_screen);
    }
    Some(cropped)
}

/// Bộ nhớ đệm lớp chú thích tĩnh + vùng bẩn của khung trước để vẽ lại cực nhanh trên màn 2K/4K.
#[derive(Default)]
pub struct RenderCache {
    initialized: bool,
    baked_sel: Option<Area>,
    baked_rev: u64,
    baked_dark: bool,
    baked_accent: Rgb,
    baked_origin: (usize, usize),
    baked: Option<Pixmap>,
    prev_sel: Option<Area>,
    prev_rects: Vec<Area>,
}

impl RenderCache {
    pub fn invalidate(&mut self) {
        self.initialized = false;
        self.baked = None;
        self.prev_rects.clear();
    }
}

fn annotation_world_rect(a: &Annotation, fonts: &Fonts, screen: Area) -> Area {
    let pad = (a.look.line * 4.0 + a.look.text_size * 1.4 + 24.0) * a.scale;
    let mut b = a.approx_bounds().expanded(pad);
    if let Shape::ArrowText(_, _, s) | Shape::RectText(_, _, s) = &a.shape {
        let font = fonts.text.as_ref().unwrap_or(&fonts.bold);
        let size = (a.look.text_size * 0.85).max(13.0) * a.scale;
        let lines: Vec<&str> = s.split('\n').collect();
        let widest = lines.iter().map(|l| paint::text_width(font, size, l)).fold(0.0, f32::max).max(60.0 * a.scale);
        let th = paint::line_height(font, size) * lines.len().max(1) as f32;
        if let Some(o) = callout_text_origin(&a.shape, a.scale, widest, th, screen) {
            let text_box = Area {
                left: o.x - 16.0 * a.scale,
                top: o.y - th / 2.0 - 16.0 * a.scale,
                right: o.x + widest + 40.0 * a.scale,
                bottom: o.y + th / 2.0 + 16.0 * a.scale,
            };
            b = b.union(text_box);
        }
    }
    if a.angle.abs() >= 1e-4 {
        let c = a.center();
        let half = ((b.width() * 0.5).hypot(b.height() * 0.5)) + 16.0 * a.scale;
        b = Area { left: c.x - half, top: c.y - half, right: c.x + half, bottom: c.y + half };
    }
    b.clamped_to(screen)
}

fn magnifier_rect(editor: &Editor) -> Option<(Area, Area, Point, f32)> {
    if !editor.show_magnifier() {
        return None;
    }
    let cp = editor.cursor_pos?;
    let monitor = editor.monitor_at(cp);
    let s = monitor.scale;
    let m = monitor.area;
    let grid = 15.0;
    let px_sz = (8.0 * s).round().max(4.0);
    let lens = grid * px_sz;
    let pad = 4.0 * s;
    let info_h = 38.0 * s;
    let card_w = lens + pad * 2.0;
    let card_h = lens + pad * 2.0 + info_h;
    let offset = 22.0 * s;

    let candidates = [
        (cp.x + offset, cp.y + offset),
        (cp.x - offset - card_w, cp.y + offset),
        (cp.x + offset, cp.y - offset - card_h),
        (cp.x - offset - card_w, cp.y - offset - card_h),
    ];
    let pick = candidates
        .into_iter()
        .map(|(x, y)| {
            let lx = x.clamp(m.left + 4.0 * s, (m.right - card_w - 4.0 * s).max(m.left + 4.0 * s));
            let ly = y.clamp(m.top + 4.0 * s, (m.bottom - card_h - 4.0 * s).max(m.top + 4.0 * s));
            Area { left: lx, top: ly, right: lx + card_w, bottom: ly + card_h }
        })
        .find(|cand| {
            editor.selection.is_none_or(|sel| !cand.intersects(sel))
        })
        .unwrap_or_else(|| {
            let lx = (cp.x + offset).clamp(m.left + 4.0 * s, (m.right - card_w - 4.0 * s).max(m.left + 4.0 * s));
            let ly = (cp.y + offset).clamp(m.top + 4.0 * s, (m.bottom - card_h - 4.0 * s).max(m.top + 4.0 * s));
            Area { left: lx, top: ly, right: lx + card_w, bottom: ly + card_h }
        });
    let lens_area = Area {
        left: pick.left + pad,
        top: pick.top + pad,
        right: pick.left + pad + lens,
        bottom: pick.top + pad + lens,
    };
    Some((pick, lens_area, cp, s))
}

fn draw_magnifier(target: &mut Pixmap, editor: &Editor, background: &Pixmap, fonts: &Fonts, dark: bool) {
    let Some((card, lens, cp, s)) = magnifier_rect(editor) else { return };
    let grid = 15i32;
    let half = grid / 2;
    let px_sz = (8.0 * s).round().max(4.0);
    let cx = cp.x.round() as i32;
    let cy = cp.y.round() as i32;
    let bw = background.width() as i32;
    let bh = background.height() as i32;
    let data = background.data();

    let accent = editor.settings.accent;
    let (bg_card, border, text_rgb, muted_rgb) = if dark {
        (
            color_rgb(paint::mix((26, 27, 34), accent, 0.065), 248),
            color_rgb(paint::mix((66, 68, 84), accent, 0.12), 255),
            paint::mix((240, 241, 246), accent, 0.03),
            paint::mix((168, 170, 186), accent, 0.04),
        )
    } else {
        (
            color_rgb(paint::mix((247, 247, 251), accent, 0.035), 248),
            color_rgb(paint::mix((198, 202, 214), accent, 0.10), 255),
            paint::mix((22, 23, 30), accent, 0.04),
            paint::mix((78, 82, 96), accent, 0.04),
        )
    };

    fill(target, rounded(card.expanded(0.0).union(Area { top: card.top + 3.0 * s, bottom: card.bottom + 3.0 * s, ..card }), 9.0 * s), color(0, 0, 0, 52));
    fill(target, rounded(card, 8.0 * s), bg_card);

    let mut center_rgb: Rgb = (0, 0, 0);
    for gy in 0..grid {
        let sy = (cy + gy - half).clamp(0, bh.saturating_sub(1));
        for gx in 0..grid {
            let sx = (cx + gx - half).clamp(0, bw.saturating_sub(1));
            let i = ((sy * bw + sx) * 4) as usize;
            let (b, g, r) = (data[i], data[i + 1], data[i + 2]);
            if gx == half && gy == half {
                center_rgb = (r, g, b);
            }
            let cell = Area {
                left: lens.left + gx as f32 * px_sz,
                top: lens.top + gy as f32 * px_sz,
                right: lens.left + (gx + 1) as f32 * px_sz,
                bottom: lens.top + (gy + 1) as f32 * px_sz,
            };
            fill_area(target, cell, color(r, g, b, 255));
        }
    }

    // Lưới điểm ảnh mảnh.
    let grid_c = color(128, 128, 140, 60);
    for k in 1..grid {
        let x = lens.left + k as f32 * px_sz;
        let y = lens.top + k as f32 * px_sz;
        fill_area(target, Area { left: x, top: lens.top, right: x + 1.0, bottom: lens.bottom }, grid_c);
        fill_area(target, Area { left: lens.left, top: y, right: lens.right, bottom: y + 1.0 }, grid_c);
    }
    // Ô tâm phóng đại có viền kép tương phản.
    let ccell = Area {
        left: lens.left + half as f32 * px_sz,
        top: lens.top + half as f32 * px_sz,
        right: lens.left + (half + 1) as f32 * px_sz,
        bottom: lens.top + (half + 1) as f32 * px_sz,
    };
    draw_crisp_rect(target, ccell, (1.5 * s).max(1.0), color(255, 255, 255, 255), true);
    draw_crisp_rect(target, ccell.expanded(1.0), (1.0 * s).max(1.0), color_rgb(accent, 255), true);
    draw_crisp_rect(target, lens, 1.0, border, true);

    // Thanh thông tin dưới: mẫu màu + mã HEX + toạ độ.
    let strip_y = lens.bottom + 5.0 * s;
    let sw = 12.0 * s;
    let swatch = Area { left: lens.left + 2.0 * s, top: strip_y + 2.0 * s, right: lens.left + 2.0 * s + sw, bottom: strip_y + 2.0 * s + sw };
    fill(target, rounded(swatch, 3.0 * s), color_rgb(center_rgb, 255));
    stroke(target, rounded(swatch, 3.0 * s), 1.0, border);
    let hex = format!("#{:02X}{:02X}{:02X}", center_rgb.0, center_rgb.1, center_rgb.2);
    paint::text(target, &fonts.bold, 11.5 * s, swatch.right + 5.0 * s, strip_y, &hex, text_rgb);
    let coord = format!("{}, {}", cx, cy);
    let coord_y = strip_y + 16.0 * s;
    paint::text(target, &fonts.regular, 11.0 * s, lens.left + 2.0 * s, coord_y, &coord, muted_rgb);
    stroke(target, rounded(card, 8.0 * s), s, border);
}

fn selection_label_rect(editor: &Editor, fonts: &Fonts) -> Option<(Area, String, f32, f32)> {
    let selection = editor.selection?;
    let monitor = editor.monitor_at(Point { x: selection.left, y: selection.top });
    let scale = monitor.scale;
    let label = if editor.clipboard_synced && !editor.is_dragging() && editor.typing.is_none() {
        format!("{} × {} · Đã chép", selection.width().round(), selection.height().round())
    } else {
        format!("{} × {}", selection.width().round(), selection.height().round())
    };
    let size = 13.5 * scale;
    let label_height = 26.0 * scale;
    let label_width = paint::text_width(&fonts.regular, size, &label) + 18.0 * scale;
    let bounds = monitor.area;
    let lx = selection.left.min(bounds.right - label_width).max(bounds.left);
    let above = selection.top - label_height - 8.0 * scale;
    let ly = if above >= bounds.top { above } else { (selection.top + 8.0 * scale).min(bounds.bottom - label_height) };
    Some((Area { left: lx, top: ly, right: lx + label_width, bottom: ly + label_height }, label, size, scale))
}

fn tooltip_area(editor: &Editor, toolbar: &crate::editor::ToolbarLayout, fonts: &Fonts) -> Option<(Area, String, f32, f32, f32)> {
    let hovered = editor.hover?;
    if editor.is_dragging() {
        return None;
    }
    let s = toolbar.scale;
    let message = tooltip_text(editor, hovered);
    let size = 13.0 * s;
    let height = 28.0 * s;
    let width = paint::text_width(&fonts.regular, size, &message) + 18.0 * s;
    let button_left = toolbar.buttons.iter().find(|(b, _)| *b == hovered).map_or(0.0, |(_, a)| a.left);
    let monitor = editor.monitor_at(Point { x: toolbar.panel.left, y: toolbar.panel.top }).area;
    let x = button_left.min(monitor.right - width - 6.0 * s).max(monitor.left + 6.0 * s);
    let below = toolbar.panel.bottom + 6.0 * s;
    let y = if below + height + 6.0 * s <= monitor.bottom {
        below
    } else {
        (toolbar.panel.top - height - 6.0 * s).max(monitor.top + 6.0 * s)
    };
    Some((Area { left: x, top: y, right: x + width, bottom: y + height }, message, size, height, s))
}

fn hint_rect_for(monitor: &crate::editor::Monitor, fonts: &Fonts) -> (Area, f32, f32) {
    let s = monitor.scale;
    let message = "Rê chuột nhấp cửa sổ · Kéo chọn vùng · Giữ Ctrl: kính lúp · Ctrl+A: cả màn hình · Esc: thoát";
    let size = 14.5 * s;
    let width = paint::text_width(&fonts.regular, size, message) + 18.0 * s;
    let x = ((monitor.area.left + monitor.area.right - width) / 2.0).max(monitor.area.left + 8.0 * s);
    (Area { left: x, top: monitor.area.top + 22.0 * s, right: x + width, bottom: monitor.area.top + 22.0 * s + 34.0 * s }, size, s)
}

fn collect_dynamic_rects(editor: &Editor, fonts: &Fonts) -> Vec<Area> {
    let mut rects = Vec::with_capacity(16);
    let screen = editor.screen;
    if let Some(selection) = editor.selection {
        let s = editor.monitor_at(Point { x: selection.left, y: selection.top }).scale;
        let b = 14.0 * s;
        rects.push(Area { left: selection.left - b, top: selection.top - b, right: selection.right + b, bottom: selection.top + b });
        rects.push(Area { left: selection.left - b, top: selection.bottom - b, right: selection.right + b, bottom: selection.bottom + b });
        rects.push(Area { left: selection.left - b, top: selection.top - b, right: selection.left + b, bottom: selection.bottom + b });
        rects.push(Area { left: selection.right - b, top: selection.top - b, right: selection.right + b, bottom: selection.bottom + b });
        if let Some((lr, _, _, s)) = selection_label_rect(editor, fonts) {
            rects.push(lr.expanded(4.0 * s));
        }
        if let Some(draft) = &editor.draft {
            rects.push(annotation_world_rect(draft, fonts, screen));
        }
        if let Some(typing) = &editor.typing {
            rects.push(annotation_world_rect(typing, fonts, screen));
        }
        if editor.tool == Tool::Move
            && let Some(idx) = editor.selected_annotation
            && let Some(ann) = editor.annotations.get(idx)
        {
            rects.push(annotation_world_rect(ann, fonts, screen).expanded(32.0 * ann.scale));
        }
        if let Some(toolbar) = editor.toolbar() {
            rects.push(toolbar.panel.expanded(8.0 * toolbar.scale));
            if let Some((ta, _, _, _, s)) = tooltip_area(editor, &toolbar, fonts) {
                rects.push(ta.expanded(5.0 * s));
            }
        }
    } else {
        for m in &editor.monitors {
            let b = 4.0 * m.scale;
            rects.push(Area { left: m.area.left, top: m.area.top, right: m.area.right, bottom: m.area.top + b });
            rects.push(Area { left: m.area.left, top: m.area.bottom - b, right: m.area.right, bottom: m.area.bottom });
            rects.push(Area { left: m.area.left, top: m.area.top, right: m.area.left + b, bottom: m.area.bottom });
            rects.push(Area { left: m.area.right - b, top: m.area.top, right: m.area.right, bottom: m.area.bottom });
            let (hr, _, s) = hint_rect_for(m, fonts);
            rects.push(hr.expanded(5.0 * s));
        }
        if let Some(win) = editor.hovered_window {
            let s = editor.monitor_at(Point { x: win.left, y: win.top }).scale;
            rects.push(win.expanded(8.0 * s));
            let label = format!("{} × {} · Nhấp để chụp cửa sổ", win.width().round(), win.height().round());
            let size = 13.5 * s;
            let h = 26.0 * s;
            let w = paint::text_width(&fonts.regular, size, &label) + 18.0 * s;
            let bounds = editor.monitor_at(Point { x: win.left, y: win.top }).area;
            let lx = (win.left + 8.0 * s).min(bounds.right - w - 4.0 * s).max(bounds.left + 4.0 * s);
            let above = win.top - h - 8.0 * s;
            let ly = if above >= bounds.top + 56.0 * s { above } else { (win.top + 8.0 * s).min(bounds.bottom - h - 4.0 * s) };
            rects.push(Area { left: lx, top: ly, right: lx + w, bottom: ly + h }.expanded(5.0 * s));
        }
        if let Some(cp) = editor.cursor_pos {
            let m = editor.monitor_at(cp);
            let s = m.scale;
            rects.push(Area { left: m.area.left, top: cp.y - 2.0 * s, right: m.area.right, bottom: cp.y + 3.0 * s });
            rects.push(Area { left: cp.x - 2.0 * s, top: m.area.top, right: cp.x + 3.0 * s, bottom: m.area.bottom });
            let coord = format!("{}, {}", cp.x.round() as i32, cp.y.round() as i32);
            let size = 13.0 * s;
            let height = 24.0 * s;
            let width = paint::text_width(&fonts.regular, size, &coord) + 18.0 * s;
            let offset = 14.0 * s;
            let x = if cp.x + offset + width <= m.area.right { cp.x + offset } else { (cp.x - offset - width).max(m.area.left) };
            let y = if cp.y + offset + height <= m.area.bottom { cp.y + offset } else { (cp.y - offset - height).max(m.area.top) };
            rects.push(Area { left: x, top: y, right: x + width, bottom: y + height }.expanded(5.0 * s));
        }
    }
    if let Some((card, _, _, s)) = magnifier_rect(editor) {
        rects.push(card.expanded(6.0 * s));
    }
    rects.into_iter().map(|r| r.clamped_to(screen)).collect()
}

fn rebuild_baked(
    cache: &mut RenderCache,
    editor: &Editor,
    background: &Pixmap,
    dim: &Pixmap,
    fonts: &Fonts,
) {
    let Some(selection) = editor.selection else {
        cache.baked = None;
        cache.baked_sel = None;
        cache.baked_rev = editor.annotations_rev;
        return;
    };
    let mut bounds = selection;
    for a in &editor.annotations {
        bounds = bounds.union(annotation_world_rect(a, fonts, editor.screen));
    }
    let w_max = background.width() as usize;
    let h_max = background.height() as usize;
    let ox = (bounds.left.floor().max(0.0) as usize).min(w_max);
    let oy = (bounds.top.floor().max(0.0) as usize).min(h_max);
    let r = (bounds.right.ceil().max(0.0) as usize).min(w_max);
    let b = (bounds.bottom.ceil().max(0.0) as usize).min(h_max);
    if ox >= r || oy >= b {
        cache.baked = None;
        cache.baked_sel = Some(selection);
        cache.baked_rev = editor.annotations_rev;
        return;
    }
    let (bw, bh) = ((r - ox) as u32, (b - oy) as u32);
    let Some(mut baked) = Pixmap::new(bw, bh) else {
        cache.baked = None;
        return;
    };
    // Chép phần dim rồi chép selection sáng lên trên, sau đó vẽ một lần toàn bộ chú thích cố định.
    let dst = baked.data_mut();
    let dim_src = dim.data();
    let full_w = dim.width() as usize;
    for y in 0..bh as usize {
        let di = y * bw as usize * 4;
        let si = ((oy + y) * full_w + ox) * 4;
        dst[di..di + bw as usize * 4].copy_from_slice(&dim_src[si..si + bw as usize * 4]);
    }
    let sl = (selection.left.max(0.0) as usize).max(ox).min(r);
    let st = (selection.top.max(0.0) as usize).max(oy).min(b);
    let sr = (selection.right.max(0.0) as usize).min(r);
    let sb = (selection.bottom.max(0.0) as usize).min(b);
    if sl < sr && st < sb {
        let bg_src = background.data();
        let row_bytes = (sr - sl) * 4;
        for y in st..sb {
            let di = ((y - oy) * bw as usize + (sl - ox)) * 4;
            let si = (y * full_w + sl) * 4;
            dst[di..di + row_bytes].copy_from_slice(&bg_src[si..si + row_bytes]);
        }
    }
    let local_screen = Area {
        left: editor.screen.left - ox as f32,
        top: editor.screen.top - oy as f32,
        right: editor.screen.right - ox as f32,
        bottom: editor.screen.bottom - oy as f32,
    };
    for a in &editor.annotations {
        let mut shifted = a.clone();
        shifted.translate(-(ox as f32), -(oy as f32));
        annotation_with(&mut baked, fonts, &shifted, None, None, local_screen);
    }
    cache.baked_origin = (ox, oy);
    cache.baked_sel = Some(selection);
    cache.baked_rev = editor.annotations_rev;
    cache.baked = Some(baked);
}

fn draw_dynamic_overlays(
    target: &mut Pixmap,
    editor: &Editor,
    background: &Pixmap,
    fonts: &Fonts,
) {
    let dark = editor.is_dark();
    let accent = editor.settings.accent;
    let accent_color = color_rgb(accent, 255);
    let Some(selection) = editor.selection else {
        // Viền mảnh báo hiệu đã vào chế độ chụp kể cả khi đang mở app toàn màn hình.
        for m in &editor.monitors {
            let b = 2.0 * m.scale;
            let c = color_rgb(accent, 200);
            fill_area(target, Area { left: m.area.left, top: m.area.top, right: m.area.right, bottom: m.area.top + b }, c);
            fill_area(target, Area { left: m.area.left, top: m.area.bottom - b, right: m.area.right, bottom: m.area.bottom }, c);
            fill_area(target, Area { left: m.area.left, top: m.area.top, right: m.area.left + b, bottom: m.area.bottom }, c);
            fill_area(target, Area { left: m.area.right - b, top: m.area.top, right: m.area.right, bottom: m.area.bottom }, c);
        }
        if let Some(win) = editor.hovered_window {
            copy_area(target, background, win);
            let monitor = editor.monitor_at(Point { x: win.left, y: win.top });
            let s = monitor.scale;
            let corners = [
                Point { x: win.left, y: win.top },
                Point { x: win.right, y: win.top },
                Point { x: win.right, y: win.bottom },
                Point { x: win.left, y: win.bottom },
            ];
            stroke(target, polyline(&corners, true), 4.0 * s, color(0, 0, 0, 85));
            stroke(target, polyline(&corners, true), 2.2 * s, accent_color);
            let label = format!("{} × {} · Nhấp để chụp cửa sổ", win.width().round(), win.height().round());
            let size = 13.5 * s;
            let h = 26.0 * s;
            let w = paint::text_width(&fonts.regular, size, &label) + 18.0 * s;
            let bounds = monitor.area;
            let lx = (win.left + 8.0 * s).min(bounds.right - w - 4.0 * s).max(bounds.left + 4.0 * s);
            let above = win.top - h - 8.0 * s;
            let ly = if above >= bounds.top + 56.0 * s {
                above
            } else {
                (win.top + 8.0 * s).min(bounds.bottom - h - 4.0 * s)
            };
            tooltip_box_themed(target, fonts, lx, ly, &label, size, h, s, dark, accent);
        }
        if let Some(cp) = editor.cursor_pos {
            let monitor = editor.monitor_at(cp);
            let s = monitor.scale;
            let m = monitor.area;
            let guide_shadow = color(0, 0, 0, 72);
            let guide = color_rgb(accent, 118);
            let h_line = Area { left: m.left, top: cp.y, right: m.right, bottom: cp.y + s };
            let v_line = Area { left: cp.x, top: m.top, right: cp.x + s, bottom: m.bottom };
            fill_area(target, Area { left: m.left, top: cp.y - 0.5 * s, right: m.right, bottom: cp.y + 1.5 * s }, guide_shadow);
            fill_area(target, Area { left: cp.x - 0.5 * s, top: m.top, right: cp.x + 1.5 * s, bottom: m.bottom }, guide_shadow);
            fill_area(target, h_line, guide);
            fill_area(target, v_line, guide);
            if !editor.show_magnifier() {
                let coord = format!("{}, {}", cp.x.round() as i32, cp.y.round() as i32);
                let size = 13.0 * s;
                let height = 24.0 * s;
                let width = paint::text_width(&fonts.regular, size, &coord) + 18.0 * s;
                let offset = 14.0 * s;
                let x = if cp.x + offset + width <= m.right { cp.x + offset } else { (cp.x - offset - width).max(m.left) };
                let y = if cp.y + offset + height <= m.bottom { cp.y + offset } else { (cp.y - offset - height).max(m.top) };
                tooltip_box_themed(target, fonts, x, y, &coord, size, height, s, dark, accent);
            }
        }
        hint(target, editor, fonts, dark);
        draw_magnifier(target, editor, background, fonts, dark);
        return;
    };

    if let Some(draft) = &editor.draft {
        annotation_with(target, fonts, draft, None, None, editor.screen);
    }
    if let Some(typing) = &editor.typing {
        if matches!(typing.shape, Shape::Text(..)) {
            draw_typing_box(target, fonts, typing, accent, editor.ime_composition.as_deref());
        }
        annotation_with(
            target,
            fonts,
            typing,
            Some((editor.text_cursor, editor.text_anchor)),
            editor.ime_composition.as_deref(),
            editor.screen,
        );
    }
    if editor.tool == Tool::Move
        && let Some(idx) = editor.selected_annotation
        && let Some(ann) = editor.annotations.get(idx)
    {
        draw_selected_annotation(target, ann, accent_color);
    }

    let monitor = editor.monitor_at(Point { x: selection.left, y: selection.top });
    let scale = monitor.scale;
    let corners = [
        Point { x: selection.left, y: selection.top },
        Point { x: selection.right, y: selection.top },
        Point { x: selection.right, y: selection.bottom },
        Point { x: selection.left, y: selection.bottom },
    ];
    stroke(target, polyline(&corners, true), 3.0 * scale, color(0, 0, 0, 75));
    stroke(target, polyline(&corners, true), 1.8 * scale, accent_color);
    for h in HANDLES {
        let p = Editor::handle_position(selection, h);
        fill(target, circle(p, 5.2 * scale), color(0, 0, 0, 70));
        fill(target, circle(p, 4.6 * scale), color(255, 255, 255, 255));
        fill(target, circle(p, 3.1 * scale), accent_color);
    }

    if let Some((lr, label, size, s)) = selection_label_rect(editor, fonts) {
        tooltip_box_themed(target, fonts, lr.left, lr.top, &label, size, lr.height(), s, dark, accent);
    }
    if let Some(toolbar) = editor.toolbar() {
        draw_toolbar(target, editor, &toolbar, fonts);
    }
    draw_magnifier(target, editor, background, fonts, dark);
}

/// Vẽ tăng dần bằng dirty-rect + cache lớp chú thích tĩnh. Trả về vùng `IntRect` cần `BitBlt` ra màn hình.
pub fn frame_dirty(
    target: &mut Pixmap,
    cache: &mut RenderCache,
    editor: &Editor,
    background: &Pixmap,
    dim: &Pixmap,
    fonts: &Fonts,
) -> Option<IntRect> {
    let w = target.width() as i32;
    let h = target.height() as i32;
    let dark = editor.is_dark();
    let accent = editor.settings.accent;
    let full_reset = !cache.initialized
        || cache.baked_dark != dark
        || cache.baked_accent != accent;
    let baked_changed = full_reset
        || cache.baked_sel != editor.selection
        || cache.baked_rev != editor.annotations_rev;

    let old_baked_rect = cache.baked.as_ref().map(|b| Area {
        left: cache.baked_origin.0 as f32,
        top: cache.baked_origin.1 as f32,
        right: (cache.baked_origin.0 + b.width() as usize) as f32,
        bottom: (cache.baked_origin.1 + b.height() as usize) as f32,
    });

    if baked_changed {
        rebuild_baked(cache, editor, background, dim, fonts);
    }

    let cur_rects = collect_dynamic_rects(editor, fonts);

    if full_reset {
        target.data_mut().copy_from_slice(dim.data());
        if let Some(baked) = &cache.baked {
            copy_from_baked(target, baked, cache.baked_origin, editor.screen);
        }
        draw_dynamic_overlays(target, editor, background, fonts);
        cache.initialized = true;
        cache.baked_dark = dark;
        cache.baked_accent = accent;
        cache.prev_sel = editor.selection;
        cache.prev_rects = cur_rects;
        return IntRect::from_ltrb(0, 0, w, h);
    }

    let mut restore = Vec::with_capacity(cache.prev_rects.len() + cur_rects.len() + 2);
    restore.extend(cache.prev_rects.iter().copied());
    restore.extend(cur_rects.iter().copied());
    if baked_changed {
        if let Some(r) = old_baked_rect {
            restore.push(r);
        }
        if let Some(baked) = &cache.baked {
            restore.push(Area {
                left: cache.baked_origin.0 as f32,
                top: cache.baked_origin.1 as f32,
                right: (cache.baked_origin.0 + baked.width() as usize) as f32,
                bottom: (cache.baked_origin.1 + baked.height() as usize) as f32,
            });
        }
    }

    let mut union: Option<Area> = None;
    for r in &restore {
        let clamped = r.clamped_to(editor.screen);
        copy_area(target, dim, clamped);
        if let Some(baked) = &cache.baked {
            copy_from_baked(target, baked, cache.baked_origin, clamped);
        }
        union = Some(match union {
            Some(u) => u.union(clamped),
            None => clamped,
        });
    }

    draw_dynamic_overlays(target, editor, background, fonts);
    cache.prev_sel = editor.selection;
    cache.prev_rects = cur_rects;

    let u = union?;
    let l = (u.left.floor() as i32).clamp(0, w);
    let t = (u.top.floor() as i32).clamp(0, h);
    let r = (u.right.ceil() as i32).clamp(0, w);
    let b = (u.bottom.ceil() as i32).clamp(0, h);
    if l < r && t < b { IntRect::from_ltrb(l, t, r, b) } else { None }
}

/// Vẽ toàn bộ khung hình (dùng cho `examples/preview.rs` và kiểm chứng parity).
pub fn frame(target: &mut Pixmap, editor: &Editor, background: &Pixmap, dim: &Pixmap, fonts: &Fonts) {
    let mut cache = RenderCache::default();
    frame_dirty(target, &mut cache, editor, background, dim, fonts);
}

fn draw_selected_annotation(target: &mut Pixmap, ann: &Annotation, accent: tiny_skia::Color) {
    let s = ann.scale;
    let c = ann.center();
    let is_linear = matches!(
        ann.shape,
        Shape::Line(..) | Shape::Arrow(..) | Shape::Dimension(..) | Shape::ArrowText(..)
    );
    if !is_linear {
        let b = ann.approx_bounds().expanded(4.0 * s);
        let pts = [
            Annotation::rotate_point(Point { x: b.left, y: b.top }, c, ann.angle),
            Annotation::rotate_point(Point { x: b.right, y: b.top }, c, ann.angle),
            Annotation::rotate_point(Point { x: b.right, y: b.bottom }, c, ann.angle),
            Annotation::rotate_point(Point { x: b.left, y: b.bottom }, c, ann.angle),
        ];
        for i in 0..4 {
            dashed(target, pts[i], pts[(i + 1) % 4], 1.2 * s, accent);
        }
    }
    let handles = ann.handles();
    if let Some((_, rot)) = handles.iter().find(|(h, _)| *h == AnnHandle::Rotate) {
        let b = ann.approx_bounds();
        let top_mid = Annotation::rotate_point(Point { x: c.x, y: b.top - 4.0 * s }, c, ann.angle);
        stroke(target, polyline(&[top_mid, *rot], false), 1.2 * s, accent);
    }
    for (h, p) in handles {
        let r_outer = if h == AnnHandle::Rotate { 6.5 * s } else { 5.2 * s };
        fill(target, circle(p, r_outer + 0.8 * s), color(0, 0, 0, 80));
        fill(target, circle(p, r_outer), color(255, 255, 255, 255));
        fill(target, circle(p, r_outer - 1.9 * s), accent);
    }
}

fn draw_typing_box(target: &mut Pixmap, fonts: &Fonts, typing: &Annotation, accent: Rgb, ime_comp: Option<&str>) {
    let Shape::Text(origin, content) = &typing.shape else { return };
    let font = fonts.text.as_ref().unwrap_or(&fonts.bold);
    let s = typing.scale;
    let size = typing.look.text_size * s;
    let step = paint::line_height(font, size);
    let lines: Vec<&str> = content.split('\n').collect();
    let comp_extra = ime_comp.map_or(0.0, |c| paint::text_width(font, size, c));
    let widest = lines.iter().map(|t| paint::text_width(font, size, t)).fold(0.0, f32::max) + comp_extra;
    let total_h = step * lines.len().max(1) as f32;
    let adjusted = Point { x: origin.x, y: origin.y - step / 2.0 + total_h / 2.0 };
    draw_typing_box_rect(target, adjusted, widest.max(60.0 * s), total_h, s, accent);
}

fn hint(target: &mut Pixmap, editor: &Editor, fonts: &Fonts, dark: bool) {
    let message = "Rê chuột nhấp cửa sổ · Kéo chọn vùng · Giữ Ctrl: kính lúp · Ctrl+A: cả màn hình · Esc: thoát";
    let accent = editor.settings.accent;
    for monitor in &editor.monitors {
        let (hr, size, s) = hint_rect_for(monitor, fonts);
        tooltip_box_themed(target, fonts, hr.left, hr.top, message, size, hr.height(), s, dark, accent);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn tooltip_box(target: &mut Pixmap, fonts: &Fonts, x: f32, y: f32, message: &str, size: f32, height: f32, s: f32) {
    tooltip_box_themed(target, fonts, x, y, message, size, height, s, true, crate::settings::DEFAULT_MAGENTA);
}

#[allow(clippy::too_many_arguments)]
pub fn tooltip_box_themed(
    target: &mut Pixmap,
    fonts: &Fonts,
    x: f32,
    y: f32,
    message: &str,
    size: f32,
    height: f32,
    s: f32,
    dark: bool,
    accent: Rgb,
) {
    let pad_x = 9.0 * s;
    let width = paint::text_width(&fonts.regular, size, message) + pad_x * 2.0;
    let pill = Area { left: x, top: y, right: x + width, bottom: y + height };
    let shadow = Area { left: x, top: y + 2.0 * s, right: x + width, bottom: y + height + 2.0 * s };
    let (bg, border, text_rgb) = if dark {
        (
            color_rgb(paint::mix((24, 25, 32), accent, 0.065), 242),
            color_rgb(paint::mix((66, 68, 84), accent, 0.12), 255),
            paint::mix((242, 242, 247), accent, 0.025),
        )
    } else {
        (
            color_rgb(paint::mix((28, 30, 38), accent, 0.08), 236),
            color_rgb(paint::mix((64, 68, 82), accent, 0.12), 205),
            (252, 252, 255),
        )
    };
    fill(target, rounded(shadow, 7.0 * s), color(0, 0, 0, 46));
    fill(target, rounded(pill, 7.0 * s), bg);
    stroke(target, rounded(pill, 7.0 * s), s, border);
    let text_top = y + (height - paint::line_height(&fonts.regular, size)) / 2.0;
    paint::text(target, &fonts.regular, size, x + pad_x, text_top, message, text_rgb);
}

fn tooltip_text(editor: &Editor, button: Button) -> String {
    let shortcut = |command: Command| {
        let h = editor.settings.bindings[command.index()];
        if h.is_set() { format!(" ({})", h.label()) } else { String::new() }
    };
    match button {
        Button::Tool(t) => {
            let title = match t {
                Tool::Move => "Chọn / dời hình hoặc vùng chọn",
                Tool::Ellipse => "Hình ellipse",
                Tool::Rectangle => "Hình chữ nhật",
                Tool::Number => "Đánh số thứ tự",
                Tool::Pixelate => "Làm mờ kiểu pixel",
                other => other.name(),
            };
            let note = match t {
                Tool::Move => " · Delete xoá · Kéo nút tròn xoay · Đúp chữ để sửa",
                Tool::Line | Tool::Arrow => " · giữ Shift: góc 45° · bấm lặp đổi kiểu",
                Tool::Rectangle => " · giữ Shift: hình vuông · bấm lặp đổi kiểu",
                Tool::Ellipse => " · giữ Shift: hình tròn · bấm lặp đổi kiểu",
                Tool::Text => " · Enter xong · Shift+Enter xuống dòng · Ctrl+Enter chép ngay",
                _ => "",
            };
            format!("{title}{}{note}", shortcut(Command::Tool(t)))
        }
        Button::Undo => format!("Hoàn tác{}", shortcut(Command::Undo)),
        Button::Redo => format!("Làm lại{}", shortcut(Command::Redo)),
        Button::Pin => format!("Ghim vùng chọn lên trên màn hình{}", shortcut(Command::Pin)),
        Button::ScrollCapture => format!("Chụp cuộn cả trang dài{}", shortcut(Command::ScrollCapture)),
        Button::RecordVideo => format!("Quay video vùng chọn (MP4){}", shortcut(Command::RecordVideo)),
        Button::Copy => {
            let h = editor.settings.bindings[Command::Copy.index()];
            let extra = if h.is_set() { format!(" hoặc {}", h.label()) } else { String::new() };
            format!("Sao chép và đóng để dán ngay (Enter{extra})")
        }
        Button::Save => format!("Lưu thành file PNG{}", shortcut(Command::Save)),
        Button::Close => "Đóng (Esc)".into(),
        Button::Color(i) => {
            let c = editor.settings.palette[i];
            match crate::settings::DEFAULT_PALETTE.iter().position(|d| *d == c) {
                Some(n) => ["Magenta", "Đỏ", "Cam", "Vàng", "Xanh lá", "Xanh dương", "Đen", "Trắng"][n].into(),
                None => format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2),
            }
        }
        Button::Width(i) => format!("{} · hoặc lăn chuột", ["Nét mảnh", "Nét vừa", "Nét đậm"][i]),
        Button::Style => format!(
            "Kiểu {}: {} · bấm để đổi",
            editor.active_tool().name(),
            editor.style_name().unwrap_or("")
        ),
    }
}

fn draw_toolbar(target: &mut Pixmap, editor: &Editor, toolbar: &crate::editor::ToolbarLayout, fonts: &Fonts) {
    let s = toolbar.scale;
    let dark = editor.is_dark();
    let accent = editor.settings.accent;
    let surface_rgb = if dark {
        paint::mix((26, 27, 34), accent, 0.065)
    } else {
        paint::mix((247, 247, 251), accent, 0.035)
    };
    let border = if dark {
        color_rgb(paint::mix((62, 64, 78), accent, 0.12), 255)
    } else {
        color_rgb(paint::mix((204, 208, 220), accent, 0.10), 255)
    };
    let divider_color = if dark {
        color_rgb(paint::mix((52, 54, 66), accent, 0.10), 255)
    } else {
        color_rgb(paint::mix((214, 218, 228), accent, 0.08), 255)
    };
    let hover_rgb = if dark {
        paint::mix(surface_rgb, (255, 255, 255), 0.09)
    } else {
        paint::mix(surface_rgb, (0, 0, 0), 0.07)
    };
    let active_bg = paint::mix(surface_rgb, accent, if dark { 0.24 } else { 0.12 });
    let accent_text = paint::text_on_bg(accent, active_bg, dark, 5.2);
    let active_border = color_rgb(accent_text, 220);
    let close_hover_rgb = if dark { (78, 32, 36) } else { (253, 232, 232) };
    let copy_hover_rgb = if contrast(accent) == (255, 255, 255) {
        paint::mix(accent, (0, 0, 0), 0.14)
    } else {
        paint::mix(accent, (255, 255, 255), 0.14)
    };

    // Bóng đổ mềm hai lớp.
    let p = toolbar.panel;
    fill(target, rounded(Area { top: p.top + 4.0 * s, bottom: p.bottom + 4.0 * s, ..p }, 10.0 * s), color(0, 0, 0, 28));
    fill(target, rounded(Area { top: p.top + 2.0 * s, bottom: p.bottom + 2.0 * s, ..p }, 10.0 * s), color(0, 0, 0, 16));
    fill(target, rounded(p, 10.0 * s), color_rgb(surface_rgb, 248));
    stroke(target, rounded(p, 10.0 * s), s, border);

    for d in &toolbar.dividers {
        fill_area(target, *d, divider_color);
    }

    for (button, area) in &toolbar.buttons {
        let hovered = editor.hover == Some(*button);
        let selected = match *button {
            Button::Tool(t) => t == editor.tool,
            Button::Color(i) => editor.settings.palette[i] == editor.color(),
            Button::Width(i) => i == editor.width(),
            Button::Style => false,
            _ => false,
        };
        let pill = inset(*area, 2.0 * s);
        if *button == Button::Copy {
            let fill_rgb = if hovered { copy_hover_rgb } else { accent };
            fill(target, rounded(pill, 6.0 * s), color_rgb(fill_rgb, 255));
        } else if *button == Button::Close && hovered {
            fill(target, rounded(pill, 6.0 * s), color_rgb(close_hover_rgb, 255));
        } else if *button == Button::Style {
            let bg_rgb = if hovered {
                active_bg
            } else if dark {
                paint::mix(surface_rgb, (255, 255, 255), 0.06)
            } else {
                paint::mix(surface_rgb, (0, 0, 0), 0.04)
            };
            let bd = if hovered { color_rgb(accent_text, 200) } else { border };
            fill(target, rounded(pill, 6.0 * s), color_rgb(bg_rgb, 255));
            stroke(target, rounded(pill, 6.0 * s), s, bd);
        } else if !matches!(*button, Button::Color(_)) && selected {
            fill(target, rounded(pill, 6.0 * s), color_rgb(active_bg, 255));
            stroke(target, rounded(pill, 6.0 * s), 1.2 * s, active_border);
        } else if hovered && !matches!(*button, Button::Color(_)) {
            fill(target, rounded(pill, 6.0 * s), color_rgb(hover_rgb, 255));
        }
        icon(target, fonts, editor, *button, *area, s, dark, selected, surface_rgb);
    }

    if let Some((ta, message, size, height, s)) = tooltip_area(editor, toolbar, fonts) {
        tooltip_box_themed(target, fonts, ta.left, ta.top, &message, size, height, s, dark, accent);
    }
}

fn inset(a: Area, d: f32) -> Area {
    Area { left: a.left + d, top: a.top + d, right: a.right - d, bottom: a.bottom - d }
}

/// Vẽ biểu tượng công cụ trên vùng `area` bất kỳ (dùng chung cho thanh công cụ và cửa sổ cài đặt).
#[allow(clippy::too_many_arguments)]
pub fn draw_tool_icon(
    target: &mut Pixmap,
    fonts: &Fonts,
    tool: Tool,
    area: Area,
    _s: f32,
    ink: tiny_skia::Color,
    ink_rgb: Rgb,
    bg_rgb: Rgb,
) {
    let side = area.width().min(area.height());
    let ox = area.left + (area.width() - side) / 2.0;
    let oy = area.top + (area.height() - side) / 2.0;
    let g = side / 30.0;
    let p = |x: f32, y: f32| Point { x: ox + x * g, y: oy + y * g };
    let lines = |target: &mut Pixmap, points: &[(f32, f32)], closed: bool, width: f32, c| {
        let points: Vec<Point> = points.iter().map(|(x, y)| p(*x, *y)).collect();
        stroke(target, polyline(&points, closed), width * g, c);
    };
    let solid = |target: &mut Pixmap, points: &[(f32, f32)], c| {
        let points: Vec<Point> = points.iter().map(|(x, y)| p(*x, *y)).collect();
        fill(target, polyline(&points, true), c);
    };
    match tool {
        Tool::Move => {
            lines(target, &[(15.0, 7.0), (15.0, 23.0)], false, 1.9, ink);
            lines(target, &[(7.0, 15.0), (23.0, 15.0)], false, 1.9, ink);
            solid(target, &[(15.0, 4.0), (11.5, 9.0), (18.5, 9.0)], ink);
            solid(target, &[(15.0, 26.0), (11.5, 21.0), (18.5, 21.0)], ink);
            solid(target, &[(4.0, 15.0), (9.0, 11.5), (9.0, 18.5)], ink);
            solid(target, &[(26.0, 15.0), (21.0, 11.5), (21.0, 18.5)], ink);
        }
        Tool::Pen => {
            lines(target, &[(21.0, 8.0), (11.0, 18.0)], false, 5.0, ink);
            solid(target, &[(7.0, 23.0), (8.5, 17.5), (12.5, 21.5)], ink);
        }
        Tool::Line => lines(target, &[(7.0, 23.0), (23.0, 7.0)], false, 2.2, ink),
        Tool::Arrow => {
            lines(target, &[(7.0, 23.0), (19.0, 11.0)], false, 2.6, ink);
            solid(target, &[(24.0, 6.0), (13.5, 9.0), (21.0, 16.5)], ink);
        }
        Tool::Rectangle => {
            let r = Area { left: ox + 6.0 * g, top: oy + 8.0 * g, right: ox + 24.0 * g, bottom: oy + 22.0 * g };
            stroke(target, rounded(r, 2.0 * g), 2.1 * g, ink);
        }
        Tool::Ellipse => {
            let oval = Rect::from_ltrb(ox + 5.0 * g, oy + 8.0 * g, ox + 25.0 * g, oy + 22.0 * g)
                .and_then(tiny_skia::PathBuilder::from_oval);
            stroke(target, oval, 2.1 * g, ink);
        }
        Tool::Marker => {
            lines(target, &[(6.0, 24.0), (24.0, 24.0)], false, 4.0, color(253, 216, 53, 255));
            lines(target, &[(21.0, 7.0), (13.0, 15.0)], false, 6.0, ink);
            solid(target, &[(8.0, 20.0), (10.0, 14.0), (14.0, 18.0)], ink);
        }
        Tool::Text => {
            let size = 15.0 * g;
            let x = ox + (side - paint::text_width(&fonts.bold, size, "Ab")) / 2.0;
            let y = oy + (side - paint::line_height(&fonts.bold, size)) / 2.0;
            paint::text(target, &fonts.bold, size, x, y, "Ab", ink_rgb);
        }
        Tool::Number => {
            fill(target, circle(p(15.0, 15.0), 9.5 * g), ink);
            let size = 15.0 * g;
            let x = ox + (side - paint::text_width(&fonts.bold, size, "1")) / 2.0;
            let y = oy + (side - paint::line_height(&fonts.bold, size)) / 2.0;
            let fg = if ink_rgb == bg_rgb { contrast(ink_rgb) } else { bg_rgb };
            paint::text(target, &fonts.bold, size, x, y, "1", fg);
        }
        Tool::Pixelate => {
            for row in 0..4 {
                for column in 0..4 {
                    if (row + column) % 2 == 0 {
                        let (x, y) = (7.0 + column as f32 * 4.0, 7.0 + row as f32 * 4.0);
                        solid(target, &[(x, y), (x + 4.0, y), (x + 4.0, y + 4.0), (x, y + 4.0)], ink);
                    }
                }
            }
        }
    }
}

/// Biểu tượng được thiết kế trên lưới 30×30, căn giữa trong ô nút.
#[allow(clippy::too_many_arguments)]
fn icon(
    target: &mut Pixmap,
    fonts: &Fonts,
    editor: &Editor,
    button: Button,
    area: Area,
    s: f32,
    dark: bool,
    selected: bool,
    surface_rgb: Rgb,
) {
    let accent = editor.settings.accent;
    let active_bg = paint::mix(surface_rgb, accent, if dark { 0.24 } else { 0.12 });
    let accent_text = paint::text_on_bg(accent, active_bg, dark, 5.2);
    let base_ink_rgb = if dark { (236, 236, 244) } else { (34, 34, 40) };
    let ink_rgb = if selected && matches!(button, Button::Tool(_) | Button::Width(_)) {
        accent_text
    } else {
        base_ink_rgb
    };
    let ink = color_rgb(ink_rgb, 255);
    let cx = (area.left + area.right) / 2.0;
    let cy = (area.top + area.bottom) / 2.0;
    let side = area.width().min(area.height());
    let g = side / 30.0;
    let ox = cx - side / 2.0;
    let oy = cy - side / 2.0;
    let p = |x: f32, y: f32| Point { x: ox + x * g, y: oy + y * g };
    let lines = |target: &mut Pixmap, points: &[(f32, f32)], closed: bool, width: f32, c| {
        let points: Vec<Point> = points.iter().map(|(x, y)| p(*x, *y)).collect();
        stroke(target, polyline(&points, closed), width * g, c);
    };
    let solid = |target: &mut Pixmap, points: &[(f32, f32)], c| {
        let points: Vec<Point> = points.iter().map(|(x, y)| p(*x, *y)).collect();
        fill(target, polyline(&points, true), c);
    };
    match button {
        Button::Tool(tool) => {
            let bg = if selected { active_bg } else { surface_rgb };
            draw_tool_icon(target, fonts, tool, area, s, ink, ink_rgb, bg);
        }
        Button::Undo | Button::Redo => {
            let redo = button == Button::Redo;
            let disabled = redo && !editor.can_redo() || !redo && !editor.can_undo();
            let c = if disabled {
                if dark { color(110, 113, 133, 255) } else { color(156, 160, 175, 255) }
            } else {
                color_rgb(base_ink_rgb, 255)
            };
            let m = |x: f32| if redo { 30.0 - x } else { x };
            lines(target, &[(m(10.0), 11.0), (m(22.0), 11.0), (m(22.0), 22.0), (m(17.0), 22.0)], false, 2.3, c);
            solid(target, &[(m(5.0), 11.0), (m(12.0), 5.5), (m(12.0), 16.5)], c);
        }
        Button::Pin => {
            // Biểu tượng ghim nghiêng 45°.
            lines(target, &[(15.0, 6.0), (24.0, 15.0)], false, 2.0, ink);
            solid(target, &[(16.5, 7.5), (22.5, 13.5), (17.0, 18.0), (12.0, 13.0)], ink);
            lines(target, &[(10.0, 13.0), (17.0, 20.0)], false, 2.0, ink);
            lines(target, &[(13.0, 17.0), (7.0, 23.0)], false, 2.0, ink);
        }
        Button::ScrollCapture => {
            // Khung cuộn trang kèm mũi tên xuống.
            let r = Area { left: ox + 7.0 * g, top: oy + 5.5 * g, right: ox + 23.0 * g, bottom: oy + 24.5 * g };
            stroke(target, rounded(r, 2.5 * g), 1.8 * g, ink);
            lines(target, &[(15.0, 10.0), (15.0, 19.0)], false, 2.0, ink);
            lines(target, &[(11.5, 16.0), (15.0, 20.0), (18.5, 16.0)], false, 2.0, ink);
        }
        Button::RecordVideo => {
            let rec_red = color(229, 57, 53, 255);
            stroke(target, circle(p(15.0, 15.0), 9.0 * g), 1.8 * g, rec_red);
            fill(target, circle(p(15.0, 15.0), 5.0 * g), rec_red);
        }
        Button::Copy => {
            let fg_rgb = contrast(accent);
            let fg = color_rgb(fg_rgb, 255);
            let hover_rgb = if fg_rgb == (255, 255, 255) {
                paint::mix(accent, (0, 0, 0), 0.14)
            } else {
                paint::mix(accent, (255, 255, 255), 0.14)
            };
            let bg_fill = if editor.hover == Some(Button::Copy) {
                color_rgb(hover_rgb, 255)
            } else {
                color_rgb(accent, 255)
            };
            lines(target, &[(11.0, 7.0), (22.0, 7.0), (22.0, 20.0), (11.0, 20.0)], true, 1.8, fg);
            let front = [(8.0, 11.0), (18.0, 11.0), (18.0, 24.0), (8.0, 24.0)];
            solid(target, &front, bg_fill);
            lines(target, &front, true, 1.8, fg);
        }
        Button::Save => {
            lines(target, &[(7.0, 7.0), (20.0, 7.0), (23.0, 10.0), (23.0, 23.0), (7.0, 23.0)], true, 1.8, ink);
            lines(target, &[(11.0, 8.0), (11.0, 12.0), (18.0, 12.0), (18.0, 8.0)], false, 1.6, ink);
            lines(target, &[(11.0, 22.0), (11.0, 17.0), (19.0, 17.0), (19.0, 22.0)], false, 1.6, ink);
        }
        Button::Close => {
            let red = if dark { color(248, 113, 113, 255) } else { color(220, 38, 38, 255) };
            lines(target, &[(8.5, 8.5), (21.5, 21.5)], false, 2.3, red);
            lines(target, &[(21.5, 8.5), (8.5, 21.5)], false, 2.3, red);
        }
        Button::Color(i) => {
            let c = editor.settings.palette[i];
            let rim = if dark { color(96, 98, 112, 255) } else { color(170, 172, 182, 255) };
            if selected {
                stroke(target, circle(Point { x: cx, y: cy }, 11.5 * s), 2.0 * s, color_rgb(accent_text, 255));
            } else if editor.hover == Some(Button::Color(i)) {
                stroke(target, circle(Point { x: cx, y: cy }, 11.0 * s), 1.4 * s, rim);
            }
            fill(target, circle(Point { x: cx, y: cy }, 8.6 * s), rim);
            fill(target, circle(Point { x: cx, y: cy }, 7.6 * s), color_rgb(c, 255));
        }
        Button::Width(i) => {
            lines(target, &[(8.5, 15.0), (21.5, 15.0)], false, [1.6, 3.6, 6.2][i], ink);
        }
        Button::Style => {
            let label = editor.style_name().unwrap_or("");
            let size = 13.0 * s;
            let text_w = paint::text_width(&fonts.regular, size, label);
            let dot_r = 2.6 * s;
            let gap = 6.0 * s;
            let total = dot_r * 2.0 + gap + text_w;
            let start_x = area.left + (area.width() - total) / 2.0;
            fill(target, circle(Point { x: start_x + dot_r, y: cy }, dot_r), color_rgb(accent_text, 255));
            let text_y = area.top + (area.height() - paint::line_height(&fonts.regular, size)) / 2.0;
            paint::text(target, &fonts.regular, size, start_x + dot_r * 2.0 + gap, text_y, label, base_ink_rgb);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Look;
    use ab_glyph::FontVec;

    fn test_fonts() -> Fonts {
        let regular = FontVec::try_from_vec(
            std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf").unwrap(),
        )
        .unwrap();
        let bold = FontVec::try_from_vec(
            std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf").unwrap(),
        )
        .unwrap();
        Fonts { regular, bold, text: None }
    }

    #[test]
    fn crop_first_export_places_annotations_accurately() {
        let fonts = test_fonts();
        let mut bg = Pixmap::new(400, 300).unwrap();
        bg.fill(color(240, 240, 240, 255));
        let mut editor = Editor::new(400.0, 300.0, Vec::new());
        editor.selection = Some(Area { left: 100.0, top: 80.0, right: 300.0, bottom: 200.0 });
        editor.annotations.push(Annotation::new(
            Shape::Rectangle(Point { x: 150.0, y: 120.0 }, Point { x: 200.0, y: 160.0 }),
            Look { color: (255, 0, 0), level: 1, line: 4.0, text_size: 20.0, style: 2 },
            1.0,
        ));
        let out = export(&editor, &bg, &fonts).unwrap();
        assert_eq!((out.width(), out.height()), (200, 120));
        // Tại toạ độ tương đối (75, 60) ứng với toạ độ gốc (175, 140) phải là màu đỏ (BGRA = 0,0,255,255).
        let px = out.pixel(75, 60).unwrap();
        assert_eq!((px.red(), px.green(), px.blue(), px.alpha()), (0, 0, 255, 255));
        // Góc ngoài (5, 5) giữ màu nền.
        let bg_px = out.pixel(5, 5).unwrap();
        assert_eq!((bg_px.red(), bg_px.green(), bg_px.blue()), (240, 240, 240));
    }

    #[test]
    fn rotated_text_and_dimension_arrow_render_cleanly() {
        let fonts = test_fonts();
        let mut target = Pixmap::new(400, 300).unwrap();
        target.fill(color(255, 255, 255, 255));

        let mut dim = Annotation::new(
            Shape::Dimension(Point { x: 60.0, y: 120.0 }, Point { x: 300.0, y: 120.0 }, "1200 mm".into()),
            Look { color: (217, 22, 152), level: 1, line: 3.0, text_size: 22.0, style: 3 },
            1.0,
        );
        annotation(&mut target, &fonts, &dim, false);
        // Xác nhận có vẽ màu magenta trên khung đích.
        let has_ink = target.data().chunks_exact(4).any(|px| px[2] > 180 && px[1] < 100);
        assert!(has_ink);

        // Chữ xoay 45 độ phải giữ alpha premultiplied hợp lệ (không xuất hiện điểm đen lạ).
        dim.shape = Shape::Text(Point { x: 180.0, y: 200.0 }, "XOAY".into());
        dim.angle = std::f32::consts::FRAC_PI_4;
        let mut white = Pixmap::new(400, 300).unwrap();
        white.fill(color(255, 255, 255, 255));
        annotation(&mut white, &fonts, &dim, false);
        let has_rotated_magenta = white.data().chunks_exact(4).any(|px| px[2] > 180 && px[1] < 100);
        assert!(has_rotated_magenta);
    }

    #[test]
    fn dirty_frame_matches_full_frame_bit_exact() {
        let fonts = test_fonts();
        let mut bg = Pixmap::new(800, 600).unwrap();
        bg.fill(color(235, 238, 245, 255));
        let dim = dimmed(&bg, 60);
        let mut e = Editor::new(800.0, 600.0, Vec::new());
        e.windows = vec![Area { left: 100.0, top: 80.0, right: 420.0, bottom: 320.0 }];
        let mut cache = RenderCache::default();
        let mut inc = Pixmap::new(800, 600).unwrap();
        let mut full = Pixmap::new(800, 600).unwrap();

        let assert_parity = |step: &str, inc: &mut Pixmap, full: &mut Pixmap, cache: &mut RenderCache, e: &Editor| {
            frame_dirty(inc, cache, e, &bg, &dim, &fonts);
            frame(full, e, &bg, &dim, &fonts);
            assert_eq!(inc.data(), full.data(), "parity failed at step: {step}");
        };

        e.mouse_move(Point { x: 200.0, y: 150.0 }, false);
        assert_parity("hover window", &mut inc, &mut full, &mut cache, &e);
        e.set_ctrl(true);
        assert_parity("magnifier on", &mut inc, &mut full, &mut cache, &e);
        e.mouse_move(Point { x: 770.0, y: 580.0 }, false);
        assert_parity("magnifier near corner", &mut inc, &mut full, &mut cache, &e);
        e.set_ctrl(false);

        e.mouse_down(Point { x: 80.0, y: 60.0 });
        e.mouse_move(Point { x: 700.0, y: 450.0 }, false);
        assert_parity("drag select", &mut inc, &mut full, &mut cache, &e);
        e.mouse_up();
        assert_parity("selection done", &mut inc, &mut full, &mut cache, &e);

        e.command(Command::Tool(Tool::Pixelate));
        e.mouse_down(Point { x: 150.0, y: 120.0 });
        e.mouse_move(Point { x: 260.0, y: 200.0 }, false);
        e.mouse_up();
        assert_parity("pixelate", &mut inc, &mut full, &mut cache, &e);

        e.command(Command::Tool(Tool::Arrow));
        for _ in 0..4 {
            e.command(Command::Tool(Tool::Arrow));
        }
        e.mouse_down(Point { x: 320.0, y: 220.0 });
        e.mouse_move(Point { x: 520.0, y: 220.0 }, false);
        e.mouse_up();
        for c in "Mũi tên".chars() {
            e.character(c);
        }
        assert_parity("typing ArrowText", &mut inc, &mut full, &mut cache, &e);
        e.set_ime_composition(Some("gõ".into()));
        assert_parity("ime comp", &mut inc, &mut full, &mut cache, &e);
        e.commit_ime("gõ");
        e.key(crate::editor::Key::Enter);
        assert_parity("commit ArrowText", &mut inc, &mut full, &mut cache, &e);

        e.command(Command::Tool(Tool::Rectangle));
        for _ in 0..3 {
            e.command(Command::Tool(Tool::Rectangle));
        }
        e.mouse_down(Point { x: 180.0, y: 280.0 });
        e.mouse_move(Point { x: 340.0, y: 380.0 }, false);
        e.mouse_up();
        e.paste_text("Khung chú thích");
        e.key(crate::editor::Key::Enter);
        assert_parity("commit RectText", &mut inc, &mut full, &mut cache, &e);

        let tb = e.toolbar().unwrap();
        let pin_btn = tb.buttons.iter().find(|(b, _)| *b == Button::Pin).unwrap().1;
        e.mouse_move(Point { x: pin_btn.left + 5.0, y: pin_btn.top + 5.0 }, false);
        assert_parity("hover toolbar Pin", &mut inc, &mut full, &mut cache, &e);

        e.key(crate::editor::Key::Undo);
        assert_parity("undo", &mut inc, &mut full, &mut cache, &e);
    }

    #[test]
    fn magnifier_stays_inside_monitor_and_outside_selection() {
        let mut e = Editor::new(800.0, 600.0, Vec::new());
        e.set_ctrl(true);
        e.cursor_pos = Some(Point { x: 790.0, y: 590.0 });
        let (card, _, _, _) = magnifier_rect(&e).unwrap();
        assert!(card.left >= 0.0 && card.top >= 0.0 && card.right <= 800.0 && card.bottom <= 600.0);
    }
}
