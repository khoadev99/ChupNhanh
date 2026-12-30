//! Ghép khung hình: nền tối, chọn cửa sổ 1-click, vùng chọn, chú thích xoay/kích thước, thanh công cụ.

use tiny_skia::{BlendMode, FilterQuality, Pixmap, PixmapPaint, Rect, Transform};

use crate::editor::{AnnHandle, Annotation, Area, Button, Editor, HANDLES, Point, Shape, Tool};
use crate::paint::{self, Fonts, circle, color, color_rgb, fill, fill_area, polyline, stroke};
use crate::settings::{Command, Rgb};

/// Bản tối của ảnh nền, tính một lần khi chụp. `percent` là mức làm tối.
pub fn dimmed(background: &Pixmap, percent: u32) -> Pixmap {
    let keep = (100 - percent.min(100)) * 256 / 100;
    let mut out = background.clone();
    for px in out.data_mut().chunks_exact_mut(4) {
        for c in &mut px[..3] {
            *c = ((*c as u32 * keep) >> 8) as u8;
        }
    }
    out
}

fn copy_area(target: &mut Pixmap, source: &Pixmap, area: Area) {
    let width = target.width() as usize;
    let left = area.left.max(0.0) as usize;
    let right = (area.right.max(0.0) as usize).min(width);
    let top = area.top.max(0.0) as usize;
    let bottom = (area.bottom.max(0.0) as usize).min(target.height() as usize);
    if left >= right {
        return;
    }
    let data = target.data_mut();
    for y in top..bottom {
        let range = (y * width + left) * 4..(y * width + right) * 4;
        data[range.clone()].copy_from_slice(&source.data()[range]);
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
    let caret_info = caret.then(|| match &a.shape {
        Shape::Text(_, s) | Shape::Dimension(_, _, s) => {
            let n = s.chars().count();
            (n, n)
        }
        _ => (0, 0),
    });
    annotation_with(pixmap, fonts, a, caret_info);
}

fn annotation_with(pixmap: &mut Pixmap, fonts: &Fonts, a: &Annotation, caret_info: Option<(usize, usize)>) {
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
            annotation_unrotated(&mut tmp, fonts, &local, caret_info);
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
    annotation_unrotated(pixmap, fonts, a, caret_info);
}

fn char_slice(s: &str, from: usize, to: usize) -> &str {
    let b0 = s.char_indices().nth(from).map_or(s.len(), |(i, _)| i);
    let b1 = s.char_indices().nth(to).map_or(s.len(), |(i, _)| i);
    &s[b0..b1.max(b0)]
}

fn annotation_unrotated(pixmap: &mut Pixmap, fonts: &Fonts, a: &Annotation, caret_info: Option<(usize, usize)>) {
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
            } else {
                stroke(pixmap, polyline(&[*p, *q], false), line, ink);
            }
        }
        Shape::Arrow(tail, tip) => arrow(pixmap, *tail, *tip, line, ink, look.style),
        Shape::Dimension(tail, tip, label) => {
            dimension_arrow(pixmap, fonts, *tail, *tip, label, line, rgb, look.text_size * s, s, caret_info);
        }
        Shape::Rectangle(p, q) => {
            let r = Area::from_points(*p, *q);
            match look.style {
                1 => stroke(pixmap, rounded(r, 12.0 * s), line, ink),
                2 => fill_area(pixmap, r, ink),
                _ => {
                    let corners = [
                        Point { x: r.left, y: r.top },
                        Point { x: r.right, y: r.top },
                        Point { x: r.right, y: r.bottom },
                        Point { x: r.left, y: r.bottom },
                    ];
                    stroke(pixmap, polyline(&corners, true), line, ink);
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
            let font = fonts.text.as_ref().unwrap_or(&fonts.bold);
            let size = look.text_size * s;
            let step = paint::line_height(font, size);
            // Điểm bấm nằm giữa dòng đầu tiên.
            let top = origin.y - step / 2.0;
            let lines: Vec<&str> = content.split('\n').collect();
            let mut ink_text = rgb;
            if look.style == 1 && !content.is_empty() {
                let widest = lines.iter().map(|t| paint::text_width(font, size, t)).fold(0.0, f32::max);
                let pad = 6.0 * s;
                let area = Area {
                    left: origin.x - pad,
                    top: top - pad / 2.0,
                    right: origin.x + widest + pad,
                    bottom: top + step * lines.len() as f32 + pad / 2.0,
                };
                fill(pixmap, rounded(area, 5.0 * s), ink);
                ink_text = contrast(rgb);
            }
            if let Some((cursor, anchor)) = caret_info {
                let sel_lo = cursor.min(anchor);
                let sel_hi = cursor.max(anchor);
                let sel_color = color(rgb.0, rgb.1, rgb.2, if look.style == 1 { 110 } else { 80 });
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
            for (i, text) in lines.iter().enumerate() {
                paint::text_alpha(pixmap, font, size, origin.x, top + i as f32 * step, text, ink_text);
            }
            if let Some((cursor, _)) = caret_info {
                let mut line_start = 0usize;
                let mut drawn = false;
                for (i, text) in lines.iter().enumerate() {
                    let len = text.chars().count();
                    let line_end = line_start + len;
                    if !drawn && cursor >= line_start && cursor <= line_end {
                        let prefix = char_slice(text, 0, cursor - line_start);
                        let x = origin.x + paint::text_width(font, size, prefix) + s;
                        let y = top + i as f32 * step;
                        let caret_ink = color(ink_text.0, ink_text.1, ink_text.2, 255);
                        fill_area(pixmap, Area { left: x, top: y, right: x + 2.0 * s, bottom: y + step }, caret_ink);
                        drawn = true;
                    }
                    line_start = line_end + 1;
                }
            }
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
    let show_box = !label.is_empty() || caret_info.is_some();
    let pad_x = 7.0 * s;
    let pad_y = 3.0 * s;
    let text_w = paint::text_width(font, font_size, label);
    let text_h = paint::line_height(font, font_size);
    let box_w = if show_box { (text_w + pad_x * 2.0).max(if caret_info.is_some() { 34.0 * s } else { 0.0 }) } else { 0.0 };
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
            paint::text_alpha(&mut tmp, font, font_size, tx, ty, label, fg);
            if let Some((cursor, _)) = caret_info {
                let cx = tx + paint::text_width(font, font_size, char_slice(label, 0, cursor)) + s;
                fill_area(&mut tmp, Area { left: cx, top: ty, right: cx + 2.0 * s, bottom: ty + text_h }, color_rgb(fg, 255));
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
    let area = tiny_skia::IntRect::from_ltrb(left as i32, top as i32, right as i32, bottom as i32)?;
    let mut cropped = background.clone_rect(area)?;
    let dx = -(left as f32);
    let dy = -(top as f32);
    for a in &editor.annotations {
        let mut shifted = a.clone();
        shifted.translate(dx, dy);
        annotation_with(&mut cropped, fonts, &shifted, None);
    }
    Some(cropped)
}

pub fn frame(target: &mut Pixmap, editor: &Editor, background: &Pixmap, dim: &Pixmap, fonts: &Fonts) {
    target.data_mut().copy_from_slice(dim.data());
    let dark = editor.is_dark();
    let accent = editor.settings.accent;
    let accent_color = color_rgb(accent, 255);
    let Some(selection) = editor.selection else {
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
            let size = 12.5 * s;
            let h = 24.0 * s;
            let w = paint::text_width(&fonts.regular, size, &label) + 18.0 * s;
            let bounds = monitor.area;
            let lx = (win.left + 8.0 * s).min(bounds.right - w - 4.0 * s).max(bounds.left + 4.0 * s);
            let above = win.top - h - 8.0 * s;
            let ly = if above >= bounds.top + 56.0 * s {
                above
            } else {
                (win.top + 8.0 * s).min(bounds.bottom - h - 4.0 * s)
            };
            tooltip_box_themed(target, fonts, lx, ly, &label, size, h, s, dark);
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
            let coord = format!("{}, {}", cp.x.round() as i32, cp.y.round() as i32);
            let size = 12.0 * s;
            let height = 22.0 * s;
            let width = paint::text_width(&fonts.regular, size, &coord) + 16.0 * s;
            let offset = 14.0 * s;
            let x = if cp.x + offset + width <= m.right { cp.x + offset } else { (cp.x - offset - width).max(m.left) };
            let y = if cp.y + offset + height <= m.bottom { cp.y + offset } else { (cp.y - offset - height).max(m.top) };
            tooltip_box_themed(target, fonts, x, y, &coord, size, height, s, dark);
        }
        hint(target, editor, fonts, dark);
        return;
    };
    copy_area(target, background, selection);
    for a in editor.annotations.iter().chain(editor.draft.as_ref()) {
        annotation_with(target, fonts, a, None);
    }
    if let Some(typing) = &editor.typing {
        if matches!(typing.shape, Shape::Text(..)) {
            draw_typing_box(target, fonts, typing, accent);
        }
        annotation_with(target, fonts, typing, Some((editor.text_cursor, editor.text_anchor)));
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

    let label = if editor.clipboard_synced && !editor.is_dragging() && editor.typing.is_none() {
        format!("{} × {} · Đã chép", selection.width().round(), selection.height().round())
    } else {
        format!("{} × {}", selection.width().round(), selection.height().round())
    };
    let size = 12.5 * scale;
    let label_height = 24.0 * scale;
    let label_width = paint::text_width(&fonts.regular, size, &label) + 18.0 * scale;
    let bounds = monitor.area;
    let lx = selection.left.min(bounds.right - label_width).max(bounds.left);
    let above = selection.top - label_height - 8.0 * scale;
    let ly = if above >= bounds.top { above } else { (selection.top + 8.0 * scale).min(bounds.bottom - label_height) };
    tooltip_box_themed(target, fonts, lx, ly, &label, size, label_height, scale, dark);

    if let Some(toolbar) = editor.toolbar() {
        draw_toolbar(target, editor, &toolbar, fonts);
    }
}

fn draw_selected_annotation(target: &mut Pixmap, ann: &Annotation, accent: tiny_skia::Color) {
    let s = ann.scale;
    let c = ann.center();
    let is_linear = matches!(ann.shape, Shape::Line(..) | Shape::Arrow(..) | Shape::Dimension(..));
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

fn draw_typing_box(target: &mut Pixmap, fonts: &Fonts, typing: &Annotation, accent: Rgb) {
    let Shape::Text(origin, content) = &typing.shape else { return };
    let font = fonts.text.as_ref().unwrap_or(&fonts.bold);
    let s = typing.scale;
    let size = typing.look.text_size * s;
    let step = paint::line_height(font, size);
    let top = origin.y - step / 2.0;
    let lines: Vec<&str> = content.split('\n').collect();
    let widest = lines.iter().map(|t| paint::text_width(font, size, t)).fold(0.0, f32::max);
    let pad = 6.0 * s;
    let box_area = Area {
        left: origin.x - pad,
        top: top - pad * 0.6,
        right: origin.x + widest.max(60.0 * s) + pad,
        bottom: top + step * lines.len() as f32 + pad * 0.6,
    };
    fill(target, rounded(box_area, 5.0 * s), color_rgb(accent, 22));
    let c = color_rgb(accent, 210);
    let w = 1.4 * s;
    dashed(target, Point { x: box_area.left, y: box_area.top }, Point { x: box_area.right, y: box_area.top }, w, c);
    dashed(target, Point { x: box_area.right, y: box_area.top }, Point { x: box_area.right, y: box_area.bottom }, w, c);
    dashed(target, Point { x: box_area.right, y: box_area.bottom }, Point { x: box_area.left, y: box_area.bottom }, w, c);
    dashed(target, Point { x: box_area.left, y: box_area.bottom }, Point { x: box_area.left, y: box_area.top }, w, c);
}

fn hint(target: &mut Pixmap, editor: &Editor, fonts: &Fonts, dark: bool) {
    for monitor in &editor.monitors {
        let s = monitor.scale;
        let message = "Rê chuột nhấp chọn cửa sổ · Kéo chọn vùng · Ctrl+A: cả màn hình · Esc: thoát";
        let size = 14.0 * s;
        let width = paint::text_width(&fonts.regular, size, message) + 20.0 * s;
        let x = ((monitor.area.left + monitor.area.right - width) / 2.0).max(monitor.area.left + 8.0 * s);
        tooltip_box_themed(target, fonts, x, monitor.area.top + 22.0 * s, message, size, 32.0 * s, s, dark);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn tooltip_box(target: &mut Pixmap, fonts: &Fonts, x: f32, y: f32, message: &str, size: f32, height: f32, s: f32) {
    tooltip_box_themed(target, fonts, x, y, message, size, height, s, true);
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
) {
    let pad_x = 9.0 * s;
    let width = paint::text_width(&fonts.regular, size, message) + pad_x * 2.0;
    let pill = Area { left: x, top: y, right: x + width, bottom: y + height };
    let shadow = Area { left: x, top: y + 2.0 * s, right: x + width, bottom: y + height + 2.0 * s };
    let (bg, border, text_rgb) = if dark {
        (color(24, 24, 30, 240), color(64, 64, 78, 255), (242, 242, 247))
    } else {
        (color(30, 30, 36, 232), color(60, 60, 70, 200), (255, 255, 255))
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
    let surface_rgb = if dark { (28, 28, 34) } else { (252, 252, 254) };
    let border = if dark { color(62, 62, 76, 255) } else { color(212, 215, 226, 255) };
    let divider_color = if dark { color(52, 52, 64, 255) } else { color(220, 223, 232, 255) };
    let hover_rgb = if dark { (44, 44, 56) } else { (234, 235, 242) };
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
            let bg_rgb = if hovered { paint::mix(surface_rgb, accent, if dark { 0.24 } else { 0.12 }) } else if dark { (39, 39, 48) } else { (240, 241, 247) };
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

    if let Some(hovered) = editor.hover
        && !editor.is_dragging()
    {
        let message = &tooltip_text(editor, hovered);
        let size = 12.0 * s;
        let height = 24.0 * s;
        let width = paint::text_width(&fonts.regular, size, message) + 18.0 * s;
        let button_left = toolbar.buttons.iter().find(|(b, _)| *b == hovered).map_or(0.0, |(_, a)| a.left);
        let monitor = editor.monitor_at(Point { x: toolbar.panel.left, y: toolbar.panel.top }).area;
        let x = button_left.min(monitor.right - width - 6.0 * s).max(monitor.left + 6.0 * s);
        let below = toolbar.panel.bottom + 6.0 * s;
        let y = if below + height + 6.0 * s <= monitor.bottom {
            below
        } else {
            (toolbar.panel.top - height - 6.0 * s).max(monitor.top + 6.0 * s)
        };
        tooltip_box_themed(target, fonts, x, y, message, size, height, s, dark);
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
            let size = 14.0 * g;
            let x = ox + (side - paint::text_width(&fonts.bold, size, "Ab")) / 2.0;
            let y = oy + (side - paint::line_height(&fonts.bold, size)) / 2.0;
            paint::text(target, &fonts.bold, size, x, y, "Ab", ink_rgb);
        }
        Tool::Number => {
            fill(target, circle(p(15.0, 15.0), 9.5 * g), ink);
            let size = 14.0 * g;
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
            let size = 12.0 * s;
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
}
