//! Lõi quay video độc lập hệ điều hành: BGRA→NV12, trộn âm thanh PCM, hiệu ứng chuột, thanh quay nổi.

use tiny_skia::Pixmap;

use crate::editor::{Annotation, Area, Point, Tool};
use crate::paint::{self, Fonts, circle, color, color_rgb, fill, fill_area, polyline, stroke};
use crate::render::{self, rounded};
use crate::settings::{CursorEffects, DEFAULT_PALETTE, Rgb};

pub const AUDIO_SAMPLE_RATE: u32 = 48_000;
/// 6 màu cho con trỏ to: vàng, đen, hồng, xanh lá, xanh dương, trắng.
pub const BIG_CURSOR_COLORS: [Rgb; 6] = [
    (253, 216, 53),
    (24, 24, 28),
    (236, 72, 153),
    (34, 197, 94),
    (37, 99, 235),
    (255, 255, 255),
];

/// Chuyển khung hình BGRA (chiều rộng & cao chẵn) sang NV12 (BT.601 studio range), không cấp phát bộ nhớ.
pub fn bgra_to_nv12(bgra: &[u8], width: usize, height: usize, out: &mut [u8]) {
    debug_assert!(width.is_multiple_of(2) && height.is_multiple_of(2));
    let y_size = width * height;
    debug_assert!(bgra.len() >= y_size * 4);
    debug_assert!(out.len() >= y_size + y_size / 2);

    let (y_plane, uv_plane) = out.split_at_mut(y_size);
    let stride = width * 4;

    for row in (0..height).step_by(2) {
        let r0 = row * stride;
        let r1 = r0 + stride;
        let y0_row = row * width;
        let y1_row = y0_row + width;
        let uv_row = (row / 2) * width;

        for col in (0..width).step_by(2) {
            let p00 = r0 + col * 4;
            let p01 = p00 + 4;
            let p10 = r1 + col * 4;
            let p11 = p10 + 4;

            let (b00, g00, rr00) = (bgra[p00] as i32, bgra[p00 + 1] as i32, bgra[p00 + 2] as i32);
            let (b01, g01, rr01) = (bgra[p01] as i32, bgra[p01 + 1] as i32, bgra[p01 + 2] as i32);
            let (b10, g10, rr10) = (bgra[p10] as i32, bgra[p10 + 1] as i32, bgra[p10 + 2] as i32);
            let (b11, g11, rr11) = (bgra[p11] as i32, bgra[p11 + 1] as i32, bgra[p11 + 2] as i32);

            let luma = |r: i32, g: i32, b: i32| (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(16, 235) as u8;
            y_plane[y0_row + col] = luma(rr00, g00, b00);
            y_plane[y0_row + col + 1] = luma(rr01, g01, b01);
            y_plane[y1_row + col] = luma(rr10, g10, b10);
            y_plane[y1_row + col + 1] = luma(rr11, g11, b11);

            let ar = (rr00 + rr01 + rr10 + rr11 + 2) >> 2;
            let ag = (g00 + g01 + g10 + g11 + 2) >> 2;
            let ab = (b00 + b01 + b10 + b11 + 2) >> 2;

            let u = (((-38 * ar - 74 * ag + 112 * ab + 128) >> 8) + 128).clamp(16, 240) as u8;
            let v = (((112 * ar - 94 * ag - 18 * ab + 128) >> 8) + 128).clamp(16, 240) as u8;
            uv_plane[uv_row + col] = u;
            uv_plane[uv_row + col + 1] = v;
        }
    }
}

/// Bộ trộn âm thanh stereo 48 kHz (tiếng máy tính + micro + tiếng nhấp chuột), chống rè và đo VU.
pub struct AudioMixer {
    pub system_enabled: bool,
    pub mic_enabled: bool,
    pub click_sound_enabled: bool,
    pub system_vu: f32,
    pub mic_vu: f32,
    click_pos: Option<usize>,
}

const CLICK_LEN_SAMPLES: usize = 576; // ~12ms ở 48kHz

impl Default for AudioMixer {
    fn default() -> Self {
        Self::new(false, false, false)
    }
}

impl AudioMixer {
    pub fn new(system_enabled: bool, mic_enabled: bool, click_sound_enabled: bool) -> Self {
        AudioMixer {
            system_enabled,
            mic_enabled,
            click_sound_enabled,
            system_vu: 0.0,
            mic_vu: 0.0,
            click_pos: None,
        }
    }

    pub fn trigger_click(&mut self) {
        if self.click_sound_enabled {
            self.click_pos = Some(0);
        }
    }

    /// Trộn `sys_stereo` và `mic_stereo` (mỗi frame 2 mẫu `f32` L/R) ra `i16` interleaved.
    pub fn mix_into(&mut self, sys_stereo: &[f32], mic_stereo: &[f32], out_pcm: &mut Vec<i16>) {
        out_pcm.clear();
        let sys_frames = sys_stereo.len() / 2;
        let mic_frames = mic_stereo.len() / 2;
        let frames = sys_frames.max(mic_frames);
        if frames == 0 && self.click_pos.is_none() {
            self.system_vu *= 0.85;
            self.mic_vu *= 0.85;
            return;
        }
        let target_frames = if frames > 0 { frames } else { CLICK_LEN_SAMPLES.saturating_sub(self.click_pos.unwrap_or(0)) };
        out_pcm.reserve(target_frames * 2);

        let mut sys_peak = 0.0f32;
        let mut mic_peak = 0.0f32;

        for i in 0..target_frames {
            let (sl, sr) = if self.system_enabled && i < sys_frames {
                let (l, r) = (sys_stereo[i * 2], sys_stereo[i * 2 + 1]);
                sys_peak = sys_peak.max(l.abs()).max(r.abs());
                (l, r)
            } else {
                (0.0, 0.0)
            };
            let (ml, mr) = if self.mic_enabled && i < mic_frames {
                let (l, r) = (mic_stereo[i * 2], mic_stereo[i * 2 + 1]);
                mic_peak = mic_peak.max(l.abs()).max(r.abs());
                (l, r)
            } else {
                (0.0, 0.0)
            };
            let click = match self.click_pos {
                Some(pos) if pos < CLICK_LEN_SAMPLES => {
                    let t = pos as f32 / CLICK_LEN_SAMPLES as f32;
                    let env = (1.0 - t).powi(3);
                    let wave = (pos as f32 * 0.24).sin() * 0.65 + (pos as f32 * 0.71).sin() * 0.35;
                    self.click_pos = Some(pos + 1);
                    wave * env * 0.45
                }
                Some(_) => {
                    self.click_pos = None;
                    0.0
                }
                None => 0.0,
            };
            let to_i16 = |x: f32| (soft_limit(x) * 32767.0).round() as i16;
            out_pcm.push(to_i16(sl + ml + click));
            out_pcm.push(to_i16(sr + mr + click));
        }

        self.system_vu = (self.system_vu * 0.75).max(sys_peak.clamp(0.0, 1.0));
        self.mic_vu = (self.mic_vu * 0.75).max(mic_peak.clamp(0.0, 1.0));
    }
}

fn soft_limit(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    if x.abs() <= 0.9 {
        x
    } else {
        x.signum() * (0.9 + 0.1 * ((x.abs() - 0.9) * 5.0).tanh())
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ClickRipple {
    pub pos: Point,
    pub age_ms: f32,
    pub button: u8, // 0=left, 1=right, 2=middle
}

#[derive(Clone, Debug, Default)]
pub struct MouseOverlayState {
    pub pos: Option<Point>,
    pub left_down: bool,
    pub right_down: bool,
    pub middle_down: bool,
    pub ctrl_held: bool,
    pub ripples: Vec<ClickRipple>,
}

impl MouseOverlayState {
    pub fn tick(&mut self, dt_ms: f32) {
        for r in &mut self.ripples {
            r.age_ms += dt_ms;
        }
        self.ripples.retain(|r| r.age_ms < 360.0);
    }

    pub fn push_click(&mut self, pos: Point, button: u8) {
        self.pos = Some(pos);
        self.ripples.push(ClickRipple { pos, age_ms: 0.0, button });
    }
}

/// Ghép lớp chú thích (bao gồm làm mờ che mật khẩu/SĐT thật) và hiệu ứng chuột trực tiếp lên khung hình video.
#[allow(clippy::too_many_arguments)]
pub fn composite_frame(
    frame: &mut Pixmap,
    annotations: &[Annotation],
    draft: Option<&Annotation>,
    typing: Option<&Annotation>,
    caret: Option<(usize, usize)>,
    effects: &CursorEffects,
    mouse: &MouseOverlayState,
    fonts: &Fonts,
    scale: f32,
) {
    let bounds = Area { left: 0.0, top: 0.0, right: frame.width() as f32, bottom: frame.height() as f32 };
    for a in annotations.iter().chain(draft) {
        render::annotation_full(frame, fonts, a, None, None, bounds);
    }
    if let Some(t) = typing {
        render::annotation_full(frame, fonts, t, caret, None, bounds);
    }

    // 1. Vòng sáng làm nổi con trỏ.
    if effects.highlight
        && let Some(pos) = mouse.pos
        && bounds.contains(pos)
    {
        fill(frame, circle(pos, 22.0 * scale), color(253, 216, 53, 88));
        stroke(frame, circle(pos, 22.0 * scale), 1.5 * scale, color(253, 216, 53, 180));
    }

    // 2. Vòng lan toả khi nhấp chuột.
    if effects.click_ring {
        for r in &mouse.ripples {
            let t = (r.age_ms / 360.0).clamp(0.0, 1.0);
            let rad = (8.0 + t * 28.0) * scale;
            let alpha = ((1.0 - t) * 230.0) as u8;
            let rgb = match r.button {
                1 => (37, 99, 235),
                2 => (234, 179, 8),
                _ => (229, 57, 53),
            };
            stroke(frame, circle(r.pos, rad), 2.8 * scale, color_rgb(rgb, alpha));
        }
    }

    // 3. Kính lúp 2× khi bật và giữ Ctrl.
    if effects.magnifier
        && mouse.ctrl_held
        && let Some(pos) = mouse.pos
        && bounds.contains(pos)
    {
        draw_video_magnifier(frame, pos, scale);
    }

    // 4. Hình con chuột nhỏ đi theo con trỏ (trái đỏ, phải xanh dương, giữa vàng).
    if effects.mouse_hud
        && let Some(pos) = mouse.pos
        && bounds.contains(pos)
    {
        draw_mouse_hud(frame, pos, mouse, scale);
    }

    // 5. Con trỏ to (mũi tên hoặc bàn tay chỉ) có viền tương phản rõ.
    if effects.big_cursor
        && let Some(pos) = mouse.pos
        && bounds.contains(pos)
    {
        let rgb = BIG_CURSOR_COLORS[effects.big_cursor_color.min(5) as usize];
        draw_big_cursor(frame, pos, rgb, effects.big_cursor_hand, scale);
    }
}

fn draw_big_cursor(frame: &mut Pixmap, pos: Point, fill_rgb: Rgb, hand: bool, s: f32) {
    let outline_rgb = render::contrast(fill_rgb);
    let outline = color_rgb(outline_rgb, 255);
    let fill_c = color_rgb(fill_rgb, 255);
    if hand {
        let pts: Vec<Point> = [
            (0.0, 0.0), (4.0, 0.0), (4.0, 12.0),
            (9.0, 10.0), (14.0, 12.0), (18.0, 14.0),
            (18.0, 26.0), (12.0, 32.0), (3.0, 32.0),
            (-3.0, 24.0), (-6.0, 17.0), (-1.0, 14.0),
        ]
        .iter()
        .map(|(dx, dy)| Point { x: pos.x + dx * s * 1.1, y: pos.y + dy * s * 1.1 })
        .collect();
        fill(frame, polyline(&pts, true), fill_c);
        stroke(frame, polyline(&pts, true), 2.2 * s, outline);
    } else {
        let pts: Vec<Point> = [
            (0.0, 0.0),
            (0.0, 28.0),
            (7.5, 21.5),
            (13.0, 32.5),
            (17.5, 30.2),
            (12.2, 19.5),
            (21.5, 19.0),
        ]
        .iter()
        .map(|(dx, dy)| Point { x: pos.x + dx * s * 1.25, y: pos.y + dy * s * 1.25 })
        .collect();
        fill(frame, polyline(&pts, true), fill_c);
        stroke(frame, polyline(&pts, true), 2.2 * s, outline);
    }
}

fn draw_mouse_hud(frame: &mut Pixmap, pos: Point, mouse: &MouseOverlayState, s: f32) {
    let w = 18.0 * s;
    let h = 26.0 * s;
    let x = (pos.x + 24.0 * s).min(frame.width() as f32 - w - 4.0 * s);
    let y = (pos.y + 18.0 * s).min(frame.height() as f32 - h - 4.0 * s);
    let body = Area { left: x, top: y, right: x + w, bottom: y + h };
    fill(frame, rounded(body, 8.0 * s), color(28, 28, 34, 225));
    let left_c = if mouse.left_down { color(229, 57, 53, 255) } else { color(72, 74, 88, 255) };
    let right_c = if mouse.right_down { color(37, 99, 235, 255) } else { color(72, 74, 88, 255) };
    let mid_c = if mouse.middle_down { color(250, 204, 21, 255) } else { color(120, 122, 138, 255) };
    fill_area(frame, Area { left: x + 2.0 * s, top: y + 2.0 * s, right: x + w / 2.0 - 0.5 * s, bottom: y + 12.0 * s }, left_c);
    fill_area(frame, Area { left: x + w / 2.0 + 0.5 * s, top: y + 2.0 * s, right: x + w - 2.0 * s, bottom: y + 12.0 * s }, right_c);
    fill_area(frame, Area { left: x + w / 2.0 - 1.8 * s, top: y + 4.0 * s, right: x + w / 2.0 + 1.8 * s, bottom: y + 11.0 * s }, mid_c);
    stroke(frame, rounded(body, 8.0 * s), 1.4 * s, color(230, 232, 240, 255));
}

fn draw_video_magnifier(frame: &mut Pixmap, pos: Point, s: f32) {
    let radius = (44.0 * s).round() as i32;
    let cx = pos.x.round() as i32;
    let cy = pos.y.round() as i32;
    let w = frame.width() as i32;
    let h = frame.height() as i32;
    if w <= 0 || h <= 0 || radius <= 0 {
        return;
    }
    let half = radius / 2 + 1;
    let sx0 = (cx - half).clamp(0, w - 1);
    let sy0 = (cy - half).clamp(0, h - 1);
    let sx1 = (cx + half).clamp(0, w - 1);
    let sy1 = (cy + half).clamp(0, h - 1);
    let sw = (sx1 - sx0 + 1) as usize;
    let sh = (sy1 - sy0 + 1) as usize;
    let mut snap = vec![0u8; sw * sh * 4];
    let src_stride = w as usize * 4;
    let dst_stride = sw * 4;
    let data = frame.data();
    for sy in 0..sh {
        let so = (sy0 as usize + sy) * src_stride + sx0 as usize * 4;
        let do_ = sy * dst_stride;
        snap[do_..do_ + dst_stride].copy_from_slice(&data[so..so + dst_stride]);
    }
    let dst = frame.data_mut();
    let r2 = radius * radius;
    for dy in -radius..=radius {
        let ty = cy + dy;
        if ty < 0 || ty >= h {
            continue;
        }
        let sy = (cy + dy / 2).clamp(sy0, sy1) - sy0;
        for dx in -radius..=radius {
            if dx * dx + dy * dy > r2 {
                continue;
            }
            let tx = cx + dx;
            if tx < 0 || tx >= w {
                continue;
            }
            let sx = (cx + dx / 2).clamp(sx0, sx1) - sx0;
            let si = (sy as usize * sw + sx as usize) * 4;
            let di = ((ty * w + tx) * 4) as usize;
            dst[di..di + 4].copy_from_slice(&snap[si..si + 4]);
        }
    }
    stroke(frame, circle(pos, radius as f32), 2.5 * s, color(255, 255, 255, 255));
    stroke(frame, circle(pos, radius as f32 + 1.5 * s), 1.2 * s, color(20, 20, 26, 220));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordState {
    Recording,
    Paused,
}

/// Các kiểu chú thích được hỗ trợ khi vẽ trực tiếp lúc quay video (bỏ kiểu kèm hộp chữ).
pub fn live_tool_styles(tool: Tool) -> &'static [&'static str] {
    match tool {
        Tool::Arrow => &tool.styles()[..4],
        Tool::Rectangle => &tool.styles()[..3],
        _ => tool.styles(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordHit {
    PauseResume,
    Stop,
    CursorToggle,
    Tool(Tool),
    Undo,
    ClearAll,
    SystemAudio,
    Mic,
    EffectHighlight,
    EffectBigCursor,
    EffectClickRing,
    EffectMouseHud,
    EffectClickSound,
    EffectMagnifier,
    BigCursorColor(u8),
    BigCursorHand,
    Color(usize),
    Width(usize),
    Style,
}

pub struct RecordToolbarLayout {
    pub width: f32,
    pub height: f32,
    pub buttons: Vec<(RecordHit, Area)>,
    pub dividers: Vec<Area>,
    pub timer_area: Area,
    pub sys_vu_area: Area,
    pub mic_vu_area: Area,
}

pub struct RecordToolbarState {
    pub state: RecordState,
    pub elapsed_ms: u64,
    pub active_tool: Option<Tool>,
    pub effects_open: bool,
    pub effects: CursorEffects,
    pub sys_audio_on: bool,
    pub sys_audio_ok: bool,
    pub sys_vu: f32,
    pub mic_on: bool,
    pub mic_ok: bool,
    pub mic_vu: f32,
    pub can_undo: bool,
    pub color: Rgb,
    pub width_level: usize,
    pub style: usize,
    pub palette: Vec<Rgb>,
    pub accent: Rgb,
    pub dark: bool,
    pub hover: Option<RecordHit>,
}

impl RecordToolbarState {
    pub fn timer_label(&self) -> String {
        let secs = self.elapsed_ms / 1000;
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }

    pub fn layout(&self, scale: f32) -> RecordToolbarLayout {
        let cell = 28.0 * scale;
        let pad = 6.0 * scale;
        let gap = 4.0 * scale;
        let div = 8.0 * scale;
        let timer_w = 54.0 * scale;

        let mut buttons = Vec::new();
        let mut dividers = Vec::new();
        let mut x = pad;
        let y0 = pad;
        let make = |x: f32, y: f32, w: f32| Area { left: x, top: y, right: x + w, bottom: y + cell };
        let mdiv = |x: f32, y: f32| Area { left: x, top: y + 4.0 * scale, right: x + scale, bottom: y + cell - 4.0 * scale };

        buttons.push((RecordHit::PauseResume, make(x, y0, cell)));
        x += cell;
        let timer_area = make(x, y0, timer_w);
        x += timer_w;
        buttons.push((RecordHit::Stop, make(x, y0, cell)));
        x += cell;
        dividers.push(mdiv(x + 3.5 * scale, y0));
        x += div;

        buttons.push((RecordHit::CursorToggle, make(x, y0, cell)));
        x += cell;
        for tool in Tool::ALL {
            buttons.push((RecordHit::Tool(tool), make(x, y0, cell)));
            x += cell;
        }
        buttons.push((RecordHit::Undo, make(x, y0, cell)));
        x += cell;
        buttons.push((RecordHit::ClearAll, make(x, y0, cell)));
        x += cell;
        dividers.push(mdiv(x + 3.5 * scale, y0));
        x += div;

        let sys_btn = make(x, y0, 32.0 * scale);
        buttons.push((RecordHit::SystemAudio, sys_btn));
        let sys_vu_area = Area { left: sys_btn.left + 4.0 * scale, top: sys_btn.bottom - 3.0 * scale, right: sys_btn.right - 4.0 * scale, bottom: sys_btn.bottom - 1.0 * scale };
        x += 32.0 * scale;
        let mic_btn = make(x, y0, 32.0 * scale);
        buttons.push((RecordHit::Mic, mic_btn));
        let mic_vu_area = Area { left: mic_btn.left + 4.0 * scale, top: mic_btn.bottom - 3.0 * scale, right: mic_btn.right - 4.0 * scale, bottom: mic_btn.bottom - 1.0 * scale };
        x += 32.0 * scale;

        let row1_w = x + pad;
        let show_effects_row = self.effects_open;
        let show_draw_row = !show_effects_row && self.active_tool.is_some();
        let mut row2_w = 0.0f32;
        let y1 = y0 + cell + gap;

        if show_effects_row {
            let mut rx = pad;
            for hit in [
                RecordHit::EffectHighlight,
                RecordHit::EffectBigCursor,
                RecordHit::EffectClickRing,
                RecordHit::EffectMouseHud,
                RecordHit::EffectClickSound,
                RecordHit::EffectMagnifier,
            ] {
                buttons.push((hit, make(rx, y1, 34.0 * scale)));
                rx += 34.0 * scale;
            }
            if self.effects.big_cursor {
                dividers.push(mdiv(rx + 3.5 * scale, y1));
                rx += div;
                for i in 0..6u8 {
                    buttons.push((RecordHit::BigCursorColor(i), make(rx, y1, 22.0 * scale)));
                    rx += 22.0 * scale;
                }
                buttons.push((RecordHit::BigCursorHand, make(rx, y1, 56.0 * scale)));
                rx += 56.0 * scale;
            }
            row2_w = rx + pad;
        } else if show_draw_row {
            let tool = self.active_tool.unwrap();
            let hide_colors = tool == Tool::Pixelate && self.style == 0;
            let mut rx = pad;
            if !hide_colors {
                for i in 0..self.palette.len() {
                    buttons.push((RecordHit::Color(i), make(rx, y1, 24.0 * scale)));
                    rx += 24.0 * scale;
                }
                dividers.push(mdiv(rx + 3.5 * scale, y1));
                rx += div;
            }
            for i in 0..3 {
                buttons.push((RecordHit::Width(i), make(rx, y1, cell)));
                rx += cell;
            }
            if live_tool_styles(tool).len() > 1 {
                dividers.push(mdiv(rx + 3.5 * scale, y1));
                rx += div;
                buttons.push((RecordHit::Style, make(rx, y1, 94.0 * scale)));
                rx += 94.0 * scale;
            }
            row2_w = rx + pad;
        }

        let width = row1_w.max(row2_w);
        let height = if show_effects_row || show_draw_row {
            y1 + cell + pad
        } else {
            y0 + cell + pad
        };
        RecordToolbarLayout { width, height, buttons, dividers, timer_area, sys_vu_area, mic_vu_area }
    }

    pub fn hit_at(&self, scale: f32, p: Point) -> Option<RecordHit> {
        self.layout(scale).buttons.into_iter().find(|(_, a)| a.contains(p)).map(|(h, _)| h)
    }

    pub fn render(&self, target: &mut Pixmap, fonts: &Fonts, scale: f32) {
        let lay = self.layout(scale);
        let (bg, border, text_rgb, hover_rgb, div_c) = if self.dark {
            let bg = paint::mix((26, 27, 34), self.accent, 0.065);
            let bd = paint::mix((64, 66, 82), self.accent, 0.12);
            let tx = paint::mix((240, 241, 246), self.accent, 0.03);
            let hv = paint::mix(bg, (255, 255, 255), 0.08);
            let dv = paint::mix((54, 56, 70), self.accent, 0.10);
            (bg, color_rgb(bd, 255), tx, hv, color_rgb(dv, 255))
        } else {
            let bg = paint::mix((246, 247, 251), self.accent, 0.04);
            let bd = paint::mix((206, 210, 222), self.accent, 0.10);
            let tx = paint::mix((22, 23, 30), self.accent, 0.04);
            let hv = paint::mix(bg, (0, 0, 0), 0.05);
            let dv = paint::mix((216, 220, 230), self.accent, 0.09);
            (bg, color_rgb(bd, 255), tx, hv, color_rgb(dv, 255))
        };
        let panel = Area { left: 0.0, top: 0.0, right: lay.width, bottom: lay.height };
        fill(target, rounded(panel, 8.0 * scale), color_rgb(bg, 250));
        stroke(target, rounded(panel, 8.0 * scale), scale, border);
        for d in &lay.dividers {
            fill_area(target, *d, div_c);
        }

        let active_bg = paint::mix(bg, self.accent, if self.dark { 0.28 } else { 0.14 });
        let accent_text = paint::text_on_bg(self.accent, active_bg, self.dark, 5.2);

        // Đồng hồ đếm thời gian.
        let tstr = self.timer_label();
        let tsz = 13.0 * scale;
        let tx = lay.timer_area.left + (lay.timer_area.width() - paint::text_width(&fonts.bold, tsz, &tstr)) / 2.0;
        let ty = lay.timer_area.top + (lay.timer_area.height() - paint::line_height(&fonts.bold, tsz)) / 2.0;
        let dot_c = if self.state == RecordState::Paused { (234, 179, 8) } else { (229, 57, 53) };
        paint::text(target, &fonts.bold, tsz, tx, ty, &tstr, if self.state == RecordState::Paused { dot_c } else { text_rgb });

        for (hit, area) in &lay.buttons {
            let pill = area.expanded(-2.0 * scale);
            let hovered = self.hover == Some(*hit);
            let active = match *hit {
                RecordHit::CursorToggle => self.active_tool.is_none() || self.effects_open,
                RecordHit::Tool(t) => self.active_tool == Some(t),
                RecordHit::SystemAudio => self.sys_audio_on,
                RecordHit::Mic => self.mic_on,
                RecordHit::EffectHighlight => self.effects.highlight,
                RecordHit::EffectBigCursor => self.effects.big_cursor,
                RecordHit::EffectClickRing => self.effects.click_ring,
                RecordHit::EffectMouseHud => self.effects.mouse_hud,
                RecordHit::EffectClickSound => self.effects.click_sound,
                RecordHit::EffectMagnifier => self.effects.magnifier,
                RecordHit::BigCursorHand => self.effects.big_cursor_hand,
                RecordHit::Width(i) => self.width_level == i,
                _ => false,
            };
            if !matches!(hit, RecordHit::Color(_) | RecordHit::BigCursorColor(_)) {
                if active {
                    fill(target, rounded(pill, 5.0 * scale), color_rgb(active_bg, 255));
                    stroke(target, rounded(pill, 5.0 * scale), scale, color_rgb(accent_text, 210));
                } else if hovered {
                    fill(target, rounded(pill, 5.0 * scale), color_rgb(hover_rgb, 255));
                }
            }
            let cx = (area.left + area.right) / 2.0;
            let cy = (area.top + area.bottom) / 2.0;
            let ink_rgb = if active { accent_text } else { text_rgb };
            let ink = color_rgb(ink_rgb, 255);
            match *hit {
                RecordHit::PauseResume => {
                    if self.state == RecordState::Paused {
                        let tri = [
                            Point { x: cx - 4.0 * scale, y: cy - 6.0 * scale },
                            Point { x: cx + 6.0 * scale, y: cy },
                            Point { x: cx - 4.0 * scale, y: cy + 6.0 * scale },
                        ];
                        fill(target, polyline(&tri, true), color(234, 179, 8, 255));
                    } else {
                        fill_area(target, Area { left: cx - 5.0 * scale, top: cy - 6.0 * scale, right: cx - 1.5 * scale, bottom: cy + 6.0 * scale }, ink);
                        fill_area(target, Area { left: cx + 1.5 * scale, top: cy - 6.0 * scale, right: cx + 5.0 * scale, bottom: cy + 6.0 * scale }, ink);
                    }
                }
                RecordHit::Stop => {
                    fill(target, rounded(Area { left: cx - 5.5 * scale, top: cy - 5.5 * scale, right: cx + 5.5 * scale, bottom: cy + 5.5 * scale }, 2.0 * scale), color(229, 57, 53, 255));
                }
                RecordHit::CursorToggle => {
                    let pts = [
                        Point { x: cx - 4.0 * scale, y: cy - 7.0 * scale },
                        Point { x: cx - 4.0 * scale, y: cy + 6.0 * scale },
                        Point { x: cx - 0.5 * scale, y: cy + 2.8 * scale },
                        Point { x: cx + 2.5 * scale, y: cy + 7.5 * scale },
                        Point { x: cx + 4.8 * scale, y: cy + 6.0 * scale },
                        Point { x: cx + 1.8 * scale, y: cy + 1.5 * scale },
                        Point { x: cx + 6.0 * scale, y: cy + 1.2 * scale },
                    ];
                    fill(target, polyline(&pts, true), ink);
                }
                RecordHit::Tool(tool) => {
                    render::draw_tool_icon(target, fonts, tool, *area, scale, ink, ink_rgb, if active { active_bg } else { bg });
                }
                RecordHit::Undo => {
                    let c = if self.can_undo { ink } else { color(130, 134, 150, 255) };
                    stroke(target, polyline(&[Point { x: cx - 4.0 * scale, y: cy - 2.0 * scale }, Point { x: cx + 5.0 * scale, y: cy - 2.0 * scale }, Point { x: cx + 5.0 * scale, y: cy + 5.0 * scale }], false), 1.8 * scale, c);
                    fill(target, polyline(&[Point { x: cx - 7.0 * scale, y: cy - 2.0 * scale }, Point { x: cx - 2.0 * scale, y: cy - 6.0 * scale }, Point { x: cx - 2.0 * scale, y: cy + 2.0 * scale }], true), c);
                }
                RecordHit::ClearAll => {
                    let red = color(220, 38, 38, 255);
                    stroke(target, polyline(&[Point { x: cx - 5.0 * scale, y: cy - 5.0 * scale }, Point { x: cx + 5.0 * scale, y: cy + 5.0 * scale }], false), 2.0 * scale, red);
                    stroke(target, polyline(&[Point { x: cx + 5.0 * scale, y: cy - 5.0 * scale }, Point { x: cx - 5.0 * scale, y: cy + 5.0 * scale }], false), 2.0 * scale, red);
                }
                RecordHit::SystemAudio => {
                    let lbl = "Loa";
                    let fsz = 10.5 * scale;
                    let lw = paint::text_width(&fonts.bold, fsz, lbl);
                    paint::text(target, &fonts.bold, fsz, cx - lw / 2.0, cy - paint::line_height(&fonts.bold, fsz) / 2.0 - 1.5 * scale, lbl, ink_rgb);
                    if self.sys_audio_on && !self.sys_audio_ok {
                        fill(target, circle(Point { x: area.right - 5.0 * scale, y: area.top + 5.0 * scale }, 2.8 * scale), color(234, 179, 8, 255));
                    }
                }
                RecordHit::Mic => {
                    let lbl = "Mic";
                    let fsz = 10.5 * scale;
                    let lw = paint::text_width(&fonts.bold, fsz, lbl);
                    paint::text(target, &fonts.bold, fsz, cx - lw / 2.0, cy - paint::line_height(&fonts.bold, fsz) / 2.0 - 1.5 * scale, lbl, ink_rgb);
                    if self.mic_on && !self.mic_ok {
                        fill(target, circle(Point { x: area.right - 5.0 * scale, y: area.top + 5.0 * scale }, 2.8 * scale), color(234, 179, 8, 255));
                    }
                }
                RecordHit::EffectHighlight => draw_mini_label(target, fonts, area, "Sáng", ink_rgb, scale),
                RecordHit::EffectBigCursor => draw_mini_label(target, fonts, area, "To", ink_rgb, scale),
                RecordHit::EffectClickRing => draw_mini_label(target, fonts, area, "Vòng", ink_rgb, scale),
                RecordHit::EffectMouseHud => draw_mini_label(target, fonts, area, "Nút", ink_rgb, scale),
                RecordHit::EffectClickSound => draw_mini_label(target, fonts, area, "Tiếng", ink_rgb, scale),
                RecordHit::EffectMagnifier => draw_mini_label(target, fonts, area, "Lúp", ink_rgb, scale),
                RecordHit::BigCursorHand => draw_mini_label(target, fonts, area, if self.effects.big_cursor_hand { "Bàn tay" } else { "Mũi tên" }, ink_rgb, scale),
                RecordHit::BigCursorColor(i) => {
                    let c = BIG_CURSOR_COLORS[i.min(5) as usize];
                    if self.effects.big_cursor_color == i {
                        stroke(target, circle(Point { x: cx, y: cy }, 8.5 * scale), 1.8 * scale, color_rgb(accent_text, 255));
                    }
                    fill(target, circle(Point { x: cx, y: cy }, 6.0 * scale), color_rgb(c, 255));
                    stroke(target, circle(Point { x: cx, y: cy }, 6.0 * scale), scale, color(120, 120, 130, 200));
                }
                RecordHit::Color(i) => {
                    let c = self.palette.get(i).copied().unwrap_or(DEFAULT_PALETTE[0]);
                    if self.color == c {
                        stroke(target, circle(Point { x: cx, y: cy }, 9.5 * scale), 1.8 * scale, color_rgb(accent_text, 255));
                    }
                    fill(target, circle(Point { x: cx, y: cy }, 6.8 * scale), color_rgb(c, 255));
                }
                RecordHit::Width(i) => {
                    stroke(target, polyline(&[Point { x: cx - 6.0 * scale, y: cy }, Point { x: cx + 6.0 * scale, y: cy }], false), [1.5, 3.0, 5.0][i.min(2)] * scale, ink);
                }
                RecordHit::Style => {
                    let name = self.active_tool.and_then(|t| live_tool_styles(t).get(self.style).copied()).unwrap_or("Kiểu");
                    draw_mini_label(target, fonts, area, name, ink_rgb, scale);
                }
            }
        }

        // Vạch VU dưới nút Loa & Mic.
        draw_vu(target, lay.sys_vu_area, self.sys_audio_on, self.sys_vu);
        draw_vu(target, lay.mic_vu_area, self.mic_on, self.mic_vu);
    }
}

fn draw_mini_label(target: &mut Pixmap, fonts: &Fonts, area: &Area, text: &str, rgb: Rgb, s: f32) {
    let fsz = 10.5 * s;
    let w = paint::text_width(&fonts.bold, fsz, text);
    let x = area.left + (area.width() - w) / 2.0;
    let y = area.top + (area.height() - paint::line_height(&fonts.bold, fsz)) / 2.0;
    paint::text(target, &fonts.bold, fsz, x, y, text, rgb);
}

fn draw_vu(target: &mut Pixmap, area: Area, on: bool, vu: f32) {
    fill_area(target, area, color(72, 74, 88, 120));
    if on && vu > 0.01 {
        let w = area.width() * vu.clamp(0.0, 1.0);
        let c = if vu > 0.85 { color(229, 57, 53, 255) } else { color(34, 197, 94, 255) };
        fill_area(target, Area { right: area.left + w, ..area }, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{Look, Shape};

    #[test]
    fn bgra_to_nv12_converts_colors_accurately() {
        let (w, h) = (4usize, 4usize);
        // Ảnh toàn màu trắng BGRA (255,255,255,255) -> Y=235, U=128, V=128.
        let white = vec![255u8; w * h * 4];
        let mut out = vec![0u8; w * h * 3 / 2];
        bgra_to_nv12(&white, w, h, &mut out);
        assert!(out[..w * h].iter().all(|&y| y == 235));
        assert!(out[w * h..].iter().all(|&uv| uv == 128));

        // Ảnh toàn màu đen -> Y=16, U=128, V=128.
        let mut black = vec![0u8; w * h * 4];
        for px in black.chunks_exact_mut(4) {
            px[3] = 255;
        }
        bgra_to_nv12(&black, w, h, &mut out);
        assert!(out[..w * h].iter().all(|&y| y == 16));
        assert!(out[w * h..].iter().all(|&uv| uv == 128));

        // Ảnh đỏ thuần (B=0, G=0, R=255) -> V > 200, U < 110.
        let mut red = vec![0u8; w * h * 4];
        for px in red.chunks_exact_mut(4) {
            px[2] = 255;
            px[3] = 255;
        }
        bgra_to_nv12(&red, w, h, &mut out);
        let u = out[w * h];
        let v = out[w * h + 1];
        assert!(v > 200 && u < 110, "u={u} v={v}");
    }

    #[test]
    fn audio_mixer_blends_clamps_and_generates_click_impulse() {
        let mut mixer = AudioMixer::new(true, true, true);
        let sys = vec![0.8f32; 480 * 2];
        let mic = vec![0.8f32; 480 * 2];
        let mut pcm = Vec::new();
        mixer.mix_into(&sys, &mic, &mut pcm);
        assert_eq!(pcm.len(), 480 * 2);
        // Soft limiter không để tràn i16.
        assert!(pcm.iter().all(|&s| s > 25_000));
        assert!(mixer.system_vu >= 0.7 && mixer.mic_vu >= 0.7);

        mixer.trigger_click();
        mixer.mix_into(&[], &[], &mut pcm);
        assert!(!pcm.is_empty());
        assert!(pcm.iter().any(|&s| s.abs() > 1000));
    }

    #[test]
    fn record_toolbar_buttons_do_not_overlap_and_hit_test_matches() {
        let tb = RecordToolbarState {
            state: RecordState::Recording,
            elapsed_ms: 65_000,
            active_tool: None,
            effects_open: true,
            effects: CursorEffects { big_cursor: true, ..CursorEffects::default() },
            sys_audio_on: true,
            sys_audio_ok: true,
            sys_vu: 0.4,
            mic_on: true,
            mic_ok: false,
            mic_vu: 0.0,
            can_undo: true,
            color: DEFAULT_PALETTE[0],
            width_level: 1,
            style: 0,
            palette: DEFAULT_PALETTE.to_vec(),
            accent: DEFAULT_PALETTE[0],
            dark: true,
            hover: None,
        };
        assert_eq!(tb.timer_label(), "01:05");
        let lay = tb.layout(1.0);
        for (i, (ha, a)) in lay.buttons.iter().enumerate() {
            assert!(a.left >= 0.0 && a.top >= 0.0 && a.right <= lay.width && a.bottom <= lay.height);
            let center = Point { x: (a.left + a.right) / 2.0, y: (a.top + a.bottom) / 2.0 };
            assert_eq!(tb.hit_at(1.0, center), Some(*ha));
            for (_, b) in &lay.buttons[i + 1..] {
                assert!(!a.intersects(*b), "{ha:?} overlaps another button");
            }
        }
    }

    #[test]
    fn composite_frame_applies_blur_and_mouse_effects() {
        let regular = ab_glyph::FontVec::try_from_vec(
            std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf").unwrap(),
        )
        .unwrap();
        let bold = ab_glyph::FontVec::try_from_vec(
            std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf").unwrap(),
        )
        .unwrap();
        let fonts = Fonts { regular, bold, text: None };
        let mut frame = Pixmap::new(200, 150).unwrap();
        frame.fill(color(240, 240, 240, 255));
        let orig = frame.data().to_vec();
        let blur = Annotation::new(
            Shape::Pixelate(Point { x: 20.0, y: 20.0 }, Point { x: 80.0, y: 60.0 }),
            Look { color: (0, 0, 0), level: 1, line: 2.0, text_size: 16.0, style: 1 },
            1.0,
        );
        let fx = CursorEffects { highlight: true, click_ring: true, big_cursor: true, mouse_hud: true, magnifier: true, ..CursorEffects::default() };
        let mut mouse = MouseOverlayState { ctrl_held: true, ..MouseOverlayState::default() };
        mouse.push_click(Point { x: 120.0, y: 80.0 }, 0);
        composite_frame(&mut frame, &[blur], None, None, None, &fx, &mouse, &fonts, 1.0);
        // Vùng che đặc phải bị đổi thành màu đen trước khi mã hoá.
        let px = frame.pixel(40, 40).unwrap();
        assert_eq!((px.red(), px.green(), px.blue()), (0, 0, 0));
        assert_ne!(frame.data(), orig.as_slice());
        // Kính lúp sát mép không panic.
        mouse.pos = Some(Point { x: 0.0, y: 0.0 });
        composite_frame(&mut frame, &[], None, None, None, &fx, &mouse, &fonts, 1.0);
        mouse.pos = Some(Point { x: 199.0, y: 149.0 });
        composite_frame(&mut frame, &[], None, None, None, &fx, &mouse, &fonts, 1.0);
        assert!(!live_tool_styles(Tool::Arrow).contains(&"Kèm chữ"));
        assert!(live_tool_styles(Tool::Arrow).contains(&"Kích thước"));
        assert!(!live_tool_styles(Tool::Rectangle).contains(&"Kèm chữ"));
    }
}
