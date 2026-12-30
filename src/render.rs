//! Ghép khung hình: nền tối, vùng chọn, chú thích, thanh công cụ.

use tiny_skia::{Pixmap, Rect};

use crate::editor::{Annotation, Area, Button, Editor, HANDLES, Point, Shape, Tool};
use crate::settings::{Command, Rgb};
use crate::paint::{self, Fonts, circle, color, color_rgb, fill, fill_area, polyline, stroke};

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

fn is_bright(c: Rgb) -> bool {
    c.0 as u32 * 3 + c.1 as u32 * 6 + c.2 as u32 > 1800
}

/// Màu chữ đọc được trên nền `c`.
pub fn contrast(c: Rgb) -> Rgb {
    if is_bright(c) { (33, 33, 33) } else { (255, 255, 255) }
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
                let block = [12.0, 16.0, 24.0][look.level] * s;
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
            for (i, text) in lines.iter().enumerate() {
                paint::text(pixmap, font, size, origin.x, top + i as f32 * step, text, ink_text);
            }
            if caret {
                let last = lines.last().copied().unwrap_or("");
                let x = origin.x + paint::text_width(font, size, last) + s;
                let y = top + (lines.len() - 1) as f32 * step;
                let caret_ink = color(ink_text.0, ink_text.1, ink_text.2, 255);
                fill_area(pixmap, Area { left: x, top: y, right: x + 2.0 * s, bottom: y + step }, caret_ink);
            }
        }
        Shape::Number(center, n) => {
            let radius = [11.0, 14.0, 19.0][look.level] * s;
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
            paint::text(pixmap, &fonts.bold, size, x, y, &label, contrast(rgb));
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

/// Ảnh kết quả: nền gốc cộng chú thích, cắt theo vùng chọn. Vẫn là BGRA.
pub fn export(editor: &Editor, background: &Pixmap, fonts: &Fonts) -> Option<Pixmap> {
    let s = editor.selection?;
    let mut full = background.clone();
    for a in &editor.annotations {
        annotation(&mut full, fonts, a, false);
    }
    let left = s.left.round().max(0.0) as u32;
    let top = s.top.round().max(0.0) as u32;
    let right = (s.right.round() as u32).min(full.width());
    let bottom = (s.bottom.round() as u32).min(full.height());
    let area = tiny_skia::IntRect::from_ltrb(left as i32, top as i32, right as i32, bottom as i32)?;
    full.clone_rect(area)
}

pub fn frame(target: &mut Pixmap, editor: &Editor, background: &Pixmap, dim: &Pixmap, fonts: &Fonts) {
    target.data_mut().copy_from_slice(dim.data());
    let dark = editor.is_dark();
    let accent = editor.settings.accent;
    let accent_color = color_rgb(accent, 255);
    let Some(selection) = editor.selection else {
        if let Some(cp) = editor.cursor_pos {
            let monitor = editor.monitor_at(cp);
            let s = monitor.scale;
            let m = monitor.area;
            let guide_shadow = color(0, 0, 0, 72);
            let guide = color_rgb(accent, 118);
            // Đường gióng ngang / dọc mỏng để canh góc chính xác trước khi kéo.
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
        annotation(target, fonts, a, false);
    }
    if let Some(typing) = &editor.typing {
        draw_typing_box(target, fonts, typing, accent);
        annotation(target, fonts, typing, true);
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
        let message = "Kéo chuột để chọn vùng · Enter: chép cả màn hình · Chuột phải / Esc: thoát";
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
                Tool::Move => "Di chuyển vùng chọn",
                Tool::Ellipse => "Hình ellipse",
                Tool::Rectangle => "Hình chữ nhật",
                Tool::Number => "Đánh số thứ tự",
                Tool::Pixelate => "Làm mờ kiểu pixel",
                other => other.name(),
            };
            let note = match t {
                Tool::Move => " · Mũi tên (1px), Shift+Mũi tên (10px)",
                Tool::Line | Tool::Arrow => " · giữ Shift: góc 45°",
                Tool::Rectangle => " · giữ Shift: hình vuông",
                Tool::Ellipse => " · giữ Shift: hình tròn",
                Tool::Text => " · Enter: xong, Shift+Enter: xuống dòng",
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
        Button::Width(i) => ["Nét mảnh", "Nét vừa", "Nét đậm"][i].into(),
        Button::Style => format!("Kiểu {}: {} · bấm để đổi", editor.tool.name(), editor.style_name().unwrap_or("")),
    }
}

fn draw_toolbar(target: &mut Pixmap, editor: &Editor, toolbar: &crate::editor::ToolbarLayout, fonts: &Fonts) {
    let s = toolbar.scale;
    let dark = editor.is_dark();
    let accent = editor.settings.accent;
    let accent_text = paint::accent_for_text(accent, dark);
    let surface_rgb = if dark { (28, 28, 34) } else { (252, 252, 255) };
    let border = if dark { color(62, 62, 76, 255) } else { color(212, 214, 224, 255) };
    let divider_color = if dark { color(54, 54, 66, 255) } else { color(224, 226, 234, 255) };
    let hover_rgb = if dark { (46, 46, 58) } else { (234, 235, 242) };
    let active_bg = paint::mix(surface_rgb, accent, if dark { 0.30 } else { 0.16 });
    let active_border = color_rgb(accent_text, 110);
    let close_hover_rgb = if dark { (78, 32, 36) } else { (253, 232, 232) };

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
            let fill_rgb = if hovered { paint::mix(accent, (255, 255, 255), 0.12) } else { accent };
            fill(target, rounded(pill, 6.0 * s), color_rgb(fill_rgb, 255));
        } else if *button == Button::Close && hovered {
            fill(target, rounded(pill, 6.0 * s), color_rgb(close_hover_rgb, 255));
        } else if *button == Button::Style {
            let bg_rgb = if hovered { paint::mix(surface_rgb, accent, if dark { 0.28 } else { 0.14 }) } else if dark { (38, 38, 48) } else { (243, 244, 249) };
            let bd = if hovered { color_rgb(accent_text, 140) } else { border };
            fill(target, rounded(pill, 6.0 * s), color_rgb(bg_rgb, 255));
            stroke(target, rounded(pill, 6.0 * s), s, bd);
        } else if !matches!(*button, Button::Color(_)) && selected {
            fill(target, rounded(pill, 6.0 * s), color_rgb(active_bg, 255));
            stroke(target, rounded(pill, 6.0 * s), s, active_border);
        } else if hovered && !matches!(*button, Button::Color(_)) {
            fill(target, rounded(pill, 6.0 * s), color_rgb(hover_rgb, 255));
        }
        icon(target, fonts, editor, *button, *area, s, dark, selected, surface_rgb);
    }

    if let Some(hovered) = editor.hover
        && !editor.is_dragging()
    {
        let message = &tooltip_text(editor, hovered);
        let size = 12.5 * s;
        let height = 24.0 * s;
        let width = paint::text_width(&fonts.regular, size, message) + 18.0 * s;
        let button_left = toolbar.buttons.iter().find(|(b, _)| *b == hovered).map_or(0.0, |(_, a)| a.left);
        let monitor = editor.monitor_at(Point { x: toolbar.panel.left, y: toolbar.panel.top }).area;
        let x = button_left.min(monitor.right - width).max(monitor.left);
        let below = toolbar.panel.bottom + 5.0 * s;
        let y = if below + height <= monitor.bottom { below } else { toolbar.panel.top - height - 5.0 * s };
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
    let accent_text = paint::accent_for_text(accent, dark);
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
            let bg = if selected {
                paint::mix(surface_rgb, accent, if dark { 0.30 } else { 0.16 })
            } else {
                surface_rgb
            };
            draw_tool_icon(target, fonts, tool, area, s, ink, ink_rgb, bg);
        }
        Button::Undo | Button::Redo => {
            let redo = button == Button::Redo;
            let disabled = redo && !editor.can_redo() || !redo && editor.annotations.is_empty();
            let c = if disabled {
                if dark { color(92, 94, 108, 255) } else { color(175, 177, 186, 255) }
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
            let bg_fill = if editor.hover == Some(Button::Copy) {
                color_rgb(paint::mix(accent, (255, 255, 255), 0.12), 255)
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
