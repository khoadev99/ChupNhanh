//! Thẻ thông báo (toast) kiểu Windows Snip & Sketch: ảnh/video xem trước, tên tệp,
//! dung lượng và hai nút hành động nhanh. Độc lập hệ điều hành để kiểm thử và render preview.

use std::path::PathBuf;

use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::editor::{Area, Point};
use crate::library;
use crate::paint::{self, Fonts, circle, color, color_rgb, fill, fill_area, polyline, stroke};
use crate::render::{contrast, rounded};
use crate::settings::Rgb;

pub const CARD_WIDTH: f32 = 344.0;
pub const CARD_HEIGHT: f32 = 258.0;
pub const SHADOW_PAD: f32 = 12.0;
pub const OUTER_WIDTH: f32 = CARD_WIDTH + SHADOW_PAD * 2.0;
pub const OUTER_HEIGHT: f32 = CARD_HEIGHT + SHADOW_PAD * 2.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToastKind {
    ImageCopied {
        width: u32,
        height: u32,
        saved_path: Option<PathBuf>,
        size: Option<u64>,
    },
    ImageSaved {
        width: u32,
        height: u32,
        path: PathBuf,
        size: u64,
    },
    VideoSaved {
        width: u32,
        height: u32,
        duration_ms: u64,
        path: PathBuf,
        size: u64,
    },
}

impl ToastKind {
    pub fn saved_path(&self) -> Option<&PathBuf> {
        match self {
            ToastKind::ImageCopied { saved_path, .. } => saved_path.as_ref(),
            ToastKind::ImageSaved { path, .. } | ToastKind::VideoSaved { path, .. } => Some(path),
        }
    }

