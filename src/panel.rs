//! Giao diện cửa sổ cài đặt: hệ thống màu WCAG AA (60-30-10), lưới 4px/8px, phân cấp chữ 3 bậc & tương tác đầy đủ.

use tiny_skia::Pixmap;

use crate::editor::{Area, Point};
use crate::paint::{self, Fonts, color_rgb, fill, fill_area, polyline, stroke};
use crate::render::{contrast, draw_tool_icon, rounded};
use crate::settings::*;
use crate::update::{CURRENT_VERSION, UpdateState};

pub const WIDTH: f32 = 720.0;
pub const HEIGHT: f32 = 600.0;

/// Màu nền chính của cửa sổ cài đặt (dùng chung với thanh tiêu đề Windows 11).
pub fn window_bg(dark: bool) -> Rgb {
    if dark { (18, 18, 22) } else { (242, 243, 247) }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tab {
    Tools,
    Appearance,
    Shortcuts,
    General,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slot {
    Capture(usize),
    Binding(Command),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColorTarget {
    Tool(Tool),
    Common,
    Palette(usize),
    Accent,
}

/// Khả năng đăng ký phím chụp toàn hệ thống.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureSupport {
    /// Đăng ký trực tiếp qua RegisterHotKey.
    Direct,
    /// Đã bị Windows/app giữ, sẽ ưu tiên đè qua hook WH_KEYBOARD_LL.
    HookFallback,
    /// Không thể đăng ký hoặc không cài được hook.
    Blocked,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Tab(Tab),
    ToggleDark,
    Theme(Theme),
    AccentPreset(Rgb),
    Color(ColorTarget),
    ToolWidth(Tool, usize),
    CommonWidth(usize),
    ToolStyle(Tool, usize),
    Separate,
    Dim(i32),
    DimSet(u32),
    LineWidth(usize, i32),
    TextSize(usize, i32),
    Font(usize),
    Record(Slot),
    UseWinShiftS,
    Autostart,
    DefaultTool(Tool),
    ChooseFolder,
    ClearFolder,
    SaveOnCopy,
    AutoCopy,
    RememberSelection,
    CheckUpdate,
    InstallUpdate,
    Reset,
    CaptureNow,
    Close,
}

/// Việc cần lớp hệ điều hành làm sau một cú bấm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    None,
    Changed,
    PickColor(ColorTarget),
    ChooseFolder,
    ToggleAutostart,
    CheckUpdate,
    InstallUpdate,
    CaptureNow,
    Close,
}

struct UiPalette {
    bg: Rgb,
    surface: Rgb,
    row_alt: Rgb,
    control: Rgb,
    control_pressed: Rgb,
    border: Rgb,
    control_border: Rgb,
    text: Rgb,
    muted: Rgb,
    error_text: Rgb,
    accent_fill: Rgb,
    accent_fg: Rgb,
    accent_text: Rgb,
    selected_bg: Rgb,
    hover: Rgb,
    hover_control: Rgb,
    primary_hover: Rgb,
    primary_active: Rgb,
    banner_bg: Rgb,
}

impl UiPalette {
    fn new(dark: bool, accent: Rgb) -> Self {
        let accent_fg = contrast(accent);
        let shift_primary = |amount: f32| {
            if accent_fg == (255, 255, 255) {
                paint::mix(accent, (0, 0, 0), amount)
            } else {
                paint::mix(accent, (255, 255, 255), amount)
            }
        };
        if dark {
            let surface = (28, 28, 34);
            let control = (39, 39, 48);
            let selected_bg = paint::mix(surface, accent, 0.24);
            let banner_bg = paint::mix(surface, accent, 0.20);
            let accent_text = paint::text_on_bg(accent, selected_bg, true, 5.2);
            UiPalette {
                bg: window_bg(true),
                surface,
                row_alt: (33, 33, 41),
                control,
                control_pressed: (30, 30, 38),
                border: (52, 52, 64),
                control_border: (102, 105, 126),
                text: (242, 242, 247),
                muted: (156, 158, 174),
                error_text: (252, 165, 165),
                accent_fill: accent,
                accent_fg,
                accent_text,
                selected_bg,
                hover: paint::mix(surface, accent, 0.14),
                hover_control: paint::mix(control, accent, 0.18),
                primary_hover: shift_primary(0.10),
                primary_active: shift_primary(0.20),
                banner_bg,
            }
        } else {
            let surface = (252, 252, 254);
            let control = (234, 235, 242);
            let selected_bg = paint::mix(surface, accent, 0.11);
            let banner_bg = paint::mix(surface, accent, 0.09);
            let accent_text = paint::text_on_bg(accent, selected_bg, false, 5.2);
            UiPalette {
                bg: window_bg(false),
                surface,
                row_alt: (246, 247, 251),
                control,
                control_pressed: (220, 222, 232),
                border: (212, 215, 226),
                control_border: (136, 141, 160),
                text: (20, 20, 26),
                muted: (86, 89, 102),
                error_text: (185, 28, 28),
                accent_fill: accent,
                accent_fg,
                accent_text,
                selected_bg,
                hover: paint::mix(surface, accent, 0.08),
                hover_control: paint::mix(control, accent, 0.12),
                primary_hover: shift_primary(0.14),
                primary_active: shift_primary(0.24),
                banner_bg,
            }
        }
    }
}

enum Kind {
    Bar,
    Card,
    RowBg,
    Label { text: String, bold: bool, muted: bool, error: bool, size: f32 },
    Tab { text: &'static str, selected: bool },
    ThemeToggle { dark: bool },
    ToolIcon(Tool),
    Swatch { color: Rgb, selected: bool },
    Segment { text: String, selected: bool },
    Button(&'static str),
    PrimaryButton(&'static str),
    DisabledButton(&'static str),
    Toggle { text: &'static str, checked: bool, disabled: bool },
    Field { text: String, active: bool },
    Slider { ratio: f32, knob: bool },
    HitZone,
    Banner(String),
    HexLabel(Rgb),
    Rule,
}

pub struct Widget {
    pub area: Area,
    pub hit: Option<Hit>,
    kind: Kind,
}

pub struct Panel {
    pub tab: Tab,
    pub recording: Option<Slot>,
    pub message: String,
    pub autostart: bool,
    pub system_dark: bool,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    pub update: UpdateState,
}

fn area(x: f32, y: f32, width: f32, height: f32) -> Area {
    Area { left: x, top: y, right: x + width, bottom: y + height }
}

struct Builder(Vec<Widget>);

impl Builder {
    fn add(&mut self, x: f32, y: f32, w: f32, h: f32, hit: Option<Hit>, kind: Kind) {
        self.0.push(Widget { area: area(x, y, w, h), hit, kind });
    }
    fn card(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.add(x, y, w, h, None, Kind::Card);
    }
    fn row_bg(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.add(x, y, w, h, None, Kind::RowBg);
    }
    fn rule(&mut self, x: f32, y: f32, w: f32) {
        self.add(x, y, w, 1.0, None, Kind::Rule);
    }
    fn label(&mut self, x: f32, y: f32, text: impl Into<String>) {
        self.add(x, y, 0.0, 28.0, None, Kind::Label { text: text.into(), bold: false, muted: false, error: false, size: 13.0 });
    }
    fn title(&mut self, x: f32, y: f32, text: impl Into<String>) {
        self.add(x, y, 0.0, 24.0, None, Kind::Label { text: text.into(), bold: true, muted: false, error: false, size: 14.0 });
    }
    fn note(&mut self, x: f32, y: f32, text: impl Into<String>) {
        self.add(x, y, 0.0, 24.0, None, Kind::Label { text: text.into(), bold: false, muted: true, error: false, size: 11.5 });
    }
    fn title_w(&mut self, x: f32, y: f32, w: f32, text: impl Into<String>) {
        self.add(x, y, w, 24.0, None, Kind::Label { text: text.into(), bold: true, muted: false, error: false, size: 14.0 });
    }
    fn note_w(&mut self, x: f32, y: f32, w: f32, text: impl Into<String>) {
        self.add(x, y, w, 24.0, None, Kind::Label { text: text.into(), bold: false, muted: true, error: false, size: 11.5 });
    }
    fn error_w(&mut self, x: f32, y: f32, w: f32, text: impl Into<String>) {
        self.add(x, y, w, 24.0, None, Kind::Label { text: text.into(), bold: true, muted: false, error: true, size: 11.5 });
    }
    fn segment(&mut self, x: f32, y: f32, w: f32, text: impl Into<String>, selected: bool, hit: Hit) {
        self.add(x, y, w, 28.0, Some(hit), Kind::Segment { text: text.into(), selected });
    }
    fn swatch(&mut self, x: f32, y: f32, c: Rgb, selected: bool, hit: Hit) {
        self.add(x, y, 28.0, 28.0, Some(hit), Kind::Swatch { color: c, selected });
    }
    fn toggle(&mut self, x: f32, y: f32, w: f32, text: &'static str, checked: bool, disabled: bool, hit: Hit) {
        self.add(x, y, w, 28.0, Some(hit), Kind::Toggle { text, checked, disabled });
    }
    fn stepper(&mut self, x: f32, y: f32, value: String, minus: Hit, plus: Hit) {
        self.add(x, y, 28.0, 28.0, Some(minus), Kind::Button("−"));
        self.add(x + 32.0, y, 48.0, 28.0, None, Kind::Segment { text: value, selected: false });
        self.add(x + 84.0, y, 28.0, 28.0, Some(plus), Kind::Button("+"));
    }
}

impl Panel {
    pub fn new(autostart: bool) -> Self {
        Self::with_system_dark(autostart, false)
    }

    pub fn with_system_dark(autostart: bool, system_dark: bool) -> Self {
        Panel {
            tab: Tab::Tools,
            recording: None,
            message: String::new(),
            autostart,
            system_dark,
            hover: None,
            pressed: None,
            update: UpdateState::Idle,
        }
    }

    pub fn is_dark(&self, s: &Settings) -> bool {
        s.theme.is_dark(self.system_dark)
    }

    pub fn layout(&self, s: &Settings) -> Vec<Widget> {
        let mut b = Builder(Vec::new());
        let dark = self.is_dark(s);

        // Thanh đầu trang (h = 56px, lưới 4px/8px).
        b.add(0.0, 0.0, WIDTH, 56.0, None, Kind::Bar);
        let tabs = [
            (Tab::Tools, "Công cụ"),
            (Tab::Appearance, "Giao diện"),
            (Tab::Shortcuts, "Phím tắt"),
            (Tab::General, "Chung"),
        ];
        for (i, (tab, text)) in tabs.into_iter().enumerate() {
            let selected = tab == self.tab;
            b.add(16.0 + i as f32 * 124.0, 4.0, 120.0, 52.0, Some(Hit::Tab(tab)), Kind::Tab { text, selected });
        }
        b.add(612.0, 12.0, 92.0, 32.0, Some(Hit::ToggleDark), Kind::ThemeToggle { dark });
        b.rule(0.0, 55.0, WIDTH);

        match self.tab {
            Tab::Tools => Self::tools(&mut b, s),
            Tab::Appearance => Self::appearance(&mut b, s),
            Tab::Shortcuts => self.shortcuts(&mut b, s),
            Tab::General => self.general(&mut b, s),
        }

        // Thanh chân trang (y = 536..600, h = 64px).
        b.add(0.0, 536.0, WIDTH, HEIGHT - 536.0, None, Kind::Bar);
        b.rule(0.0, 536.0, WIDTH);
        b.note(16.0, 556.0, "Tự động lưu · Áp dụng ngay");
        if self.tab != Tab::General {
            b.add(344.0, 552.0, 152.0, 32.0, Some(Hit::Reset), Kind::Button("Khôi phục mặc định"));
        }
        b.add(504.0, 552.0, 112.0, 32.0, Some(Hit::CaptureNow), Kind::PrimaryButton("Chụp ngay"));
        b.add(624.0, 552.0, 80.0, 32.0, Some(Hit::Close), Kind::Button("Đóng"));
        b.0
    }

    fn tools(b: &mut Builder, s: &Settings) {
        let separate = s.separate_tool_colors;
        b.card(16.0, 64.0, 688.0, 380.0);
        b.title(32.0, 72.0, "Công cụ");
        if separate {
            b.title(168.0, 72.0, "Màu");
            b.title(208.0, 72.0, "Độ dày / cỡ");
        }
        b.title(380.0, 72.0, "Kiểu");
        b.rule(32.0, 100.0, 656.0);

        for (row, tool) in Tool::ALL.into_iter().skip(1).enumerate() {
            let y = 108.0 + row as f32 * 36.0;
            if row % 2 == 0 {
                b.row_bg(24.0, y - 2.0, 672.0, 32.0);
            }
            let setting = s.tools[tool.index()];
            b.add(32.0, y + 4.0, 20.0, 20.0, None, Kind::ToolIcon(tool));
            b.label(60.0, y, tool.name());
            // "Làm mờ" chỉ dùng màu khi che đặc.
            let has_color = tool != Tool::Pixelate || setting.style == 1;
            if separate {
                if has_color {
                    b.swatch(168.0, y, setting.color, false, Hit::Color(ColorTarget::Tool(tool)));
                }
                let names = match tool {
                    Tool::Text | Tool::Number | Tool::Pixelate => ["Nhỏ", "Vừa", "Lớn"],
                    _ => ["Mảnh", "Vừa", "Đậm"],
                };
                for (i, name) in names.into_iter().enumerate() {
                    b.segment(208.0 + i as f32 * 54.0, y, 50.0, name, setting.width == i, Hit::ToolWidth(tool, i));
                }
            }
            let styles = tool.styles();
            if styles.len() == 4 {
                let widths = [60.0, 56.0, 78.0, 96.0];
                let mut x = 380.0;
                for (i, (name, w)) in styles.iter().zip(widths).enumerate() {
                    b.segment(x, y, w, *name, setting.style == i, Hit::ToolStyle(tool, i));
                    x += w + 6.0;
                }
            } else {
                for (i, name) in styles.iter().enumerate() {
                    b.segment(380.0 + i as f32 * 88.0, y, 84.0, *name, setting.style == i, Hit::ToolStyle(tool, i));
                }
            }
        }

        b.card(16.0, 456.0, 688.0, 68.0);
        if separate {
            b.toggle(32.0, 476.0, 360.0, "Mỗi công cụ dùng màu & độ dày riêng", true, false, Hit::Separate);
        } else {
            b.toggle(32.0, 476.0, 224.0, "Màu & độ dày riêng", false, false, Hit::Separate);
            b.label(312.0, 476.0, "Dùng chung");
            b.swatch(408.0, 476.0, s.common_color, false, Hit::Color(ColorTarget::Common));
            for (i, name) in ["Mảnh", "Vừa", "Đậm"].into_iter().enumerate() {
                b.segment(452.0 + i as f32 * 72.0, 476.0, 68.0, name, s.common_width == i, Hit::CommonWidth(i));
            }
        }
    }

    fn appearance(b: &mut Builder, s: &Settings) {
        // Thẻ 1: Giao diện, màu nhấn, độ tối nền (kèm thanh kéo bấm trực tiếp được).
        b.card(16.0, 64.0, 688.0, 148.0);
        b.label(32.0, 76.0, "Chế độ giao diện");
        for (i, theme) in Theme::ALL.into_iter().enumerate() {
            b.segment(224.0 + i as f32 * 156.0, 76.0, 150.0, theme.label(), s.theme == theme, Hit::Theme(theme));
        }

        b.label(32.0, 120.0, "Màu nhấn chính");
        for (i, (_, preset)) in ACCENT_PRESETS.iter().enumerate() {
            b.swatch(224.0 + i as f32 * 36.0, 120.0, *preset, s.accent == *preset, Hit::AccentPreset(*preset));
        }
        b.add(412.0, 126.0, 1.0, 16.0, None, Kind::Rule);
        b.swatch(428.0, 120.0, s.accent, false, Hit::Color(ColorTarget::Accent));
        b.add(464.0, 120.0, 88.0, 28.0, None, Kind::HexLabel(s.accent));
        b.note(564.0, 122.0, "Tuỳ chỉnh màu");

        b.label(32.0, 164.0, "Độ tối ngoài vùng chọn");
        b.stepper(224.0, 164.0, format!("{}%", s.dim), Hit::Dim(-10), Hit::Dim(10));
        let slider_x = 352.0;
        let slider_w = 336.0;
        b.add(slider_x, 168.0, slider_w, 20.0, None, Kind::Slider { ratio: s.dim as f32 / 80.0, knob: true });
        let slice_w = slider_w / 9.0;
        for step in 0..=8u32 {
            b.add(slider_x + step as f32 * slice_w, 168.0, slice_w, 20.0, Some(Hit::DimSet(step * 10)), Kind::HitZone);
        }

        // Thẻ 2: Bảng màu 8 ô trên thanh công cụ.
        b.card(16.0, 224.0, 688.0, 84.0);
        b.title(32.0, 232.0, "Bảng màu nhanh trên thanh công cụ");
        for (i, c) in s.palette.iter().enumerate() {
            b.swatch(32.0 + i as f32 * 40.0, 264.0, *c, false, Hit::Color(ColorTarget::Palette(i)));
        }
        b.note(364.0, 266.0, "Bấm vào ô màu bất kỳ để đổi màu.");

        // Thẻ 3: Nét, chữ, font (phân nhóm bằng đường kẻ mảnh Gestalt, nhịp 4px đều nhau).
        b.card(16.0, 320.0, 688.0, 208.0);
        b.title(32.0, 328.0, "Độ dày nét (px)");
        for (i, name) in ["Mảnh", "Vừa", "Đậm"].into_iter().enumerate() {
            let x = 32.0 + i as f32 * 224.0;
            b.label(x, 352.0, name);
            b.stepper(x + 56.0, 352.0, s.line_widths[i].to_string(), Hit::LineWidth(i, -1), Hit::LineWidth(i, 1));
        }
        b.rule(32.0, 388.0, 656.0);
        b.title(32.0, 396.0, "Cỡ chữ (px)");
        for (i, name) in ["Nhỏ", "Vừa", "Lớn"].into_iter().enumerate() {
            let x = 32.0 + i as f32 * 224.0;
            b.label(x, 420.0, name);
            b.stepper(x + 56.0, 420.0, s.text_sizes[i].to_string(), Hit::TextSize(i, -1), Hit::TextSize(i, 1));
        }
        b.rule(32.0, 456.0, 656.0);
        b.title(32.0, 464.0, "Font của công cụ Chữ");
        for (i, (name, _)) in FONTS.into_iter().enumerate() {
            b.segment(32.0 + i as f32 * 166.0, 488.0, 158.0, name, s.font == i, Hit::Font(i));
        }
    }

    fn field(&self, b: &mut Builder, x: f32, y: f32, width: f32, slot: Slot, value: Hotkey) {
        let active = self.recording == Some(slot);
        let text = if active { "Nhấn phím…".to_string() } else { value.label() };
        b.add(x, y, width, 28.0, Some(Hit::Record(slot)), Kind::Field { text, active });
    }

    fn shortcuts(&self, b: &mut Builder, s: &Settings) {
        b.card(16.0, 64.0, 688.0, 112.0);
        b.title(32.0, 72.0, "Chụp màn hình (tự ưu tiên cao hơn Windows qua hook khi cần)");
        for i in 0..2 {
            let x = 32.0 + i as f32 * 340.0;
            b.label(x, 100.0, format!("Phím {}", i + 1));
            self.field(b, x + 116.0, 100.0, 200.0, Slot::Capture(i), s.capture_hotkeys[i]);
        }
        b.toggle(
            32.0,
            138.0,
            560.0,
            "Đặt Win+Shift+S làm phím chụp mặc định (ưu tiên hơn Snip & Sketch)",
            s.capture_hotkeys.contains(&Hotkey::WIN_SHIFT_S),
            false,
            Hit::UseWinShiftS,
        );

        b.card(16.0, 184.0, 688.0, 272.0);
        b.title(32.0, 192.0, "Khi đang chụp");
        for (i, command) in Command::all().into_iter().enumerate() {
            let x = 32.0 + (i / 7) as f32 * 340.0;
            let y = 220.0 + (i % 7) as f32 * 32.0;
            b.label(x, y, command.name());
            self.field(b, x + 116.0, y, 200.0, Slot::Binding(command), s.bindings[command.index()]);
        }

        if !self.message.is_empty() {
            b.add(16.0, 464.0, 688.0, 32.0, None, Kind::Banner(self.message.clone()));
            b.note(20.0, 504.0, "Bấm ô rồi nhấn tổ hợp (kể cả Win+Shift+S) · Backspace: bỏ gán · Esc: huỷ.");
        } else {
            b.note(20.0, 468.0, "Bấm vào ô rồi nhấn tổ hợp phím (hỗ trợ cả Win+Shift+S, PrtSc). Backspace: bỏ gán. Esc: huỷ.");
            b.note(20.0, 496.0, "Cố định: Ctrl+A chọn hết · Lăn chuột đổi nét · Delete xoá hình · Ctrl+Enter chép ngay.");
        }
    }

    fn general(&self, b: &mut Builder, s: &Settings) {
        b.card(16.0, 64.0, 688.0, 100.0);
        b.toggle(32.0, 72.0, 296.0, "Khởi động cùng Windows", self.autostart, false, Hit::Autostart);
        b.toggle(
            356.0,
            72.0,
            332.0,
            "Ghi nhớ vùng chọn lần trước",
            s.remember_selection,
            false,
            Hit::RememberSelection,
        );
        b.toggle(
            32.0,
            104.0,
            560.0,
            "Tự động chép vào clipboard sau khi chụp và sau mỗi thao tác",
            s.auto_copy,
            false,
            Hit::AutoCopy,
        );
        b.note(32.0, 134.0, "Bấm biểu tượng ở khay/taskbar để mở cài đặt · Chuột phải để chụp nhanh hoặc chụp sau 3 giây.");

        b.card(16.0, 172.0, 688.0, 104.0);
        b.title(32.0, 180.0, "Công cụ chọn sẵn khi chụp");
        for (i, tool) in Tool::ALL.into_iter().enumerate() {
            let x = 32.0 + (i % 5) as f32 * 133.0;
            let y = 208.0 + (i / 5) as f32 * 32.0;
            b.segment(x, y, 124.0, tool.name(), s.default_tool == tool, Hit::DefaultTool(tool));
        }

        b.card(16.0, 284.0, 688.0, 136.0);
        b.title(32.0, 292.0, "Thư mục lưu nhanh");
        let folder = if s.save_folder.is_empty() { "Chưa chọn".to_string() } else { s.save_folder.clone() };
        b.add(32.0, 320.0, 464.0, 28.0, None, Kind::Field { text: folder, active: false });
        b.add(504.0, 320.0, 96.0, 28.0, Some(Hit::ChooseFolder), Kind::Button("Chọn…"));
        b.add(608.0, 320.0, 80.0, 28.0, Some(Hit::ClearFolder), Kind::Button("Bỏ"));
        b.note(32.0, 356.0, "Đã chọn thư mục thì nút Lưu ghi thẳng file PNG vào đó, không hỏi lại.");
        b.toggle(
            32.0,
            384.0,
            420.0,
            "Tự lưu một bản vào thư mục này khi sao chép",
            s.save_on_copy,
            s.save_folder.is_empty(),
            Hit::SaveOnCopy,
        );

        // Thẻ 4: Phiên bản & tự động cập nhật.
        b.card(16.0, 428.0, 688.0, 64.0);
        let left_w = 480.0;
        let btn = (528.0, 444.0, 160.0, 32.0);
        match &self.update {
            UpdateState::Idle => {
                b.title_w(32.0, 436.0, left_w, format!("Phiên bản v{CURRENT_VERSION}"));
                b.note_w(32.0, 460.0, left_w, "Kiểm tra và cập nhật trực tiếp từ GitHub Releases.");
                b.add(btn.0, btn.1, btn.2, btn.3, Some(Hit::CheckUpdate), Kind::Button("Kiểm tra cập nhật"));
            }
            UpdateState::Checking => {
                b.title_w(32.0, 436.0, left_w, format!("Phiên bản v{CURRENT_VERSION}"));
                b.note_w(32.0, 460.0, left_w, "Đang kiểm tra bản cập nhật mới…");
                b.add(btn.0, btn.1, btn.2, btn.3, None, Kind::DisabledButton("Đang kiểm tra…"));
            }
            UpdateState::UpToDate => {
                b.title_w(32.0, 436.0, left_w, format!("Phiên bản v{CURRENT_VERSION}"));
                b.note_w(32.0, 460.0, left_w, "Bạn đang dùng phiên bản mới nhất.");
                b.add(btn.0, btn.1, btn.2, btn.3, Some(Hit::CheckUpdate), Kind::Button("Kiểm tra cập nhật"));
            }
            UpdateState::Available(info) => {
                b.title_w(32.0, 436.0, left_w, format!("Phiên bản v{CURRENT_VERSION} · Có bản mới v{}", info.version));
                b.note_w(32.0, 460.0, left_w, "Bấm Cập nhật ngay để tải và tự khởi động lại.");
                b.add(btn.0, btn.1, btn.2, btn.3, Some(Hit::InstallUpdate), Kind::PrimaryButton("Cập nhật ngay"));
            }
            UpdateState::Downloading { version, percent } => {
                b.title_w(32.0, 436.0, left_w, format!("Đang tải Chụp Nhanh v{version}… {percent}%"));
                b.add(32.0, 468.0, left_w, 12.0, None, Kind::Slider { ratio: (*percent as f32 / 100.0).clamp(0.0, 1.0), knob: false });
                b.add(btn.0, btn.1, btn.2, btn.3, None, Kind::DisabledButton("Đang tải…"));
            }
            UpdateState::Installing { version } => {
                b.title_w(32.0, 436.0, left_w, format!("Đang cài đặt v{version}…"));
                b.note_w(32.0, 460.0, left_w, "Ứng dụng sẽ tự khởi động lại sau giây lát.");
                b.add(btn.0, btn.1, btn.2, btn.3, None, Kind::DisabledButton("Đang cài đặt…"));
            }
            UpdateState::Error(msg) => {
                b.title_w(32.0, 436.0, left_w, format!("Phiên bản v{CURRENT_VERSION}"));
                b.error_w(32.0, 460.0, left_w, msg.as_str());
                b.add(btn.0, btn.1, btn.2, btn.3, Some(Hit::CheckUpdate), Kind::Button("Kiểm tra lại"));
            }
        }

        if !self.message.is_empty() {
            b.add(16.0, 500.0, 688.0, 28.0, None, Kind::Banner(self.message.clone()));
        }
    }

    pub fn hit_at(&self, s: &Settings, p: Point) -> Option<Hit> {
        self.layout(s).iter().rev().find(|w| w.area.contains(p)).and_then(|w| w.hit)
    }

    pub fn click(&mut self, hit: Option<Hit>, s: &mut Settings) -> Request {
        // Bấm ra ngoài ô đang ghi thì huỷ ghi.
        self.recording = None;
        self.message.clear();
        let Some(hit) = hit else { return Request::None };
        let step = |value: u32, delta: i32, low: u32, high: u32| {
            (value as i64 + delta as i64).clamp(low as i64, high as i64) as u32
        };
        match hit {
            Hit::Tab(tab) => {
                self.tab = tab;
                return Request::None;
            }
            Hit::ToggleDark => {
                s.theme = if self.is_dark(s) { Theme::Light } else { Theme::Dark };
            }
            Hit::Theme(theme) => s.theme = theme,
            Hit::AccentPreset(c) => s.accent = c,
            Hit::Color(target) => return Request::PickColor(target),
            Hit::ToolWidth(tool, width) => s.tools[tool.index()].width = width,
            Hit::CommonWidth(width) => s.common_width = width,
            Hit::ToolStyle(tool, style) => s.tools[tool.index()].style = style,
            Hit::Separate => s.separate_tool_colors = !s.separate_tool_colors,
            Hit::Dim(d) => s.dim = step(s.dim, d, 0, 80),
            Hit::DimSet(val) => s.dim = val.min(80),
            Hit::LineWidth(i, d) => s.line_widths[i] = step(s.line_widths[i], d, 1, 30),
            Hit::TextSize(i, d) => s.text_sizes[i] = step(s.text_sizes[i], d, 8, 96),
            Hit::Font(i) => s.font = i,
            Hit::Record(slot) => {
                self.recording = Some(slot);
                return Request::None;
            }
            Hit::UseWinShiftS => {
                if s.capture_hotkeys.contains(&Hotkey::WIN_SHIFT_S) {
                    for slot in &mut s.capture_hotkeys {
                        if *slot == Hotkey::WIN_SHIFT_S {
                            *slot = Hotkey::NONE;
                        }
                    }
                    if !s.capture_hotkeys[0].is_set() && !s.capture_hotkeys[1].is_set() {
                        s.capture_hotkeys[1] = Hotkey::new(CONTROL | SHIFT, 'X' as u16);
                    }
                    self.message = "Đã tắt ưu tiên Win+Shift+S.".into();
                } else {
                    if s.capture_hotkeys[0].is_set() && !s.capture_hotkeys[1].is_set() {
                        s.capture_hotkeys[1] = s.capture_hotkeys[0];
                    }
                    s.capture_hotkeys[0] = Hotkey::WIN_SHIFT_S;
                    self.message = "Đã đặt Win+Shift+S làm phím chụp mặc định (ưu tiên hơn Snip & Sketch).".into();
                }
            }
            Hit::Autostart => return Request::ToggleAutostart,
            Hit::DefaultTool(tool) => s.default_tool = tool,
            Hit::ChooseFolder => return Request::ChooseFolder,
            Hit::ClearFolder => {
                s.save_folder.clear();
                s.save_on_copy = false;
            }
            Hit::SaveOnCopy => {
                if s.save_folder.is_empty() {
                    self.message = "Chọn thư mục lưu nhanh trước.".into();
                    return Request::None;
                }
                s.save_on_copy = !s.save_on_copy;
            }
            Hit::AutoCopy => s.auto_copy = !s.auto_copy,
            Hit::RememberSelection => s.remember_selection = !s.remember_selection,
            Hit::CheckUpdate => {
                if matches!(
                    self.update,
                    UpdateState::Checking | UpdateState::Downloading { .. } | UpdateState::Installing { .. }
                ) {
                    return Request::None;
                }
                self.update = UpdateState::Checking;
                return Request::CheckUpdate;
            }
            Hit::InstallUpdate => {
                let version = match &self.update {
                    UpdateState::Available(info) => info.version.clone(),
                    _ => return Request::None,
                };
                self.update = UpdateState::Downloading { version, percent: 0 };
                return Request::InstallUpdate;
            }
            Hit::Reset => self.reset(s),
            Hit::CaptureNow => return Request::CaptureNow,
            Hit::Close => return Request::Close,
        }
        Request::Changed
    }

    /// Chỉ khôi phục những gì đang thấy trên thẻ hiện tại.
    fn reset(&mut self, s: &mut Settings) {
        let d = Settings::default();
        match self.tab {
            Tab::Tools => {
                s.tools = d.tools;
                s.separate_tool_colors = d.separate_tool_colors;
                s.common_color = d.common_color;
                s.common_width = d.common_width;
            }
            Tab::Appearance => {
                s.palette = d.palette;
                s.accent = d.accent;
                s.theme = d.theme;
                s.dim = d.dim;
                s.line_widths = d.line_widths;
                s.text_sizes = d.text_sizes;
                s.font = d.font;
            }
            Tab::Shortcuts => {
                s.capture_hotkeys = d.capture_hotkeys;
                s.bindings = d.bindings;
            }
            Tab::General => {}
        }
    }

    pub fn set_color(s: &mut Settings, target: ColorTarget, c: Rgb) {
        match target {
            ColorTarget::Tool(tool) => s.tools[tool.index()].color = c,
            ColorTarget::Common => s.common_color = c,
            ColorTarget::Palette(i) => s.palette[i] = c,
            ColorTarget::Accent => s.accent = c,
        }
    }

    pub fn color_of(s: &Settings, target: ColorTarget) -> Rgb {
        match target {
            ColorTarget::Tool(tool) => s.tools[tool.index()].color,
            ColorTarget::Common => s.common_color,
            ColorTarget::Palette(i) => s.palette[i],
            ColorTarget::Accent => s.accent,
        }
    }

    /// Nhận tổ hợp phím khi đang ghi. `support` cho biết phím sẽ dùng RegisterHotKey, hook hay bị chặn.
    pub fn record(&mut self, hotkey: Hotkey, s: &mut Settings, support: impl Fn(Hotkey) -> CaptureSupport) -> Request {
        let Some(slot) = self.recording else { return Request::None };
        if is_modifier_key(hotkey.key) {
            return Request::None;
        }
        self.message.clear();
        if hotkey == Hotkey::new(0, VK_ESCAPE) {
            self.recording = None;
            return Request::None;
        }
        let clear = hotkey.modifiers == 0 && matches!(hotkey.key, VK_BACKSPACE | VK_DELETE);
        let hotkey = if clear { Hotkey::NONE } else { hotkey };
        match slot {
            Slot::Capture(i) => {
                if hotkey.is_set() {
                    if !hotkey.allowed_globally() {
                        self.message = "Cần kèm Ctrl, Alt hoặc Win (trừ PrtSc và F1–F24).".into();
                        return Request::None;
                    }
                    if hotkey.is_system_locked() {
                        self.message = format!("{} là phím bảo mật của Windows, không thể ghi đè.", hotkey.label());
                        return Request::None;
                    }
                    if let Some(command) = s.command_for(hotkey) {
                        self.message = format!("{} đang dùng cho \"{}\".", hotkey.label(), command.name());
                        return Request::None;
                    }
                    match support(hotkey) {
                        CaptureSupport::Direct => {}
                        CaptureSupport::HookFallback => {
                            self.message = format!("Đã gán {} (ưu tiên cao hơn Windows qua hook).", hotkey.label());
                        }
                        CaptureSupport::Blocked => {
                            self.message = format!("{} đang bị Windows hoặc app khác giữ.", hotkey.label());
                            return Request::None;
                        }
                    }
                    if s.capture_hotkeys[1 - i] == hotkey {
                        s.capture_hotkeys[1 - i] = Hotkey::NONE;
                    }
                }
                s.capture_hotkeys[i] = hotkey;
            }
            Slot::Binding(command) => {
                if hotkey.is_set() {
                    if hotkey.is_reserved_in_capture() {
                        self.message = format!("{} đã có việc cố định.", hotkey.label());
                        return Request::None;
                    }
                    if s.capture_hotkeys.contains(&hotkey) {
                        self.message = format!("{} đang là phím chụp màn hình.", hotkey.label());
                        return Request::None;
                    }
                }
                if let Some(other) = s.bind(command, hotkey) {
                    self.message = format!("Đã gỡ {} khỏi \"{}\".", hotkey.label(), other.name());
                }
            }
        }
        self.recording = None;
        Request::Changed
    }

    pub fn render(&self, target: &mut Pixmap, s: &Settings, fonts: &Fonts, scale: f32) {
        let dark = self.is_dark(s);
        let pal = UiPalette::new(dark, s.accent);
        target.fill(color_rgb(pal.bg, 255));
        let border_c = color_rgb(pal.border, 255);
        let ctrl_border = color_rgb(pal.control_border, 255);
        let accent_c = color_rgb(pal.accent_fill, 255);
        let accent_text_c = color_rgb(pal.accent_text, 255);

        for w in self.layout(s) {
            let a = Area {
                left: w.area.left * scale,
                top: w.area.top * scale,
                right: w.area.right * scale,
                bottom: w.area.bottom * scale,
            };
            let hovered = w.hit.is_some() && w.hit == self.hover;
            let pressed = w.hit.is_some() && w.hit == self.pressed;
            let size = 13.0 * scale;
            let text_top = |font, sz: f32| a.top + (a.height() - paint::line_height(font, sz)) / 2.0;
            let centered = |target: &mut Pixmap, font, sz: f32, text: &str, rgb: Rgb| {
                let x = a.left + (a.width() - paint::text_width(font, sz, text)) / 2.0;
                paint::text(target, font, sz, x, text_top(font, sz), text, rgb);
            };
            let boxed = |target: &mut Pixmap, bg: Rgb, radius: f32, stroke_w: f32, border| {
                fill(target, rounded(a, radius * scale), color_rgb(bg, 255));
                stroke(target, rounded(a, radius * scale), stroke_w * scale, border);
            };

            match &w.kind {
                Kind::Bar => fill_area(target, a, color_rgb(pal.surface, 255)),
                Kind::Card => boxed(target, pal.surface, 8.0, 1.0, border_c),
                Kind::RowBg => fill(target, rounded(a, 6.0 * scale), color_rgb(pal.row_alt, 255)),
                Kind::Rule => fill_area(target, a, border_c),
                Kind::HitZone => {}
                Kind::Label { text, bold, muted, error, size: sz } => {
                    let fsz = *sz * scale;
                    let font = if *bold { &fonts.bold } else { &fonts.regular };
                    let rgb = if *error {
                        pal.error_text
                    } else if *muted {
                        pal.muted
                    } else {
                        pal.text
                    };
                    let mut shown = text.clone();
                    if a.width() > 0.0 && paint::text_width(font, fsz, &shown) > a.width() {
                        while !shown.is_empty() && paint::text_width(font, fsz, &format!("{shown}…")) > a.width() {
                            shown.pop();
                        }
                        shown.push('…');
                    }
                    paint::text(target, font, fsz, a.left, text_top(font, fsz), &shown, rgb);
                }
                Kind::Tab { text, selected } => {
                    if (hovered || pressed) && !selected {
                        let pill = area(
                            w.area.left * scale + 6.0 * scale,
                            w.area.top * scale + 8.0 * scale,
                            w.area.width() * scale - 12.0 * scale,
                            w.area.height() * scale - 16.0 * scale,
                        );
                        let bg = if pressed { pal.selected_bg } else { pal.hover };
                        fill(target, rounded(pill, 6.0 * scale), color_rgb(bg, 255));
                    }
                    let font = if *selected { &fonts.bold } else { &fonts.regular };
                    let rgb = if *selected { pal.accent_text } else { pal.text };
                    centered(target, font, 13.5 * scale, text, rgb);
                    if *selected {
                        let bar = Area {
                            left: a.left + 16.0 * scale,
                            top: a.bottom - 3.0 * scale,
                            right: a.right - 16.0 * scale,
                            bottom: a.bottom,
                        };
                        fill(target, rounded(bar, 2.0 * scale), accent_c);
                    }
                }
                Kind::ThemeToggle { dark: is_dark } => {
                    let bg = if pressed {
                        pal.control_pressed
                    } else if hovered {
                        pal.hover_control
                    } else {
                        pal.control
                    };
                    let bd = if hovered || pressed { accent_text_c } else { ctrl_border };
                    boxed(target, bg, 16.0, 1.0, bd);
                    let label = if *is_dark { "Tối" } else { "Sáng" };
                    let lsize = 12.5 * scale;
                    let lw = paint::text_width(&fonts.bold, lsize, label);
                    let icon_d = 16.0 * scale;
                    let gap = 6.0 * scale;
                    let start_x = a.left + (a.width() - (icon_d + gap + lw)) / 2.0;
                    let icon_cx = start_x + icon_d / 2.0;
                    let icon_cy = (a.top + a.bottom) / 2.0;
                    if *is_dark {
                        fill(target, paint::circle(Point { x: icon_cx, y: icon_cy }, 6.5 * scale), accent_text_c);
                        fill(target, paint::circle(Point { x: icon_cx + 3.0 * scale, y: icon_cy - 2.2 * scale }, 5.6 * scale), color_rgb(bg, 255));
                    } else {
                        fill(target, paint::circle(Point { x: icon_cx, y: icon_cy }, 4.2 * scale), accent_text_c);
                        for k in 0..8 {
                            let ang = k as f32 * std::f32::consts::FRAC_PI_4;
                            let p0 = Point { x: icon_cx + ang.cos() * 6.0 * scale, y: icon_cy + ang.sin() * 6.0 * scale };
                            let p1 = Point { x: icon_cx + ang.cos() * 8.0 * scale, y: icon_cy + ang.sin() * 8.0 * scale };
                            stroke(target, polyline(&[p0, p1], false), 1.4 * scale, accent_text_c);
                        }
                    }
                    let tx = start_x + icon_d + gap;
                    paint::text(target, &fonts.bold, lsize, tx, text_top(&fonts.bold, lsize), label, pal.text);
                }
                Kind::ToolIcon(tool) => {
                    draw_tool_icon(target, fonts, *tool, a, scale, color_rgb(pal.text, 255), pal.text, pal.surface);
                }
                Kind::Swatch { color: c, selected } => {
                    let bd = if hovered || *selected || pressed { accent_text_c } else { ctrl_border };
                    boxed(target, *c, 6.0, 1.0, bd);
                    if hovered || *selected || pressed {
                        let ink = contrast(*c);
                        let outer = Area {
                            left: a.left - 2.0 * scale,
                            top: a.top - 2.0 * scale,
                            right: a.right + 2.0 * scale,
                            bottom: a.bottom + 2.0 * scale,
                        };
                        stroke(target, rounded(outer, 8.0 * scale), 1.5 * scale, accent_text_c);
                        if *selected {
                            let p = |x: f32, y: f32| Point { x: a.left + x * scale, y: a.top + y * scale };
                            let tick = [p(8.5, 14.5), p(12.2, 18.2), p(19.8, 10.2)];
                            stroke(target, polyline(&tick, false), 2.1 * scale, color_rgb(ink, 255));
                        } else {
                            let dot = Point { x: (a.left + a.right) / 2.0, y: (a.top + a.bottom) / 2.0 };
                            fill(target, paint::circle(dot, 2.8 * scale), color_rgb(ink, 255));
                        }
                    }
                }
                Kind::Segment { text, selected } => {
                    let (bg, rgb, bd, sw) = match (*selected, pressed, hovered) {
                        (true, true, _) => (paint::mix(pal.selected_bg, pal.accent_fill, 0.14), pal.accent_text, accent_text_c, 1.4),
                        (true, false, _) => (pal.selected_bg, pal.accent_text, accent_text_c, 1.3),
                        (false, true, _) => (pal.control_pressed, pal.text, accent_text_c, 1.2),
                        (false, false, true) => (pal.hover, pal.text, accent_text_c, 1.0),
                        _ => (pal.surface, pal.text, ctrl_border, 1.0),
                    };
                    boxed(target, bg, 6.0, sw, bd);
                    let font = if *selected { &fonts.bold } else { &fonts.regular };
                    centered(target, font, size, text, rgb);
                }
                Kind::Button(text) => {
                    let bg = if pressed {
                        pal.control_pressed
                    } else if hovered {
                        pal.hover_control
                    } else {
                        pal.control
                    };
                    let bd = if hovered || pressed { accent_text_c } else { ctrl_border };
                    boxed(target, bg, 6.0, 1.0, bd);
                    centered(target, &fonts.regular, size, text, pal.text);
                }
                Kind::PrimaryButton(text) => {
                    let bg = if pressed {
                        pal.primary_active
                    } else if hovered {
                        pal.primary_hover
                    } else {
                        pal.accent_fill
                    };
                    fill(target, rounded(a, 6.0 * scale), color_rgb(bg, 255));
                    centered(target, &fonts.bold, size, text, pal.accent_fg);
                }
                Kind::DisabledButton(text) => {
                    boxed(target, pal.control, 6.0, 1.0, border_c);
                    centered(target, &fonts.regular, size, text, pal.muted);
                }
                Kind::Toggle { text, checked, disabled } => {
                    let tw = 38.0 * scale;
                    let th = 20.0 * scale;
                    let track = area(a.left, a.top + (a.height() - th) / 2.0, tw, th);
                    let track_bg = if *disabled {
                        pal.control
                    } else if *checked && pressed {
                        pal.primary_active
                    } else if *checked && hovered {
                        pal.primary_hover
                    } else if *checked {
                        pal.accent_fill
                    } else if pressed {
                        pal.control_pressed
                    } else if hovered {
                        pal.hover_control
                    } else {
                        pal.control
                    };
                    let track_bd = if *disabled {
                        border_c
                    } else if *checked {
                        color_rgb(track_bg, 255)
                    } else if hovered || pressed {
                        accent_text_c
                    } else {
                        ctrl_border
                    };
                    fill(target, rounded(track, th / 2.0), color_rgb(track_bg, 255));
                    stroke(target, rounded(track, th / 2.0), scale, track_bd);
                    let knob_r = 7.0 * scale;
                    let knob_x = if *checked { track.right - 10.0 * scale } else { track.left + 10.0 * scale };
                    let knob_c = if *checked && !*disabled {
                        color_rgb(pal.accent_fg, 255)
                    } else if *disabled {
                        color_rgb(pal.muted, 160)
                    } else {
                        color_rgb(pal.text, 220)
                    };
                    fill(target, paint::circle(Point { x: knob_x, y: (track.top + track.bottom) / 2.0 }, knob_r), knob_c);
                    let x = track.right + 10.0 * scale;
                    let rgb = if *disabled { pal.muted } else { pal.text };
                    paint::text(target, &fonts.regular, size, x, text_top(&fonts.regular, size), text, rgb);
                }
                Kind::Field { text, active } => {
                    let bd = if *active || hovered || pressed { accent_text_c } else { ctrl_border };
                    let bg = if *active { pal.banner_bg } else { pal.surface };
                    boxed(target, bg, 6.0, if *active { 1.4 } else { 1.0 }, bd);
                    let room = a.width() - 16.0 * scale;
                    let mut shown = text.clone();
                    let mut rest = text.chars();
                    while paint::text_width(&fonts.regular, size, &shown) > room && rest.next().is_some() {
                        shown = format!("…{}", rest.as_str());
                    }
                    let rgb = if *active { pal.accent_text } else { pal.text };
                    centered(target, &fonts.regular, size, &shown, rgb);
                }
                Kind::Slider { ratio, knob } => {
                    let ratio = ratio.clamp(0.0, 1.0);
                    let track_h = 6.0 * scale;
                    let cy = (a.top + a.bottom) / 2.0;
                    let track = Area { left: a.left, top: cy - track_h / 2.0, right: a.right, bottom: cy + track_h / 2.0 };
                    fill(target, rounded(track, track_h / 2.0), color_rgb(pal.control, 255));
                    stroke(target, rounded(track, track_h / 2.0), scale, border_c);
                    let fill_x = a.left + a.width() * ratio;
                    if ratio > 0.0 {
                        let active = Area { right: fill_x.max(a.left + track_h), ..track };
                        fill(target, rounded(active, track_h / 2.0), accent_c);
                    }
                    if *knob {
                        let knob_r = (a.height() * 0.42).clamp(5.0 * scale, 7.5 * scale);
                        fill(target, paint::circle(Point { x: fill_x.clamp(a.left + knob_r, a.right - knob_r), y: cy }, knob_r), color_rgb(pal.surface, 255));
                        stroke(target, paint::circle(Point { x: fill_x.clamp(a.left + knob_r, a.right - knob_r), y: cy }, knob_r), 2.0 * scale, accent_c);
                    }
                }
                Kind::Banner(message) => {
                    fill(target, rounded(a, 6.0 * scale), color_rgb(pal.banner_bg, 255));
                    let stripe = Area { right: a.left + 4.0 * scale, ..a };
                    fill(target, rounded(stripe, 2.0 * scale), accent_c);
                    let bsz = 12.0 * scale;
                    paint::text(target, &fonts.bold, bsz, a.left + 12.0 * scale, text_top(&fonts.bold, bsz), message, pal.accent_text);
                }
                Kind::HexLabel(c) => {
                    boxed(target, pal.control, 6.0, 1.0, border_c);
                    let hex = format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2);
                    centered(target, &fonts.regular, 12.5 * scale, &hex, pal.muted);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn center(a: Area) -> Point {
        Point { x: (a.left + a.right) / 2.0, y: (a.top + a.bottom) / 2.0 }
    }

    #[test]
    fn wcag_aa_contrast_holds_for_all_presets_and_palettes() {
        for (name, c) in ACCENT_PRESETS {
            let fg = contrast(c);
            let ratio = paint::contrast_ratio(fg, c);
            assert!(ratio >= 4.5, "preset {name} contrast {ratio:.2}:1 < 4.5:1");
        }
        for dark in [false, true] {
            for (_, accent) in ACCENT_PRESETS {
                let p = UiPalette::new(dark, accent);
                assert!(paint::contrast_ratio(p.text, p.surface) >= 4.5);
                assert!(paint::contrast_ratio(p.muted, p.surface) >= 4.5);
                assert!(paint::contrast_ratio(p.muted, p.bg) >= 4.5);
                assert!(paint::contrast_ratio(p.muted, p.control) >= 4.5);
                assert!(paint::contrast_ratio(p.error_text, p.surface) >= 4.5);
                assert!(paint::contrast_ratio(p.accent_text, p.surface) >= 4.5);
                assert!(paint::contrast_ratio(p.accent_text, p.selected_bg) >= 4.5);
                assert!(paint::contrast_ratio(p.accent_text, p.banner_bg) >= 4.5);
                assert!(paint::contrast_ratio(p.accent_fg, p.accent_fill) >= 4.5);
                assert!(paint::contrast_ratio(p.accent_fg, p.primary_hover) >= 4.5);
                assert!(paint::contrast_ratio(p.control_border, p.surface) >= 3.0, "dark={dark} control_border < 3.0:1");
            }
        }
    }

    #[test]
    fn every_clickable_widget_is_inside_the_window_and_not_covered() {
        let sample_release = crate::update::ReleaseInfo {
            version: "0.8.0".into(),
            tag: "v0.8.0".into(),
            download_url: "https://github.com/khoadev99/ChupNhanh/releases/download/v0.8.0/ChupNhanh.exe".into(),
            html_url: "https://github.com/khoadev99/ChupNhanh/releases/tag/v0.8.0".into(),
        };
        let update_states = [
            UpdateState::Idle,
            UpdateState::Checking,
            UpdateState::UpToDate,
            UpdateState::Available(sample_release),
            UpdateState::Downloading { version: "0.8.0".into(), percent: 45 },
            UpdateState::Installing { version: "0.8.0".into() },
            UpdateState::Error("Không thể kết nối tới GitHub, vui lòng thử lại sau.".into()),
        ];
        for tab in [Tab::Tools, Tab::Appearance, Tab::Shortcuts, Tab::General] {
            let states: &[UpdateState] = if tab == Tab::General { &update_states } else { &update_states[..1] };
            for separate in [true, false] {
                for system_dark in [false, true] {
                    for message in ["", "Thử nghiệm thông báo lỗi"] {
                        for state in states {
                            let s = Settings { separate_tool_colors: separate, ..Settings::default() };
                            let mut p = Panel::with_system_dark(false, system_dark);
                            p.tab = tab;
                            p.message = message.to_string();
                            p.update = state.clone();
                            let widgets = p.layout(&s);
                            for w in widgets.iter().filter(|w| w.hit.is_some()) {
                                assert!(w.area.left >= 0.0 && w.area.top >= 0.0 && w.area.right <= WIDTH && w.area.bottom <= HEIGHT, "{:?} {:?} {:?}", tab, w.hit, state);
                                assert_eq!(p.hit_at(&s, center(w.area)), w.hit, "{:?} {:?} {:?}", tab, w.hit, state);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn dim_slider_click_sets_dim() {
        let mut s = Settings::default();
        let mut p = Panel::new(false);
        assert_eq!(p.click(Some(Hit::DimSet(70)), &mut s), Request::Changed);
        assert_eq!(s.dim, 70);
        assert_eq!(p.click(Some(Hit::DimSet(120)), &mut s), Request::Changed);
        assert_eq!(s.dim, 80);
    }

    #[test]
    fn update_button_transitions() {
        let mut s = Settings::default();
        let mut p = Panel::new(false);
        p.tab = Tab::General;

        assert_eq!(p.click(Some(Hit::CheckUpdate), &mut s), Request::CheckUpdate);
        assert_eq!(p.update, UpdateState::Checking);
        assert_eq!(p.click(Some(Hit::CheckUpdate), &mut s), Request::None);

        let info = crate::update::ReleaseInfo {
            version: "0.8.0".into(),
            tag: "v0.8.0".into(),
            download_url: "https://github.com/khoadev99/ChupNhanh/releases/download/v0.8.0/ChupNhanh.exe".into(),
            html_url: "https://github.com/khoadev99/ChupNhanh/releases/tag/v0.8.0".into(),
        };
        p.update = UpdateState::Available(info);
        assert_eq!(p.click(Some(Hit::InstallUpdate), &mut s), Request::InstallUpdate);
        assert_eq!(p.update, UpdateState::Downloading { version: "0.8.0".into(), percent: 0 });
        assert_eq!(p.click(Some(Hit::InstallUpdate), &mut s), Request::None);
        assert_eq!(p.click(Some(Hit::CheckUpdate), &mut s), Request::None);
    }

    #[test]
    fn recording_hotkeys() {
        let mut s = Settings::default();
        let mut p = Panel::new(false);
        p.recording = Some(Slot::Capture(0));
        assert_eq!(p.record(Hotkey::new(0, 'A' as u16), &mut s, |_| CaptureSupport::Direct), Request::None);
        assert!(p.recording.is_some() && !p.message.is_empty());
        assert_eq!(p.record(Hotkey::new(WINDOWS, 'L' as u16), &mut s, |_| CaptureSupport::HookFallback), Request::None);
        assert!(p.recording.is_some() && p.message.contains("bảo mật"));
        assert_eq!(p.record(Hotkey::new(CONTROL, 'S' as u16), &mut s, |_| CaptureSupport::Direct), Request::None);
        assert_eq!(p.record(Hotkey::new(ALT, 'A' as u16), &mut s, |_| CaptureSupport::Blocked), Request::None);
        assert_eq!(p.record(Hotkey::WIN_SHIFT_S, &mut s, |_| CaptureSupport::HookFallback), Request::Changed);
        assert_eq!(s.capture_hotkeys[0], Hotkey::WIN_SHIFT_S);
        assert!(p.message.contains("hook"));
        assert_eq!(p.recording, None);

        p.recording = Some(Slot::Capture(0));
        assert_eq!(p.record(Hotkey::new(ALT, 'A' as u16), &mut s, |_| CaptureSupport::Direct), Request::Changed);
        assert_eq!(s.capture_hotkeys[0], Hotkey::new(ALT, 'A' as u16));
        assert_eq!(p.recording, None);

        p.recording = Some(Slot::Binding(Command::Save));
        assert_eq!(p.record(Hotkey::new(0, VK_ENTER), &mut s, |_| CaptureSupport::Direct), Request::None);
        assert_eq!(p.record(Hotkey::new(0, VK_DELETE), &mut s, |_| CaptureSupport::Direct), Request::Changed);
        assert!(!s.bindings[Command::Save.index()].is_set());
    }

    #[test]
    fn toggle_win_shift_s_default_shortcut() {
        let mut s = Settings::default();
        let mut p = Panel::new(false);
        assert!(s.capture_hotkeys.contains(&Hotkey::WIN_SHIFT_S));

        assert_eq!(p.click(Some(Hit::UseWinShiftS), &mut s), Request::Changed);
        assert_eq!(s.capture_hotkeys, [Hotkey::NONE, Hotkey::new(0, VK_PRINT_SCREEN)]);

        assert_eq!(p.click(Some(Hit::UseWinShiftS), &mut s), Request::Changed);
        assert_eq!(s.capture_hotkeys, [Hotkey::WIN_SHIFT_S, Hotkey::new(0, VK_PRINT_SCREEN)]);

        s.capture_hotkeys = [Hotkey::WIN_SHIFT_S, Hotkey::NONE];
        assert_eq!(p.click(Some(Hit::UseWinShiftS), &mut s), Request::Changed);
        assert_eq!(s.capture_hotkeys, [Hotkey::NONE, Hotkey::new(CONTROL | SHIFT, 'X' as u16)]);

        let custom = Hotkey::new(ALT, 'Z' as u16);
        s.capture_hotkeys = [custom, Hotkey::NONE];
        assert_eq!(p.click(Some(Hit::UseWinShiftS), &mut s), Request::Changed);
        assert_eq!(s.capture_hotkeys, [Hotkey::WIN_SHIFT_S, custom]);
    }

    #[test]
    fn toggle_auto_copy() {
        let mut s = Settings::default();
        let mut p = Panel::new(false);
        assert!(s.auto_copy);
        assert_eq!(p.click(Some(Hit::AutoCopy), &mut s), Request::Changed);
        assert!(!s.auto_copy);
        assert_eq!(p.click(Some(Hit::AutoCopy), &mut s), Request::Changed);
        assert!(s.auto_copy);
    }

    #[test]
    fn toggle_remember_selection() {
        let mut s = Settings::default();
        let mut p = Panel::new(false);
        assert!(!s.remember_selection);
        assert_eq!(p.click(Some(Hit::RememberSelection), &mut s), Request::Changed);
        assert!(s.remember_selection);
        assert_eq!(p.click(Some(Hit::RememberSelection), &mut s), Request::Changed);
        assert!(!s.remember_selection);
    }

    #[test]
    fn color_click_asks_the_system_for_a_picker() {
        let mut s = Settings::default();
        let mut p = Panel::new(false);
        let target = ColorTarget::Tool(Tool::Arrow);
        assert_eq!(p.click(Some(Hit::Color(target)), &mut s), Request::PickColor(target));
        Panel::set_color(&mut s, target, (1, 2, 3));
        assert_eq!(Panel::color_of(&s, target), (1, 2, 3));
    }

    #[test]
    fn theme_toggle_accent_preset_capture_and_reset() {
        let mut s = Settings::default();
        let mut p = Panel::with_system_dark(false, false);
        assert!(!p.is_dark(&s));
        assert_eq!(p.click(Some(Hit::ToggleDark), &mut s), Request::Changed);
        assert_eq!(s.theme, Theme::Dark);
        assert!(p.is_dark(&s));
        assert_eq!(p.click(Some(Hit::ToggleDark), &mut s), Request::Changed);
        assert_eq!(s.theme, Theme::Light);
        assert_eq!(p.click(Some(Hit::Theme(Theme::Dark)), &mut s), Request::Changed);
        assert_eq!(s.theme, Theme::Dark);

        let purple = ACCENT_PRESETS[1].1;
        assert_eq!(p.click(Some(Hit::AccentPreset(purple)), &mut s), Request::Changed);
        assert_eq!(s.accent, purple);

        assert_eq!(p.click(Some(Hit::CaptureNow), &mut s), Request::CaptureNow);

        p.tab = Tab::Appearance;
        assert_eq!(p.click(Some(Hit::Reset), &mut s), Request::Changed);
        assert_eq!(s.accent, DEFAULT_MAGENTA);
        assert_eq!(s.theme, Theme::System);
    }
}
