//! Thuật toán ghép ảnh chụp cuộn trang dài, độc lập hệ điều hành.
//! Tự lọc header/footer đứng yên (sticky), phát hiện cuộn quá nhanh (`LostTrack`) và chặn tràn bộ nhớ.

use tiny_skia::Pixmap;

pub const MAX_STITCH_HEIGHT: u32 = 32_768;
const MIN_SHIFT: usize = 4;
const MIN_OVERLAP_CAP: usize = 28;
const MAX_MATCH_DIFF: f32 = 6.5;
const STATIC_ROW_DIFF: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StitchOutcome {
    Initial,
    NoChange,
    Stitched { added_rows: u32, total_height: u32 },
    LostTrack,
    MaxHeightReached,
}

pub struct ScrollStitcher {
    width: usize,
    height: usize,
    prev_frame: Vec<u8>,
    body_rows: Vec<u8>,
    body_height: usize,
    sticky_top: usize,
    sticky_bottom: usize,
    sticky_detected: bool,
    last_footer: Vec<u8>,
}

impl ScrollStitcher {
    pub fn new(width: u32, height: u32) -> Self {
        ScrollStitcher {
            width: width as usize,
            height: height as usize,
            prev_frame: Vec::new(),
            body_rows: Vec::new(),
            body_height: 0,
            sticky_top: 0,
            sticky_bottom: 0,
            sticky_detected: false,
            last_footer: Vec::new(),
        }
    }

    pub fn current_height(&self) -> u32 {
        (self.body_height + self.sticky_bottom) as u32
    }

    pub fn width(&self) -> u32 {
        self.width as u32
    }

    /// Đưa một khung hình BGRA kích thước `width × height` vào bộ ghép.
    pub fn push_frame(&mut self, bgra: &[u8], width: u32, height: u32) -> StitchOutcome {
        let (w, h) = (width as usize, height as usize);
        let row_bytes = w * 4;
        if w == 0 || h == 0 || bgra.len() != row_bytes * h {
            return StitchOutcome::LostTrack;
        }
        if self.prev_frame.is_empty() {
            self.width = w;
            self.height = h;
            self.prev_frame = bgra.to_vec();
            self.body_rows = bgra.to_vec();
            self.body_height = h;
            return StitchOutcome::Initial;
        }
        if w != self.width || h != self.height {
            return StitchOutcome::LostTrack;
        }

        let (x0, x1) = sample_x_range(w);

        // Chỉ chốt header/footer đứng yên khi xác nhận được dịch chuyển cuộn thật,
        // tránh khoá cứng vùng tĩnh nếu có con trỏ nhấp nháy hoặc video chạy ở giữa màn hình.
        let mut cand_sticky: Option<(usize, usize)> = None;
        let (band_start, band_end) = if self.sticky_detected {
            (self.sticky_top, h.saturating_sub(self.sticky_bottom))
        } else {
            let full_diff = region_mean_diff(&self.prev_frame, bgra, w, 0, h, x0, x1);
            if full_diff < 1.5 {
                return StitchOutcome::NoChange;
            }
            let max_top = h / 4;
            let max_bot = (h * 15) / 100;
            let mut top = 0;
            while top < max_top && row_mean_diff(&self.prev_frame, bgra, w, top, top, x0, x1) < STATIC_ROW_DIFF {
                top += 1;
            }
            let mut bot = 0;
            while bot < max_bot
                && top + bot + MIN_OVERLAP_CAP < h
                && row_mean_diff(&self.prev_frame, bgra, w, h - 1 - bot, h - 1 - bot, x0, x1) < STATIC_ROW_DIFF
            {
                bot += 1;
            }
            // Chỉ coi là sticky khi có tối thiểu 8px đứng yên liên tiếp để tránh nhiễu ngẫu nhiên.
            let st = if top >= 8 { top } else { 0 };
            let sb = if bot >= 8 { bot } else { 0 };
            cand_sticky = Some((st, sb));
            (st, h.saturating_sub(sb))
        };

        if band_end <= band_start + MIN_SHIFT + 8 {
            return StitchOutcome::LostTrack;
        }
        let band_h = band_end - band_start;

        if self.sticky_detected && self.sticky_bottom > 0 {
            self.last_footer.clear();
            self.last_footer.extend_from_slice(&bgra[band_end * row_bytes..h * row_bytes]);
        }

        let mid_diff = region_mean_diff(&self.prev_frame, bgra, w, band_start, band_end, x0, x1);
        if mid_diff < 1.5 {
            return StitchOutcome::NoChange;
        }

        let min_overlap = MIN_OVERLAP_CAP.min(band_h / 3).max(8);
        if band_h <= min_overlap + MIN_SHIFT {
            return StitchOutcome::LostTrack;
        }

        if let Some(dy) = find_downward_shift(&self.prev_frame, bgra, w, band_start, band_end, x0, x1, min_overlap) {
            if let Some((st, sb)) = cand_sticky {
                self.sticky_top = st;
                self.sticky_bottom = sb;
                self.sticky_detected = true;
                if sb > 0 && self.body_height > sb {
                    let keep_rows = self.body_height - sb;
                    self.body_rows.truncate(keep_rows * row_bytes);
                    self.body_height = keep_rows;
                    self.last_footer.clear();
                    self.last_footer.extend_from_slice(&bgra[band_end * row_bytes..h * row_bytes]);
                }
            }
            let max_body = (MAX_STITCH_HEIGHT as usize).saturating_sub(self.sticky_bottom);
            if self.body_height >= max_body {
                return StitchOutcome::MaxHeightReached;
            }
            let room = max_body - self.body_height;
            let add_rows = dy.min(room);
            let src_start_row = band_end - dy;
            let src_end_row = src_start_row + add_rows;
            self.body_rows.extend_from_slice(&bgra[src_start_row * row_bytes..src_end_row * row_bytes]);
            self.body_height += add_rows;
            self.prev_frame.copy_from_slice(bgra);
            let total = (self.body_height + self.sticky_bottom) as u32;
            if self.body_height >= max_body && add_rows < dy {
                return StitchOutcome::MaxHeightReached;
            }
            return StitchOutcome::Stitched { added_rows: add_rows as u32, total_height: total };
        }

        // Nếu người dùng cuộn ngược lên thì không báo mất dấu mà giữ nguyên trạng thái.
        if find_downward_shift(bgra, &self.prev_frame, w, band_start, band_end, x0, x1, min_overlap).is_some() {
            return StitchOutcome::NoChange;
        }

        StitchOutcome::LostTrack
    }