    pub fn is_video(&self) -> bool {
        matches!(self, ToastKind::VideoSaved { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastHit {
    Body,
    Primary,
    Secondary,
    Close,
}

pub struct ToastLayout {
    pub card: Area,
    pub preview: Area,
    pub close: Area,
    pub primary: Area,
    pub secondary: Area,
}

pub struct ToastModel {
    pub kind: ToastKind,
    pub thumb: Option<Pixmap>,
    pub dark: bool,
    pub accent: Rgb,
    pub hover: Option<ToastHit>,
}

impl ToastModel {
    pub fn layout(&self, scale: f32) -> ToastLayout {
        let pad = SHADOW_PAD * scale;
        let card = Area {
            left: pad,
            top: pad,
            right: pad + CARD_WIDTH * scale,
            bottom: pad + CARD_HEIGHT * scale,
        };
        let inner_x = card.left + 12.0 * scale;
        let inner_w = CARD_WIDTH * scale - 24.0 * scale;
        let close = Area {
            left: card.right - 34.0 * scale,
            top: card.top + 8.0 * scale,
            right: card.right - 10.0 * scale,
            bottom: card.top + 32.0 * scale,
        };
        let preview = Area {
            left: inner_x,
            top: card.top + 40.0 * scale,
            right: inner_x + inner_w,
            bottom: card.top + 166.0 * scale,
        };
        let btn_y = card.bottom - 44.0 * scale;
        let gap = 8.0 * scale;
        let btn_w = (inner_w - gap) * 0.5;
        let primary = Area {
            left: inner_x,
            top: btn_y,
            right: inner_x + btn_w,
            bottom: btn_y + 32.0 * scale,
        };
        let secondary = Area {
            left: primary.right + gap,
            top: btn_y,
            right: inner_x + inner_w,
            bottom: btn_y + 32.0 * scale,
        };
        ToastLayout { card, preview, close, primary, secondary }
    }

    pub fn hit_at(&self, scale: f32, p: Point) -> Option<ToastHit> {
        let l = self.layout(scale);
        if l.close.contains(p) {
            Some(ToastHit::Close)
        } else if l.primary.contains(p) {
            Some(ToastHit::Primary)
        } else if l.secondary.contains(p) {
            Some(ToastHit::Secondary)
        } else if l.card.contains(p) {
            Some(ToastHit::Body)
        } else {
            None
        }
    }

    pub fn render(&self, target: &mut Pixmap, fonts: &Fonts, scale: f32) {
        target.fill(tiny_skia::Color::TRANSPARENT);
        let l = self.layout(scale);
        let accent = self.accent;
        let accent_fg = contrast(accent);

        let (surface, preview_bg, border, text_rgb, muted_rgb, ctrl, ctrl_hover, ctrl_bd) = if self.dark {
            let surface = paint::mix((28, 29, 37), accent, 0.065);
            let preview_bg = paint::mix((20, 21, 28), accent, 0.07);
            let border = paint::mix((64, 66, 82), accent, 0.14);
            let text_rgb = paint::mix((240, 241, 246), accent, 0.03);
            let muted_rgb = paint::mix((164, 167, 182), accent, 0.04);
            let ctrl = paint::mix((42, 44, 55), accent, 0.085);
            let ctrl_hover = paint::mix(ctrl, (255, 255, 255), 0.09);
            let ctrl_bd = paint::mix((98, 102, 122), accent, 0.10);
            (surface, preview_bg, border, text_rgb, muted_rgb, ctrl, ctrl_hover, ctrl_bd)
        } else {
            let surface = paint::mix((248, 248, 251), accent, 0.035);
            let preview_bg = paint::mix((236, 238, 245), accent, 0.05);
            let border = paint::mix((206, 210, 222), accent, 0.12);
            let text_rgb = paint::mix((22, 23, 30), accent, 0.04);
            let muted_rgb = paint::mix((76, 79, 92), accent, 0.04);
            let ctrl = paint::mix((232, 234, 241), accent, 0.065);
            let ctrl_hover = paint::mix(ctrl, (0, 0, 0), 0.05);
            let ctrl_bd = paint::mix((178, 182, 198), accent, 0.10);
            (surface, preview_bg, border, text_rgb, muted_rgb, ctrl, ctrl_hover, ctrl_bd)
        };
        let primary_hover = if accent_fg == (255, 255, 255) {
            paint::mix(accent, (0, 0, 0), 0.12)
        } else {
            paint::mix(accent, (255, 255, 255), 0.14)
        };

        // Bóng đổ mềm hai lớp cho cửa sổ layered.
        let s1 = Area { top: l.card.top + 5.0 * scale, bottom: l.card.bottom + 5.0 * scale, ..l.card }.expanded(2.0 * scale);
        let s2 = Area { top: l.card.top + 2.0 * scale, bottom: l.card.bottom + 2.0 * scale, ..l.card };
        fill(target, rounded(s1, 14.0 * scale), color(0, 0, 0, if self.dark { 72 } else { 32 }));
        fill(target, rounded(s2, 12.0 * scale), color(0, 0, 0, if self.dark { 48 } else { 22 }));

        // Nền thẻ chính & viền.
        fill(target, rounded(l.card, 12.0 * scale), color_rgb(surface, 250));
        stroke(target, rounded(l.card, 12.0 * scale), scale, color_rgb(border, 255));

        // Biểu tượng ứng dụng nhỏ + tiêu đề header.
        let icon = Area {
            left: l.card.left + 12.0 * scale,
            top: l.card.top + 11.0 * scale,
            right: l.card.left + 30.0 * scale,
            bottom: l.card.top + 29.0 * scale,
        };
        fill(target, rounded(icon, 5.0 * scale), color_rgb(accent, 255));
        let fg_c = color_rgb(accent_fg, 255);
        for (ox, oy, dx, dy) in [
            (4.0, 4.0, 1.0, 1.0),
            (14.0, 4.0, -1.0, 1.0),
            (4.0, 14.0, 1.0, -1.0),
            (14.0, 14.0, -1.0, -1.0),
        ] {
            let ax = icon.left + ox * scale;
            let ay = icon.top + oy * scale;
            fill_area(target, Area::from_points(Point { x: ax, y: ay }, Point { x: ax + 4.0 * dx * scale, y: ay + 1.5 * dy * scale }), fg_c);
            fill_area(target, Area::from_points(Point { x: ax, y: ay }, Point { x: ax + 1.5 * dx * scale, y: ay + 4.0 * dy * scale }), fg_c);
        }
        let hsz = 14.0 * scale;
        let hy = l.card.top + 20.0 * scale - paint::line_height(&fonts.bold, hsz) * 0.5;
        paint::text(target, &fonts.bold, hsz, icon.right + 8.0 * scale, hy, "Chụp Nhanh", text_rgb);
        let name_w = paint::text_width(&fonts.bold, hsz, "Chụp Nhanh");
        let nsz = 13.0 * scale;
        let ny = l.card.top + 20.0 * scale - paint::line_height(&fonts.regular, nsz) * 0.5;
        paint::text(target, &fonts.regular, nsz, icon.right + 16.0 * scale + name_w, ny, "· Vừa xong", muted_rgb);

        // Nút đóng × góc trên phải.
        if self.hover == Some(ToastHit::Close) {
            fill(target, rounded(l.close, 6.0 * scale), color_rgb(ctrl_hover, 255));
        }
        let ccx = (l.close.left + l.close.right) * 0.5;
        let ccy = (l.close.top + l.close.bottom) * 0.5;
        let d = 4.5 * scale;
        stroke(target, polyline(&[Point { x: ccx - d, y: ccy - d }, Point { x: ccx + d, y: ccy + d }], false), 1.6 * scale, color_rgb(muted_rgb, 255));
        stroke(target, polyline(&[Point { x: ccx + d, y: ccy - d }, Point { x: ccx - d, y: ccy + d }], false), 1.6 * scale, color_rgb(muted_rgb, 255));

        // Khung xem trước ảnh / video.
        let p_w = l.preview.width().round().max(1.0) as u32;
        let p_h = l.preview.height().round().max(1.0) as u32;
        if let Some(mut pbox) = Pixmap::new(p_w, p_h) {
            pbox.fill(color_rgb(if self.kind.is_video() && self.thumb.is_none() { paint::mix((22, 24, 34), accent, 0.08) } else { preview_bg }, 255));
            if let Some(img) = &self.thumb {
                let pad = if self.kind.is_video() { 0.0 } else { 4.0 * scale };
                let rw = (p_w as f32 - pad * 2.0).max(1.0);
                let rh = (p_h as f32 - pad * 2.0).max(1.0);
                let ratio = (rw / img.width() as f32).min(rh / img.height() as f32);
                let dx = (p_w as f32 - img.width() as f32 * ratio) * 0.5;
                let dy = (p_h as f32 - img.height() as f32 * ratio) * 0.5;
                let paint_opt = PixmapPaint { quality: FilterQuality::Bilinear, ..PixmapPaint::default() };
                pbox.draw_pixmap(0, 0, img.as_ref(), &paint_opt, Transform::from_row(ratio, 0.0, 0.0, ratio, dx, dy), None);
            }
            if let ToastKind::VideoSaved { duration_ms, .. } = &self.kind {
                if self.thumb.is_some() {
                    fill_area(
                        &mut pbox,
                        Area { left: 0.0, top: 0.0, right: p_w as f32, bottom: p_h as f32 },
                        color(10, 12, 18, 95),
                    );
                }
                let cx = p_w as f32 * 0.5;
                let cy = p_h as f32 * 0.5;
                fill(&mut pbox, circle(Point { x: cx, y: cy }, 19.0 * scale), color_rgb(accent, 238));
                let tri = [
                    Point { x: cx - 5.0 * scale, y: cy - 8.0 * scale },
                    Point { x: cx + 8.5 * scale, y: cy },
                    Point { x: cx - 5.0 * scale, y: cy + 8.0 * scale },
                ];
                fill(&mut pbox, polyline(&tri, true), fg_c);
                let secs = duration_ms / 1000;
                let tag = format!("MP4 · {:02}:{:02}", secs / 60, secs % 60);
                let tsz = 11.5 * scale;
                let tw = paint::text_width(&fonts.bold, tsz, &tag) + 12.0 * scale;
                let th = 20.0 * scale;
                let badge = Area {
                    left: p_w as f32 - tw - 6.0 * scale,
                    top: p_h as f32 - th - 6.0 * scale,
                    right: p_w as f32 - 6.0 * scale,
                    bottom: p_h as f32 - 6.0 * scale,
                };
                fill(&mut pbox, rounded(badge, 5.0 * scale), color(14, 15, 22, 220));
                let ty = badge.top + (badge.height() - paint::line_height(&fonts.bold, tsz)) * 0.5;
                paint::text(&mut pbox, &fonts.bold, tsz, badge.left + 6.0 * scale, ty, &tag, (255, 255, 255));
            }
            round_corners(&mut pbox, 8.0 * scale);
            target.draw_pixmap(
                l.preview.left.round() as i32,
                l.preview.top.round() as i32,
                pbox.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }
        stroke(target, rounded(l.preview, 8.0 * scale), scale, color_rgb(border, 255));

        // Tiêu đề & phụ đề.
        let (title, subtitle, primary_label, secondary_label) = match &self.kind {
            ToastKind::ImageCopied { width, height, saved_path: Some(path), size } => {
                let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("ảnh");
                let sub = match size {
                    Some(sz) => format!("{fname} · {width}×{height} · {}", library::format_size(*sz)),
                    None => format!("{fname} · {width}×{height}"),
                };
                ("Đã sao chép & lưu ảnh", sub, "Mở ảnh", "Mở thư mục")
            }
            ToastKind::ImageCopied { width, height, saved_path: None, .. } => (
                "Đã sao chép ảnh chụp",
                format!("{width}×{height} px · Dán ngay bằng Ctrl+V"),
                "Lưu ảnh…",
                "Ghim ảnh",
            ),
            ToastKind::ImageSaved { width, height, path, size } => {
                let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("ảnh");
                (
                    "Đã lưu ảnh",
                    format!("{fname} · {width}×{height} · {}", library::format_size(*size)),
                    "Mở ảnh",
                    "Mở thư mục",
                )
            }
            ToastKind::VideoSaved { width, height, path, size, .. } => {
                let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("video");
                (
                    "Đã lưu video MP4",
                    format!("{fname} · {width}×{height} · {}", library::format_size(*size)),
                    "Phát video",
                    "Mở thư mục",
                )
            }
        };

        let tx = l.preview.left;
        let t_sz = 15.5 * scale;
        let s_sz = 13.5 * scale;
        let max_tw = l.preview.width();
        paint::text(target, &fonts.bold, t_sz, tx, l.preview.bottom + 8.0 * scale, title, text_rgb);
        let sub_shown = ellipsize(&fonts.regular, s_sz, &subtitle, max_tw);
        paint::text(target, &fonts.regular, s_sz, tx, l.preview.bottom + 28.0 * scale, &sub_shown, muted_rgb);

        // Hai nút hành động chính/phụ.
        let p_bg = if self.hover == Some(ToastHit::Primary) { primary_hover } else { accent };
        fill(target, rounded(l.primary, 7.0 * scale), color_rgb(p_bg, 255));
        let bsz = 14.0 * scale;
        let pw = paint::text_width(&fonts.bold, bsz, primary_label);
        let pty = l.primary.top + (l.primary.height() - paint::line_height(&fonts.bold, bsz)) * 0.5;
        paint::text(target, &fonts.bold, bsz, l.primary.left + (l.primary.width() - pw) * 0.5, pty, primary_label, accent_fg);

        let s_bg = if self.hover == Some(ToastHit::Secondary) { ctrl_hover } else { ctrl };
        fill(target, rounded(l.secondary, 7.0 * scale), color_rgb(s_bg, 255));
        stroke(target, rounded(l.secondary, 7.0 * scale), scale, color_rgb(ctrl_bd, 255));
        let sw = paint::text_width(&fonts.regular, bsz, secondary_label);
        let sty = l.secondary.top + (l.secondary.height() - paint::line_height(&fonts.regular, bsz)) * 0.5;
        paint::text(target, &fonts.regular, bsz, l.secondary.left + (l.secondary.width() - sw) * 0.5, sty, secondary_label, text_rgb);
    }
}

fn ellipsize(font: &ab_glyph::FontVec, size: f32, text: &str, max_w: f32) -> String {
    if paint::text_width(font, size, text) <= max_w {
        return text.to_string();
    }
    let mut s = text.to_string();
    while !s.is_empty() && paint::text_width(font, size, &format!("{s}…")) > max_w {
        s.pop();
    }
    s.push('…');
    s
}

/// Cắt bo góc mềm (anti-aliased) trên chính Pixmap nguồn.
fn round_corners(pix: &mut Pixmap, radius: f32) {
    let w = pix.width() as i32;
    let h = pix.height() as i32;
    let r = radius.min(w as f32 * 0.5).min(h as f32 * 0.5);
    if r <= 0.5 {
        return;
    }
    let data = pix.data_mut();
    for y in 0..h {
        let dy = if (y as f32 + 0.5) < r {
            r - (y as f32 + 0.5)
        } else if (y as f32 + 0.5) > h as f32 - r {
            (y as f32 + 0.5) - (h as f32 - r)
        } else {
            continue;
        };
        for x in 0..w {
            let dx = if (x as f32 + 0.5) < r {
                r - (x as f32 + 0.5)
            } else if (x as f32 + 0.5) > w as f32 - r {
                (x as f32 + 0.5) - (w as f32 - r)
            } else {
                continue;
            };
            let dist = dx.hypot(dy);
            let alpha = (r + 0.5 - dist).clamp(0.0, 1.0);
            if alpha < 1.0 {
                let i = ((y * w + x) * 4) as usize;
                for c in &mut data[i..i + 4] {
                    *c = (*c as f32 * alpha).round() as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_fonts() -> Fonts {
        let regular = ab_glyph::FontVec::try_from_vec(
            std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf").unwrap(),
        )
        .unwrap();
        let bold = ab_glyph::FontVec::try_from_vec(
            std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf").unwrap(),
        )
        .unwrap();
        Fonts { regular, bold, text: None }
    }

    #[test]
    fn toast_layout_has_no_overlapping_buttons_and_hits_match() {
        let model = ToastModel {
            kind: ToastKind::ImageCopied { width: 800, height: 600, saved_path: None, size: None },
            thumb: None,
            dark: true,
            accent: crate::settings::DEFAULT_MAGENTA,
            hover: None,
        };
        let l = model.layout(1.0);
        assert!(l.primary.right < l.secondary.left);
        assert!(l.close.left > l.card.left && l.close.bottom < l.preview.top);
        assert_eq!(
            model.hit_at(1.0, Point { x: (l.primary.left + l.primary.right) * 0.5, y: (l.primary.top + l.primary.bottom) * 0.5 }),
            Some(ToastHit::Primary)
        );
        assert_eq!(
            model.hit_at(1.0, Point { x: (l.secondary.left + l.secondary.right) * 0.5, y: (l.secondary.top + l.secondary.bottom) * 0.5 }),
            Some(ToastHit::Secondary)
        );
        assert_eq!(
            model.hit_at(1.0, Point { x: (l.close.left + l.close.right) * 0.5, y: (l.close.top + l.close.bottom) * 0.5 }),
            Some(ToastHit::Close)
        );
        assert_eq!(
            model.hit_at(1.0, Point { x: (l.preview.left + l.preview.right) * 0.5, y: (l.preview.top + l.preview.bottom) * 0.5 }),
            Some(ToastHit::Body)
        );
        assert_eq!(model.hit_at(1.0, Point { x: 1.0, y: 1.0 }), None);
    }

    #[test]
    fn toast_renders_image_and_video_in_light_and_dark() {
        let fonts = test_fonts();
        let mut thumb = Pixmap::new(160, 90).unwrap();
        thumb.fill(tiny_skia::Color::from_rgba8(60, 120, 200, 255));
        for dark in [false, true] {
            for kind in [
                ToastKind::ImageCopied { width: 1280, height: 720, saved_path: None, size: None },
                ToastKind::ImageSaved {
                    width: 1280,
                    height: 720,
                    path: PathBuf::from("img_20270102_153000.png"),
                    size: 245_000,
                },
                ToastKind::VideoSaved {
                    width: 1280,
                    height: 720,
                    duration_ms: 14_000,
                    path: PathBuf::from("video_20270102_153500.mp4"),
                    size: 3_400_000,
                },
            ] {
                let model = ToastModel {
                    kind,
                    thumb: Some(thumb.clone()),
                    dark,
                    accent: crate::settings::DEFAULT_MAGENTA,
                    hover: Some(ToastHit::Primary),
                };
                let mut canvas = Pixmap::new(OUTER_WIDTH as u32, OUTER_HEIGHT as u32).unwrap();
                model.render(&mut canvas, &fonts, 1.0);
                // Kiểm tra có pixel đục của thẻ và góc ngoài cùng vẫn trong suốt.
                assert_eq!(canvas.data()[3], 0);
                let mid = ((OUTER_HEIGHT as usize / 2) * OUTER_WIDTH as usize + OUTER_WIDTH as usize / 2) * 4 + 3;
                assert!(canvas.data()[mid] > 200);
            }
        }
    }
}