    /// Hoàn tất và trả về ảnh Pixmap BGRA dài cuối cùng (kèm sticky footer ở đáy nếu có).
    pub fn finish(mut self) -> Option<Pixmap> {
        if self.width == 0 || self.body_height == 0 {
            return None;
        }
        if !self.last_footer.is_empty() {
            self.body_rows.extend_from_slice(&self.last_footer);
            self.body_height += self.sticky_bottom;
        }
        let mut out = Pixmap::new(self.width as u32, self.body_height as u32)?;
        out.data_mut().copy_from_slice(&self.body_rows);
        Some(out)
    }
}

fn sample_x_range(w: usize) -> (usize, usize) {
    if w <= 24 {
        return (0, w);
    }
    let x0 = (w * 12) / 100;
    let x1 = ((w * 85) / 100).max(x0 + 8).min(w);
    (x0, x1)
}

fn row_mean_diff(a: &[u8], b: &[u8], w: usize, ya: usize, yb: usize, x0: usize, x1: usize) -> f32 {
    let stride = w * 4;
    let step = ((x1 - x0) / 48).max(1);
    let mut sum = 0u64;
    let mut cnt = 0u64;
    let mut x = x0;
    while x < x1 {
        let ia = ya * stride + x * 4;
        let ib = yb * stride + x * 4;
        sum += a[ia].abs_diff(b[ib]) as u64
            + a[ia + 1].abs_diff(b[ib + 1]) as u64
            + a[ia + 2].abs_diff(b[ib + 2]) as u64;
        cnt += 3;
        x += step;
    }
    if cnt == 0 { 0.0 } else { sum as f32 / cnt as f32 }
}

fn region_mean_diff(a: &[u8], b: &[u8], w: usize, y0: usize, y1: usize, x0: usize, x1: usize) -> f32 {
    let y_step = ((y1 - y0) / 40).max(1);
    let mut sum = 0.0f32;
    let mut cnt = 0u32;
    let mut y = y0;
    while y < y1 {
        sum += row_mean_diff(a, b, w, y, y, x0, x1);
        cnt += 1;
        y += y_step;
    }
    if cnt == 0 { 0.0 } else { sum / cnt as f32 }
}

fn has_texture(buf: &[u8], w: usize, y0: usize, y1: usize, x0: usize, x1: usize) -> bool {
    let stride = w * 4;
    let first = y0 * stride + x0 * 4;
    let (mut min_v, mut max_v) = (buf[first], buf[first]);
    let y_step = ((y1 - y0) / 20).max(1);
    let x_step = ((x1 - x0) / 20).max(1);
    let mut y = y0;
    while y < y1 {
        let mut x = x0;
        while x < x1 {
            let i = y * stride + x * 4;
            let luma = ((buf[i] as u16 + buf[i + 1] as u16 * 2 + buf[i + 2] as u16) >> 2) as u8;
            min_v = min_v.min(luma);
            max_v = max_v.max(luma);
            if max_v - min_v >= 12 {
                return true;
            }
            x += x_step;
        }
        y += y_step;
    }
    false
}

/// Tìm độ dịch cuộn xuống `dy` sao cho `prev[band_start + dy .. band_end]` trùng `curr[band_start .. band_end - dy]`.
#[allow(clippy::too_many_arguments)]
fn find_downward_shift(
    prev: &[u8],
    curr: &[u8],
    w: usize,
    band_start: usize,
    band_end: usize,
    x0: usize,
    x1: usize,
    min_overlap: usize,
) -> Option<usize> {
    let band_h = band_end - band_start;
    let max_dy = band_h.saturating_sub(min_overlap);
    if max_dy < MIN_SHIFT {
        return None;
    }
    let span_x = x1 - x0;
    let cols = 16usize.min(span_x.max(1));
    let sample_xs: Vec<usize> = (0..cols)
        .map(|i| x0 + (i * span_x) / cols)
        .collect();
    let stride = w * 4;

    // Tầng 1: chấm nhanh 16 cột mẫu, giữ top 3 ứng viên thấp nhất.
    let mut top: [(usize, f32); 3] = [(0, f32::INFINITY); 3];
    for dy in MIN_SHIFT..=max_dy {
        let overlap = band_h - dy;
        let y_step = if overlap > 96 { 3 } else if overlap > 48 { 2 } else { 1 };
        let mut sum = 0u64;
        let mut cnt = 0u64;
        let mut r = 0;
        while r < overlap {
            let py = band_start + dy + r;
            let cy = band_start + r;
            for &x in &sample_xs {
                let ip = py * stride + x * 4;
                let ic = cy * stride + x * 4;
                sum += prev[ip].abs_diff(curr[ic]) as u64
                    + prev[ip + 1].abs_diff(curr[ic + 1]) as u64
                    + prev[ip + 2].abs_diff(curr[ic + 2]) as u64;
                cnt += 3;
            }
            r += y_step;
        }
        let score = sum as f32 / cnt.max(1) as f32;
        if score < top[2].1 {
            top[2] = (dy, score);
            if top[2].1 < top[1].1 {
                top.swap(1, 2);
            }
            if top[1].1 < top[0].1 {
                top.swap(0, 1);
            }
        }
    }

    // Tầng 2: xác thực kỹ trên toàn dải ngang + kiểm tra vùng chồng có nội dung (tránh khớp nền trắng trơn).
    let mut best: Option<(usize, f32)> = None;
    let x_step = (span_x / 80).max(1);
    for (dy, approx) in top {
        if !approx.is_finite() || approx > MAX_MATCH_DIFF * 2.0 {
            continue;
        }
        let overlap = band_h - dy;
        if !has_texture(curr, w, band_start, band_start + overlap, x0, x1) {
            continue;
        }
        let y_step = 1;
        let mut sum = 0u64;
        let mut cnt = 0u64;
        let mut r = 0;
        while r < overlap {
            let py = band_start + dy + r;
            let cy = band_start + r;
            let mut x = x0;
            while x < x1 {
                let ip = py * stride + x * 4;
                let ic = cy * stride + x * 4;
                sum += prev[ip].abs_diff(curr[ic]) as u64
                    + prev[ip + 1].abs_diff(curr[ic + 1]) as u64
                    + prev[ip + 2].abs_diff(curr[ic + 2]) as u64;
                cnt += 3;
                x += x_step;
            }
            r += y_step;
        }
        let diff = sum as f32 / cnt.max(1) as f32;
        if diff < MAX_MATCH_DIFF {
            match best {
                // Ưu tiên diff thấp; chỉ ưu tiên dy nhỏ hơn khi hai mức gần như giống hệt.
                None => best = Some((dy, diff)),
                Some((best_dy, best_diff))
                    if diff + 0.05 < best_diff || ((diff - best_diff).abs() <= 0.05 && dy < best_dy) =>
                {
                    best = Some((dy, diff));
                }
                _ => {}
            }
        }
    }
    best.map(|(dy, _)| dy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_long_page(w: usize, h: usize) -> Vec<u8> {
        let mut data = vec![245u8; w * h * 4];
        for y in 0..h {
            // Tạo các sọc/ô màu khác nhau theo chu kỳ không lặp lại ngắn để mô phỏng nội dung trang web.
            let row_group = y / 18;
            let in_row = y % 18;
            for x in 0..w {
                let i = (y * w + x) * 4;
                let mut r = 248u8;
                let mut g = 249u8;
                let mut b = 252u8;
                if (2..14).contains(&in_row) && x >= 16 && x < w - 20 {
                    let seed = (row_group * 2654435761usize ^ (x / 12) * 40503usize) & 0xFFFF;
                    if !seed.is_multiple_of(3) {
                        r = ((row_group * 37 + x / 7) % 200) as u8;
                        g = ((row_group * 59 + seed) % 180) as u8;
                        b = ((row_group * 97 + x / 3) % 210) as u8;
                    }
                }
                data[i] = b;
                data[i + 1] = g;
                data[i + 2] = r;
                data[i + 3] = 255;
            }
        }
        data
    }

    fn slice_view(page: &[u8], w: usize, start_y: usize, vh: usize, sticky_top: usize, sticky_bot: usize) -> Vec<u8> {
        let stride = w * 4;
        let mut out = page[start_y * stride..(start_y + vh) * stride].to_vec();
        // Đè header dính màu xanh đậm lên đầu khung nhìn.
        for y in 0..sticky_top {
            for x in 0..w {
                let i = (y * w + x) * 4;
                out[i..i + 4].copy_from_slice(&[180, 90, 25, 255]);
            }
        }
        // Đè footer dính màu xám đậm lên đáy khung nhìn.
        for y in (vh - sticky_bot)..vh {
            for x in 0..w {
                let i = (y * w + x) * 4;
                out[i..i + 4].copy_from_slice(&[40, 42, 48, 255]);
            }
        }
        out
    }

    #[test]
    fn stitches_plain_scroll_steps_and_handles_no_change_and_up_scroll() {
        let (w, h, vh) = (200usize, 600usize, 180usize);
        let page = make_long_page(w, h);
        let mut s = ScrollStitcher::new(w as u32, vh as u32);
        let f0 = slice_view(&page, w, 0, vh, 0, 0);
        assert_eq!(s.push_frame(&f0, w as u32, vh as u32), StitchOutcome::Initial);
        assert_eq!(s.push_frame(&f0, w as u32, vh as u32), StitchOutcome::NoChange);

        let f1 = slice_view(&page, w, 45, vh, 0, 0);
        assert_eq!(
            s.push_frame(&f1, w as u32, vh as u32),
            StitchOutcome::Stitched { added_rows: 45, total_height: 225 }
        );
        // Cuộn ngược lên -> NoChange.
        assert_eq!(s.push_frame(&f0, w as u32, vh as u32), StitchOutcome::NoChange);

        let f2 = slice_view(&page, w, 150, vh, 0, 0);
        assert_eq!(
            s.push_frame(&f2, w as u32, vh as u32),
            StitchOutcome::Stitched { added_rows: 105, total_height: 330 }
        );
        let out = s.finish().unwrap();
        assert_eq!((out.width(), out.height()), (200, 330));
        assert_eq!(out.data(), &page[..330 * w * 4]);
    }

    #[test]
    fn strips_sticky_header_and_footer_and_reattaches_footer() {
        let (w, h, vh) = (220usize, 600usize, 200usize);
        let (st, sb) = (24usize, 20usize);
        let page = make_long_page(w, h);
        let mut s = ScrollStitcher::new(w as u32, vh as u32);

        let f0 = slice_view(&page, w, 0, vh, st, sb);
        let f1 = slice_view(&page, w, 60, vh, st, sb);
        let f2 = slice_view(&page, w, 140, vh, st, sb);

        assert_eq!(s.push_frame(&f0, w as u32, vh as u32), StitchOutcome::Initial);
        assert_eq!(
            s.push_frame(&f1, w as u32, vh as u32),
            StitchOutcome::Stitched { added_rows: 60, total_height: 260 }
        );
        assert_eq!(
            s.push_frame(&f2, w as u32, vh as u32),
            StitchOutcome::Stitched { added_rows: 80, total_height: 340 }
        );
        let out = s.finish().unwrap();
        assert_eq!((out.width(), out.height()), (220, 340));
        // Header ở đỉnh, footer ở đáy, giữa là nội dung liền mạch không bị lặp footer!
        let mid_row = 190 * w * 4;
        assert_ne!(&out.data()[mid_row..mid_row + 4], &[40, 42, 48, 255]);
        let bot_row = 339 * w * 4;
        assert_eq!(&out.data()[bot_row..bot_row + 4], &[40, 42, 48, 255]);
        let expected_mid = 250 * w * 4;
        assert_eq!(
            &out.data()[expected_mid..expected_mid + w * 4],
            &page[expected_mid..expected_mid + w * 4]
        );
    }

    #[test]
    fn jump_scroll_reports_lost_track() {
        let (w, h, vh) = (200usize, 800usize, 160usize);
        let page = make_long_page(w, h);
        let mut s = ScrollStitcher::new(w as u32, vh as u32);
        let f0 = slice_view(&page, w, 0, vh, 0, 0);
        let f_jump = slice_view(&page, w, 500, vh, 0, 0);
        assert_eq!(s.push_frame(&f0, w as u32, vh as u32), StitchOutcome::Initial);
        assert_eq!(s.push_frame(&f_jump, w as u32, vh as u32), StitchOutcome::LostTrack);
    }

    #[test]
    fn blinking_region_before_scroll_does_not_lock_fake_sticky() {
        let (w, h, vh) = (200usize, 500usize, 180usize);
        let page = make_long_page(w, h);
        let mut s = ScrollStitcher::new(w as u32, vh as u32);
        let f0 = slice_view(&page, w, 0, vh, 0, 0);
        assert_eq!(s.push_frame(&f0, w as u32, vh as u32), StitchOutcome::Initial);

        // Chớp một vùng nhỏ ở giữa khung trước khi người dùng cuộn thật.
        let mut blink = f0.clone();
        for y in 70..110 {
            for x in 40..160 {
                let i = (y * w + x) * 4;
                blink[i] = 255;
                blink[i + 1] = 0;
                blink[i + 2] = 255;
            }
        }
        assert_eq!(s.push_frame(&blink, w as u32, vh as u32), StitchOutcome::LostTrack);

        // Sau đó cuộn xuống thật (không có sticky header/footer) -> phải ghép đầy đủ.
        let f1 = slice_view(&page, w, 45, vh, 0, 0);
        assert_eq!(
            s.push_frame(&f1, w as u32, vh as u32),
            StitchOutcome::Stitched { added_rows: 45, total_height: 225 }
        );
        assert_eq!((s.sticky_top, s.sticky_bottom), (0, 0));
        let out = s.finish().unwrap();
        assert_eq!(out.data(), &page[..225 * w * 4]);
    }

    #[test]
    fn max_height_reached_preserves_sticky_footer() {
        let (w, vh, sb) = (64usize, 200usize, 16usize);
        let step = 120usize;
        let max_h = MAX_STITCH_HEIGHT as usize;
        let page = make_long_page(w, max_h + 400);
        let mut s = ScrollStitcher::new(w as u32, vh as u32);
        let f0 = slice_view(&page, w, 0, vh, 0, sb);
        assert_eq!(s.push_frame(&f0, w as u32, vh as u32), StitchOutcome::Initial);

        let mut y = step;
        let mut hit_max = false;
        while y + vh <= max_h + 400 {
            let f = slice_view(&page, w, y, vh, 0, sb);
            if s.push_frame(&f, w as u32, vh as u32) == StitchOutcome::MaxHeightReached {
                hit_max = true;
                break;
            }
            y += step;
        }
        assert!(hit_max);
        let out = s.finish().unwrap();
        assert_eq!(out.height(), MAX_STITCH_HEIGHT);
        let bot_row = (max_h - 1) * w * 4;
        assert_eq!(&out.data()[bot_row..bot_row + 4], &[40, 42, 48, 255]);
    }
}
