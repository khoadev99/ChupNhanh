//! Giao diện cửa sổ cài đặt: hệ thống màu WCAG AA (60-30-10), lưới 4px/8px, phân cấp chữ 3 bậc & tương tác đầy đủ.

use std::path::PathBuf;

use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::library::{self, MediaKind, PAGE, Saved};
use crate::editor::{Annotation, Area, Look, Point, Shape};
use crate::paint::{self, Fonts, color_rgb, fill, fill_area, polyline, stroke};
use crate::render::{self, contrast, draw_tool_icon, rounded};
use crate::settings::*;
use crate::update::{CURRENT_VERSION, UpdateState};

pub const WIDTH: f32 = 920.0;
pub const HEIGHT: f32 = 660.0;

// Cỡ chữ (đơn vị px ở DPI 100%, đã tăng +1px để dễ đọc).
const TEXT: f32 = 16.0;
const TITLE: f32 = 17.0;
const NOTE: f32 = 14.0;
/// Bán kính núm kéo của thanh trượt.
const KNOB: f32 = 9.0;
const FOOTER: f32 = HEIGHT - 64.0;

/// Màu nền chính của cửa sổ cài đặt (ngả nhẹ theo màu chủ đạo, dùng chung với thanh tiêu đề Windows 11).
pub fn window_bg(dark: bool, accent: Rgb) -> Rgb {
    if dark {
        paint::mix((20, 21, 27), accent, 0.075)
    } else {
        paint::mix((240, 241, 245), accent, 0.055)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tab {
    Tools,
    Appearance,
    Shortcuts,
    General,
    Library,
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

/// Các giá trị chỉnh bằng thanh trượt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SliderId {
    Dim,
    LineWidth(usize),
    TextSize(usize),
    ToolWidth(Tool),
    CommonWidth,
}

impl SliderId {
    /// (nhỏ nhất, lớn nhất, bước).
    pub fn range(self) -> (u32, u32, u32) {
        match self {
            SliderId::Dim => (0, DIM_MAX, DIM_STEP),
            SliderId::LineWidth(_) => (LINE_WIDTH_RANGE.0, LINE_WIDTH_RANGE.1, 1),
            SliderId::TextSize(_) => (TEXT_SIZE_RANGE.0, TEXT_SIZE_RANGE.1, 1),
            SliderId::ToolWidth(_) | SliderId::CommonWidth => (0, 2, 1),
        }
    }

    pub fn get(self, s: &Settings) -> u32 {
        match self {
            SliderId::Dim => s.dim,
            SliderId::LineWidth(i) => s.line_widths[i],
            SliderId::TextSize(i) => s.text_sizes[i],
            SliderId::ToolWidth(tool) => s.tools[tool.index()].width as u32,
            SliderId::CommonWidth => s.common_width as u32,
        }
    }

    /// Gán giá trị (kẹp vào khoảng cho phép); trả về true nếu có thay đổi.
    pub fn set(self, s: &mut Settings, value: u32) -> bool {
        let (low, high, _) = self.range();
        let value = value.clamp(low, high);
        let changed = self.get(s) != value;
        match self {
            SliderId::Dim => s.dim = value,
            SliderId::LineWidth(i) => s.line_widths[i] = value,
            SliderId::TextSize(i) => s.text_sizes[i] = value,
            SliderId::ToolWidth(tool) => s.tools[tool.index()].width = value as usize,
            SliderId::CommonWidth => s.common_width = value as usize,
        }
        changed
    }

    /// Giá trị (đã làm tròn theo bước) tại hoành độ `x` của thanh trượt `a`.
    pub fn value_at(self, a: Area, x: f32) -> u32 {
        let (low, high, step) = self.range();
        let ratio = ((x - a.left - KNOB) / (a.width() - 2.0 * KNOB)).clamp(0.0, 1.0);
        let steps = (ratio * (high - low) as f32 / step as f32).round() as u32;
        (low + steps * step).min(high)
    }

    fn ratio(self, s: &Settings) -> f32 {
        let (low, high, _) = self.range();
        (self.get(s).saturating_sub(low)) as f32 / (high - low) as f32
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Tab(Tab),
    ToggleDark,
    Theme(Theme),
    AccentPreset(Rgb),
    Color(ColorTarget),
    Slide(SliderId),
    AddColor,
    RemoveColor(usize),
    ToolStyle(Tool, usize),
    Separate,
    Font(usize),
    Record(Slot),
    UseWinShiftS,
    Autostart,
    DefaultTool(Tool),
    ChooseFolder,
    ClearFolder,
    OpenFolder,
    /// Thư mục tháng trên trang đang xem.
    LibraryFolder(usize),
    /// Quay lại danh sách thư mục tháng.
    LibraryBack,
    /// Ảnh/video thứ mấy trên trang đang xem.
    Image(usize),
    Page(i32),
    AskSaveLocation,
    SaveOnCopy,
    AutoCopy,
    RememberSelection,
    RecordFps(u32),
    CheckUpdate,
    InstallUpdate,
    Reset,
    CaptureNow,
    Close,
}

/// Việc cần lớp hệ điều hành làm sau một cú bấm.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    None,
    Changed,
    PickColor(ColorTarget),
    ChooseFolder,
    OpenFolder,
    OpenImage(PathBuf),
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
    hover_border: Rgb,
    preview_bg: Rgb,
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
            let surface = paint::mix((28, 29, 36), accent, 0.055);
            let control = paint::mix((40, 41, 51), accent, 0.065);
            let selected_bg = paint::mix(surface, accent, 0.24);
            let banner_bg = paint::mix(surface, accent, 0.20);
            let accent_text = paint::text_on_bg(accent, selected_bg, true, 5.2);
            UiPalette {
                bg: window_bg(true, accent),
                surface,
                row_alt: paint::mix((33, 34, 43), accent, 0.060),
                control,
                control_pressed: paint::mix((31, 32, 41), accent, 0.08),
                border: paint::mix((54, 56, 70), accent, 0.11),
                control_border: paint::mix((104, 108, 128), accent, 0.08),
                hover_border: paint::mix((142, 146, 168), accent, 0.16),
                preview_bg: paint::mix((34, 35, 44), accent, 0.05),
                text: paint::mix((240, 241, 246), accent, 0.03),
                muted: paint::mix((158, 162, 178), accent, 0.04),
                error_text: (252, 165, 165),
                accent_fill: accent,
                accent_fg,
                accent_text,
                selected_bg,
                hover: paint::mix(surface, (255, 255, 255), 0.06),
                hover_control: paint::mix(control, (255, 255, 255), 0.08),
                primary_hover: shift_primary(0.10),
                primary_active: shift_primary(0.20),
                banner_bg,
            }
        } else {
            let surface = paint::mix((248, 248, 252), accent, 0.032);
            let control = paint::mix((232, 234, 242), accent, 0.050);
            let selected_bg = paint::mix(surface, accent, 0.12);
            let banner_bg = paint::mix(surface, accent, 0.10);
            let accent_text = paint::text_on_bg(accent, selected_bg, false, 5.2);
            UiPalette {
                bg: window_bg(false, accent),
                surface,
                row_alt: paint::mix((242, 243, 248), accent, 0.040),
                control,
                control_pressed: paint::mix((218, 221, 232), accent, 0.065),
                border: paint::mix((208, 212, 224), accent, 0.10),
                control_border: paint::mix((130, 136, 156), accent, 0.08),
                hover_border: paint::mix((98, 104, 126), accent, 0.18),
                preview_bg: paint::mix((246, 247, 251), accent, 0.035),
                text: paint::mix((20, 21, 28), accent, 0.045),
                muted: paint::mix((82, 86, 100), accent, 0.045),
                error_text: (185, 28, 28),
                accent_fill: accent,
                accent_fg,
                accent_text,
                selected_bg,
                hover: paint::mix(surface, (0, 0, 0), 0.045),
                hover_control: paint::mix(control, (0, 0, 0), 0.06),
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
    /// Nút chọn kiểu: hình minh hoạ vẽ bằng đúng bộ vẽ của app, kèm tên.
    StyleOption { tool: Tool, style: usize, selected: bool },
    Preview(Preview),
    /// Thẻ thư mục tháng/năm trên trang đang xem.
    FolderCard(usize),
    /// Ô ảnh đã lưu, đánh số trong trang.
    Thumbnail(usize),
    Button(&'static str),
    PrimaryButton(&'static str),
    DisabledButton(&'static str),
    Toggle { text: &'static str, checked: bool, disabled: bool },
    Field { text: String, active: bool },
    Slider { ratio: f32, knob: bool, stops: u32 },
    Banner(String),
    HexLabel(Rgb),
    Rule,
}

/// Ô xem trước kết quả.
#[derive(Clone, Copy)]
enum Preview {
    Tool { tool: Tool, look: Look },
    LineWidth(u32),
    TextSize(u32),
    Dim(u32),
}

struct Thumb {
    saved: Saved,
    /// None: file hỏng hoặc quá lớn.
    image: Option<Pixmap>,
}

/// Thư viện ảnh/video của thư mục lưu nhanh (mặc định xem theo thư mục tháng/năm).
#[derive(Default)]
struct Gallery {
    folders: Vec<library::MonthGroup>,
    open_folder: Option<String>,
    files: Vec<Saved>,
    page: usize,
    thumbs: Vec<Thumb>,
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
    pub dragging: Option<SliderId>,
    pub update: UpdateState,
    gallery: Gallery,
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
    fn text_widget(&mut self, x: f32, y: f32, w: f32, h: f32, text: impl Into<String>, bold: bool, muted: bool, error: bool, size: f32) {
        self.add(x, y, w, h, None, Kind::Label { text: text.into(), bold, muted, error, size });
    }
    fn label(&mut self, x: f32, y: f32, text: impl Into<String>) {
        self.text_widget(x, y, 0.0, 32.0, text, false, false, false, TEXT);
    }
    fn title(&mut self, x: f32, y: f32, text: impl Into<String>) {
        self.text_widget(x, y, 0.0, 28.0, text, true, false, false, TITLE);
    }
    fn note(&mut self, x: f32, y: f32, text: impl Into<String>) {
        self.text_widget(x, y, 0.0, 24.0, text, false, true, false, NOTE);
    }
    fn title_w(&mut self, x: f32, y: f32, w: f32, text: impl Into<String>) {
        self.text_widget(x, y, w, 28.0, text, true, false, false, TITLE);
    }
    fn note_w(&mut self, x: f32, y: f32, w: f32, text: impl Into<String>) {
        self.text_widget(x, y, w, 24.0, text, false, true, false, NOTE);
    }
    fn error_w(&mut self, x: f32, y: f32, w: f32, text: impl Into<String>) {
        self.text_widget(x, y, w, 24.0, text, true, false, true, NOTE);
    }
    fn segment(&mut self, x: f32, y: f32, w: f32, text: impl Into<String>, selected: bool, hit: Hit) {
        self.add(x, y, w, 32.0, Some(hit), Kind::Segment { text: text.into(), selected });
    }
    fn slider(&mut self, x: f32, y: f32, w: f32, id: SliderId, s: &Settings) {
        let (low, high, step) = id.range();
        let count = (high - low) / step + 1;
        // Chỉ vẽ vạch nấc khi số nấc đủ thưa để nhìn được.
        let stops = if count <= 20 { count } else { 0 };
        self.add(x, y, w, 32.0, Some(Hit::Slide(id)), Kind::Slider { ratio: id.ratio(s), knob: true, stops });
    }
    fn preview(&mut self, x: f32, y: f32, w: f32, h: f32, preview: Preview) {
        self.add(x, y, w, h, None, Kind::Preview(preview));
    }
    fn swatch(&mut self, x: f32, y: f32, c: Rgb, selected: bool, hit: Hit) {
        self.add(x, y, 32.0, 32.0, Some(hit), Kind::Swatch { color: c, selected });
    }
    fn toggle(&mut self, x: f32, y: f32, w: f32, text: &'static str, checked: bool, disabled: bool, hit: Hit) {
        self.add(x, y, w, 32.0, Some(hit), Kind::Toggle { text, checked, disabled });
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
            dragging: None,
            update: UpdateState::Idle,
            gallery: Gallery::default(),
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
            (Tab::Library, "Lưu ảnh"),
        ];
        for (i, (tab, text)) in tabs.into_iter().enumerate() {
            let selected = tab == self.tab;
            b.add(16.0 + i as f32 * 140.0, 4.0, 136.0, 52.0, Some(Hit::Tab(tab)), Kind::Tab { text, selected });
        }
        b.add(800.0, 12.0, 104.0, 32.0, Some(Hit::ToggleDark), Kind::ThemeToggle { dark });
        b.rule(0.0, 55.0, WIDTH);

        match self.tab {
            Tab::Tools => Self::tools(&mut b, s),
            Tab::Appearance => Self::appearance(&mut b, s),
            Tab::Shortcuts => self.shortcuts(&mut b, s),
            Tab::General => self.general(&mut b, s),
            Tab::Library => self.library(&mut b, s),
        }

        // Thanh chân trang (h = 64px).
        b.add(0.0, FOOTER, WIDTH, HEIGHT - FOOTER, None, Kind::Bar);
        b.rule(0.0, FOOTER, WIDTH);
        b.note(16.0, FOOTER + 20.0, "Tự động lưu · Áp dụng ngay");
        if !matches!(self.tab, Tab::General | Tab::Library) {
            b.add(492.0, FOOTER + 14.0, 200.0, 36.0, Some(Hit::Reset), Kind::Button("Khôi phục mặc định"));
        }
        b.add(700.0, FOOTER + 14.0, 116.0, 36.0, Some(Hit::CaptureNow), Kind::PrimaryButton("Chụp ngay"));
        b.add(824.0, FOOTER + 14.0, 80.0, 36.0, Some(Hit::Close), Kind::Button("Đóng"));
        b.0
    }

    fn tools(b: &mut Builder, s: &Settings) {
        let separate = s.separate_tool_colors;
        b.card(16.0, 64.0, 888.0, 482.0);
        b.title(32.0, 72.0, "Công cụ");
        if separate {
            b.title(182.0, 72.0, "Màu");
            b.title(232.0, 72.0, "Độ dày / cỡ");
            b.title(434.0, 72.0, "Kiểu");
            b.title(742.0, 72.0, "Xem trước");
        } else {
            b.title(220.0, 72.0, "Kiểu");
            b.title(620.0, 72.0, "Xem trước");
        }
        b.rule(32.0, 102.0, 856.0);

        for (row, tool) in Tool::ALL.into_iter().skip(1).enumerate() {
            let y = 108.0 + row as f32 * 48.0;
            if row % 2 == 0 {
                b.row_bg(24.0, y, 872.0, 46.0);
            }
            let setting = s.tools[tool.index()];
            let level = if separate { setting.width } else { s.common_width };
            let color = if separate { setting.color } else { s.common_color };
            b.add(32.0, y + 13.0, 20.0, 20.0, None, Kind::ToolIcon(tool));
            let label_w = if separate { 116.0 } else { 150.0 };
            b.text_widget(60.0, y + 7.0, label_w, 32.0, tool.name(), false, false, false, TEXT);
            // "Làm mờ" chỉ dùng màu khi che đặc.
            let has_color = tool != Tool::Pixelate || setting.style == 1;
            let (style_x, style_w, style_step, preview_x, preview_w) = if separate {
                if has_color {
                    b.swatch(182.0, y + 7.0, setting.color, false, Hit::Color(ColorTarget::Tool(tool)));
                }
                b.slider(224.0, y + 7.0, 138.0, SliderId::ToolWidth(tool), s);
                b.text_widget(370.0, y + 7.0, 56.0, 32.0, level_name(tool, level), false, false, false, TEXT);
                (434.0, 56.0, 60.0, 742.0, 146.0)
            } else {
                (220.0, 70.0, 76.0, 620.0, 268.0)
            };
            for (i, _) in tool.styles().iter().enumerate() {
                b.add(
                    style_x + i as f32 * style_step,
                    y + 1.0,
                    style_w,
                    44.0,
                    Some(Hit::ToolStyle(tool, i)),
                    Kind::StyleOption { tool, style: i, selected: setting.style == i },
                );
            }
            let look = Look {
                color,
                level,
                line: s.line_widths[level] as f32,
                text_size: s.text_sizes[level] as f32,
                style: setting.style,
            };
            b.preview(preview_x, y + 3.0, preview_w, 40.0, Preview::Tool { tool, look });
        }

        b.card(16.0, 552.0, 888.0, 40.0);
        if separate {
            b.toggle(32.0, 556.0, 460.0, "Mỗi công cụ dùng màu & độ dày riêng", true, false, Hit::Separate);
        } else {
            b.toggle(32.0, 556.0, 250.0, "Màu & độ dày riêng", false, false, Hit::Separate);
            b.label(318.0, 556.0, "Dùng chung:");
            b.swatch(426.0, 556.0, s.common_color, false, Hit::Color(ColorTarget::Common));
            b.slider(472.0, 556.0, 200.0, SliderId::CommonWidth, s);
            b.label(684.0, 556.0, level_name(Tool::Pen, s.common_width));
        }
    }

    fn appearance(b: &mut Builder, s: &Settings) {
        // Thẻ 1: Giao diện, màu nhấn, độ tối nền kèm ảnh xem trước.
        b.card(16.0, 64.0, 888.0, 168.0);
        b.label(32.0, 76.0, "Chế độ giao diện");
        for (i, theme) in Theme::ALL.into_iter().enumerate() {
            b.segment(248.0 + i as f32 * 156.0, 76.0, 150.0, theme.label(), s.theme == theme, Hit::Theme(theme));
        }

        b.label(32.0, 128.0, "Màu nhấn chính");
        for (i, (_, preset)) in ACCENT_PRESETS.iter().enumerate() {
            b.swatch(248.0 + i as f32 * 40.0, 128.0, *preset, s.accent == *preset, Hit::AccentPreset(*preset));
        }
        b.add(452.0, 136.0, 1.0, 16.0, None, Kind::Rule);
        b.swatch(468.0, 128.0, s.accent, false, Hit::Color(ColorTarget::Accent));
        b.add(508.0, 128.0, 92.0, 32.0, None, Kind::HexLabel(s.accent));
        b.note(248.0, 162.0, "Ô cuối cùng: chọn màu tuỳ ý.");

        b.label(32.0, 188.0, "Độ tối ngoài vùng chọn");
        b.slider(248.0, 188.0, 300.0, SliderId::Dim, s);
        b.label(560.0, 188.0, format!("{}%", s.dim));
        b.preview(664.0, 120.0, 224.0, 104.0, Preview::Dim(s.dim));

        // Thẻ 2: Bảng màu trên thanh công cụ, thêm/bớt được.
        b.card(16.0, 240.0, 888.0, 120.0);
        b.title(32.0, 248.0, format!("Bảng màu trên thanh công cụ ({}/{PALETTE_MAX})", s.palette.len()));
        let removable = s.palette.len() > PALETTE_MIN;
        for (i, c) in s.palette.iter().enumerate() {
            let x = 32.0 + i as f32 * 44.0;
            b.swatch(x, 284.0, *c, false, Hit::Color(ColorTarget::Palette(i)));
            if removable {
                b.add(x + 4.0, 322.0, 24.0, 24.0, Some(Hit::RemoveColor(i)), Kind::Button("×"));
            }
        }
        if s.palette.len() < PALETTE_MAX {
            b.add(32.0 + s.palette.len() as f32 * 44.0, 284.0, 32.0, 32.0, Some(Hit::AddColor), Kind::Button("+"));
        }
        b.note(600.0, 280.0, "Bấm ô màu để đổi màu.");
        b.note(600.0, 302.0, "× để bớt, + để thêm.");

        // Thẻ 3 và 4: ba mức nét và ba mức cỡ chữ, mỗi mức một thanh trượt kèm xem trước.
        for (x, title) in [(16.0, "Độ dày nét (px)"), (464.0, "Cỡ chữ (px)")] {
            b.card(x, 368.0, 440.0, 160.0);
            b.title(x + 16.0, 376.0, title);
        }
        for i in 0..3 {
            let y = 408.0 + i as f32 * 38.0;
            b.label(32.0, y, ["Mảnh", "Vừa", "Đậm"][i]);
            b.slider(80.0, y, 196.0, SliderId::LineWidth(i), s);
            b.label(284.0, y, s.line_widths[i].to_string());
            b.preview(316.0, y - 2.0, 128.0, 36.0, Preview::LineWidth(s.line_widths[i]));

            b.label(480.0, y, ["Nhỏ", "Vừa", "Lớn"][i]);
            b.slider(528.0, y, 196.0, SliderId::TextSize(i), s);
            b.label(732.0, y, s.text_sizes[i].to_string());
            b.preview(764.0, y - 2.0, 128.0, 36.0, Preview::TextSize(s.text_sizes[i]));
        }

        b.card(16.0, 536.0, 888.0, 52.0);
        b.title(32.0, 548.0, "Font của công cụ Chữ");
        for (i, (name, _)) in FONTS.into_iter().enumerate() {
            b.segment(232.0 + i as f32 * 166.0, 546.0, 158.0, name, s.font == i, Hit::Font(i));
        }
    }

    fn field(&self, b: &mut Builder, x: f32, y: f32, width: f32, height: f32, slot: Slot, value: Hotkey) {
        let active = self.recording == Some(slot);
        let text = if active { "Nhấn phím…".to_string() } else { value.label() };
        b.add(x, y, width, height, Some(Hit::Record(slot)), Kind::Field { text, active });
    }

    fn shortcuts(&self, b: &mut Builder, s: &Settings) {
        b.card(16.0, 64.0, 888.0, 126.0);
        b.title(32.0, 72.0, "Chụp màn hình (tự ưu tiên cao hơn Windows qua hook khi cần)");
        for i in 0..2 {
            let x = 32.0 + i as f32 * 436.0;
            b.label(x, 106.0, format!("Phím {}", i + 1));
            self.field(b, x + 136.0, 108.0, 260.0, 28.0, Slot::Capture(i), s.capture_hotkeys[i]);
        }
        b.toggle(
            32.0,
            148.0,
            640.0,
            "Đặt Win+Shift+S làm phím chụp mặc định (ưu tiên hơn Snip & Sketch)",
            s.capture_hotkeys.contains(&Hotkey::WIN_SHIFT_S),
            false,
            Hit::UseWinShiftS,
        );

        b.card(16.0, 198.0, 888.0, 314.0);
        b.title(32.0, 204.0, "Khi đang chụp");
        for (i, command) in Command::all().into_iter().enumerate() {
            let x = 32.0 + (i / 9) as f32 * 436.0;
            let y = 236.0 + (i % 9) as f32 * 30.0;
            b.text_widget(x, y, 130.0, 26.0, command.name(), false, false, false, TEXT);
            self.field(b, x + 136.0, y, 260.0, 26.0, Slot::Binding(command), s.bindings[command.index()]);
        }

        if !self.message.is_empty() {
            b.add(16.0, 518.0, 888.0, 30.0, None, Kind::Banner(self.message.clone()));
            b.note(20.0, 556.0, "Giữ Ctrl: kính lúp/canh 1px · Ctrl+Kéo: nhân bản · Alt+P: tạm dừng quay.");
        } else {
            b.note(20.0, 520.0, "Bấm vào ô rồi nhấn tổ hợp phím (kể cả Win+Shift+S, PrtSc). Backspace: bỏ gán · Esc: huỷ.");
            b.note(20.0, 552.0, "Giữ Ctrl: kính lúp & đi chậm · Ctrl+Kéo: nhân bản hình · Alt+P: tạm dừng quay · Ctrl+Enter: chép ngay.");
        }
    }

    fn general(&self, b: &mut Builder, s: &Settings) {
        b.card(16.0, 64.0, 888.0, 112.0);
        b.toggle(32.0, 72.0, 360.0, "Khởi động cùng Windows", self.autostart, false, Hit::Autostart);
        b.toggle(468.0, 72.0, 400.0, "Ghi nhớ vùng chọn lần trước", s.remember_selection, false, Hit::RememberSelection);
        b.toggle(32.0, 108.0, 700.0, "Tự động chép vào clipboard sau khi chụp và sau mỗi thao tác", s.auto_copy, false, Hit::AutoCopy);
        b.note(32.0, 146.0, "Bấm biểu tượng ở khay/taskbar để mở cài đặt · Chuột phải để chụp nhanh hoặc chụp sau 3 giây.");

        b.card(16.0, 184.0, 888.0, 116.0);
        b.title(32.0, 192.0, "Công cụ chọn sẵn khi chụp");
        for (i, tool) in Tool::ALL.into_iter().enumerate() {
            let x = 32.0 + (i % 5) as f32 * 172.0;
            let y = 224.0 + (i / 5) as f32 * 36.0;
            b.segment(x, y, 164.0, tool.name(), s.default_tool == tool, Hit::DefaultTool(tool));
        }

        // Thẻ 4: Phiên bản & tự động cập nhật.
        b.card(16.0, 308.0, 888.0, 72.0);
        let left_w = 640.0;
        let btn = (712.0, 326.0, 176.0, 36.0);
        match &self.update {
            UpdateState::Idle => {
                b.title_w(32.0, 314.0, left_w, format!("Phiên bản v{CURRENT_VERSION}"));
                b.note_w(32.0, 344.0, left_w, "Kiểm tra và cập nhật trực tiếp từ GitHub Releases.");
                b.add(btn.0, btn.1, btn.2, btn.3, Some(Hit::CheckUpdate), Kind::Button("Kiểm tra cập nhật"));
            }
            UpdateState::Checking => {
                b.title_w(32.0, 314.0, left_w, format!("Phiên bản v{CURRENT_VERSION}"));
                b.note_w(32.0, 344.0, left_w, "Đang kiểm tra bản cập nhật mới…");
                b.add(btn.0, btn.1, btn.2, btn.3, None, Kind::DisabledButton("Đang kiểm tra…"));
            }
            UpdateState::UpToDate => {
                b.title_w(32.0, 314.0, left_w, format!("Phiên bản v{CURRENT_VERSION}"));
                b.note_w(32.0, 344.0, left_w, "Bạn đang dùng phiên bản mới nhất.");
                b.add(btn.0, btn.1, btn.2, btn.3, Some(Hit::CheckUpdate), Kind::Button("Kiểm tra cập nhật"));
            }
            UpdateState::Available(info) => {
                b.title_w(32.0, 314.0, left_w, format!("Phiên bản v{CURRENT_VERSION} · Có bản mới v{}", info.version));
                b.note_w(32.0, 344.0, left_w, "Bấm Cập nhật ngay để tải và tự khởi động lại.");
                b.add(btn.0, btn.1, btn.2, btn.3, Some(Hit::InstallUpdate), Kind::PrimaryButton("Cập nhật ngay"));
            }
            UpdateState::Downloading { version, percent } => {
                b.title_w(32.0, 314.0, left_w, format!("Đang tải Chụp Nhanh v{version}… {percent}%"));
                let ratio = (*percent as f32 / 100.0).clamp(0.0, 1.0);
                b.add(32.0, 350.0, left_w, 12.0, None, Kind::Slider { ratio, knob: false, stops: 0 });
                b.add(btn.0, btn.1, btn.2, btn.3, None, Kind::DisabledButton("Đang tải…"));
            }
            UpdateState::Installing { version } => {
                b.title_w(32.0, 314.0, left_w, format!("Đang cài đặt v{version}…"));
                b.note_w(32.0, 344.0, left_w, "Ứng dụng sẽ tự khởi động lại sau giây lát.");
                b.add(btn.0, btn.1, btn.2, btn.3, None, Kind::DisabledButton("Đang cài đặt…"));
            }
            UpdateState::Error(msg) => {
                b.title_w(32.0, 314.0, left_w, format!("Phiên bản v{CURRENT_VERSION}"));
                b.error_w(32.0, 344.0, left_w, msg.as_str());
                b.add(btn.0, btn.1, btn.2, btn.3, Some(Hit::CheckUpdate), Kind::Button("Kiểm tra lại"));
            }
        }

        // Thẻ 5: Cấu hình quay video MP4.
        b.card(16.0, 388.0, 888.0, 64.0);
        b.title(32.0, 406.0, "Quay video (MP4)");
        b.label(210.0, 404.0, "Tốc độ khung hình:");
        b.segment(380.0, 404.0, 120.0, "30 fps", s.record_fps == 30, Hit::RecordFps(30));
        b.segment(512.0, 404.0, 120.0, "60 fps", s.record_fps == 60, Hit::RecordFps(60));
        b.note(650.0, 408.0, "Alt+P: tạm dừng/quay tiếp");

        if !self.message.is_empty() {
            b.add(16.0, 460.0, 888.0, 32.0, None, Kind::Banner(self.message.clone()));
        }
    }

    fn library(&self, b: &mut Builder, s: &Settings) {
        b.card(16.0, 64.0, 888.0, 140.0);
        b.title(32.0, 70.0, "Thư mục lưu nhanh");
        let folder = if s.save_folder.is_empty() { "Chưa chọn".to_string() } else { s.save_folder.clone() };
        b.add(32.0, 102.0, 640.0, 32.0, None, Kind::Field { text: folder, active: false });
        b.add(680.0, 102.0, 112.0, 32.0, Some(Hit::ChooseFolder), Kind::Button("Chọn…"));
        b.add(800.0, 102.0, 88.0, 32.0, Some(Hit::ClearFolder), Kind::Button("Bỏ"));
        b.note(32.0, 138.0, "Nút Lưu ghi thẳng PNG/MP4 vào đây, mỗi tháng một thư mục con (ví dụ 2027-01).");
        b.toggle(32.0, 166.0, 380.0, "Tự lưu một bản khi sao chép", s.save_on_copy, s.save_folder.is_empty(), Hit::SaveOnCopy);
        b.toggle(436.0, 166.0, 440.0, "Hỏi nơi lưu mỗi lần bấm Lưu", s.ask_save_location, false, Hit::AskSaveLocation);

        b.card(16.0, 212.0, 888.0, 376.0);
        if let Some(open_key) = &self.gallery.open_folder {
            let group = self.gallery.folders.iter().find(|g| g.key == *open_key);
            let label = group.map(|g| g.label.clone()).unwrap_or_else(|| library::format_month_label(open_key));
            let total_bytes: u64 = self.gallery.files.iter().map(|f| f.size).sum();
            let total = self.gallery.files.len();
            b.add(32.0, 220.0, 112.0, 32.0, Some(Hit::LibraryBack), Kind::Button("← Quay lại"));
            let header = format!("{label} ({total} tệp · {})", library::format_size(total_bytes));
            b.title_w(156.0, 222.0, 416.0, header);
            let pages = total.div_ceil(PAGE).max(1);
            if pages > 1 {
                b.add(580.0, 220.0, 32.0, 32.0, Some(Hit::Page(-1)), Kind::Button("‹"));
                b.text_widget(620.0, 220.0, 72.0, 32.0, format!("{}/{pages}", self.gallery.page + 1), false, true, false, NOTE);
                b.add(696.0, 220.0, 32.0, 32.0, Some(Hit::Page(1)), Kind::Button("›"));
            }
            if !s.save_folder.is_empty() {
                b.add(748.0, 220.0, 140.0, 32.0, Some(Hit::OpenFolder), Kind::Button("Mở thư mục"));
            }
            if self.gallery.thumbs.is_empty() {
                b.note(32.0, 272.0, "Thư mục này chưa có ảnh hoặc video nào.");
            }
            for (i, thumb) in self.gallery.thumbs.iter().enumerate() {
                let x = 32.0 + (i % 4) as f32 * 216.0;
                let y = 262.0 + (i / 4) as f32 * 160.0;
                b.add(x, y, 208.0, 112.0, Some(Hit::Image(i)), Kind::Thumbnail(i));
                let stem = thumb.saved.path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let kind_label = match thumb.saved.kind {
                    MediaKind::Image => "PNG",
                    MediaKind::Video => "MP4",
                };
                b.text_widget(x, y + 115.0, 208.0, 20.0, stem, false, false, false, 13.0);
                let meta = format!("{} · {kind_label}", library::format_size(thumb.saved.size));
                b.text_widget(x, y + 134.0, 208.0, 18.0, meta, false, true, false, 12.5);
            }
        } else {
            let total = self.gallery.folders.len();
            b.title(32.0, 222.0, format!("Thư mục theo tháng ({total})"));
            if self.message.is_empty() {
                b.note_w(268.0, 224.0, 304.0, "Bấm thư mục để xem ảnh & video");
            } else {
                b.note_w(268.0, 224.0, 304.0, self.message.clone());
            }
            let pages = total.div_ceil(PAGE).max(1);
            if pages > 1 {
                b.add(580.0, 220.0, 32.0, 32.0, Some(Hit::Page(-1)), Kind::Button("‹"));
                b.text_widget(620.0, 220.0, 72.0, 32.0, format!("{}/{pages}", self.gallery.page + 1), false, true, false, NOTE);
                b.add(696.0, 220.0, 32.0, 32.0, Some(Hit::Page(1)), Kind::Button("›"));
            }
            if !s.save_folder.is_empty() {
                b.add(748.0, 220.0, 140.0, 32.0, Some(Hit::OpenFolder), Kind::Button("Mở thư mục"));
            }
            if self.gallery.folders.is_empty() {
                let text = if s.save_folder.is_empty() {
                    "Chọn thư mục ở trên để lưu nhanh và xem lại ảnh/video tại đây."
                } else {
                    "Chưa có ảnh hoặc video nào trong thư mục này."
                };
                b.note(32.0, 272.0, text);
            }
            let start = self.gallery.page * PAGE;
            for i in 0..self.gallery.folders.len().saturating_sub(start).min(PAGE) {
                let x = 32.0 + (i % 4) as f32 * 216.0;
                let y = 264.0 + (i / 4) as f32 * 156.0;
                b.add(x, y, 208.0, 148.0, Some(Hit::LibraryFolder(i)), Kind::FolderCard(start + i));
            }
        }
    }

    /// Thư mục đang hiển thị ở tab Lưu ảnh (dùng cho nút "Mở thư mục").
    pub fn active_library_folder(&self, s: &Settings) -> PathBuf {
        if s.save_folder.is_empty() {
            return PathBuf::new();
        }
        match &self.gallery.open_folder {
            Some(key) if !key.is_empty() => PathBuf::from(&s.save_folder).join(key),
            _ => PathBuf::from(&s.save_folder),
        }
    }

    /// Đọc lại danh sách thư mục tháng hoặc tệp bên trong thư mục đang mở.
    pub fn refresh_library(&mut self, folder: &str) {
        let gallery = &mut self.gallery;
        gallery.folders = library::list_folders(folder);
        if let Some(open_key) = &gallery.open_folder
            && !gallery.folders.iter().any(|g| g.key == *open_key)
        {
            gallery.open_folder = None;
        }
        if let Some(open_key) = gallery.open_folder.clone() {
            gallery.files = library::list_in_folder(folder, &open_key);
            gallery.page = gallery.page.min(gallery.files.len().saturating_sub(1) / PAGE);
            let mut old = std::mem::take(&mut gallery.thumbs);
            gallery.thumbs = gallery.files.iter().skip(gallery.page * PAGE).take(PAGE).map(|saved| {
                match old.iter().position(|t| t.saved == *saved) {
                    Some(i) => old.swap_remove(i),
                    None => Thumb {
                        saved: saved.clone(),
                        image: if saved.kind == MediaKind::Image {
                            library::load(&saved.path).and_then(|full| library::shrink(&full))
                        } else {
                            None
                        },
                    },
                }
            }).collect();
        } else {
            gallery.files.clear();
            gallery.thumbs.clear();
            gallery.page = gallery.page.min(gallery.folders.len().saturating_sub(1) / PAGE);
        }
    }

    /// Đường dẫn và loại tệp (PNG/MP4) dưới con trỏ (cho chuột phải).
    pub fn media_at(&self, s: &Settings, p: Point) -> Option<(PathBuf, MediaKind)> {
        match self.hit_at(s, p) {
            Some(Hit::Image(i)) => self.gallery.thumbs.get(i).map(|t| (t.saved.path.clone(), t.saved.kind)),
            _ => None,
        }
    }

    /// Đường dẫn của ảnh nằm dưới con trỏ (cho chuột phải).
    pub fn image_at(&self, s: &Settings, p: Point) -> Option<PathBuf> {
        self.media_at(s, p).map(|(path, _)| path)
    }

    pub fn hit_at(&self, s: &Settings, p: Point) -> Option<Hit> {
        self.layout(s).iter().rev().find(|w| w.area.contains(p)).and_then(|w| w.hit)
    }

    fn slider_area(&self, s: &Settings, id: SliderId) -> Option<Area> {
        self.layout(s).into_iter().find(|w| w.hit == Some(Hit::Slide(id))).map(|w| w.area)
    }

    /// Nhấn chuột lên một thanh trượt thì bắt đầu kéo. Trả về false nếu không trúng thanh nào.
    pub fn press(&mut self, s: &mut Settings, p: Point) -> bool {
        let Some(Hit::Slide(id)) = self.hit_at(s, p) else { return false };
        self.recording = None;
        self.message.clear();
        self.dragging = Some(id);
        self.drag_to(s, p);
        true
    }

    /// Đang kéo thì cập nhật giá trị theo con trỏ (được phép ra ngoài thanh). Trả về true nếu đổi.
    pub fn drag_to(&mut self, s: &mut Settings, p: Point) -> bool {
        let Some(id) = self.dragging else { return false };
        let Some(area) = self.slider_area(s, id) else { return false };
        id.set(s, id.value_at(area, p.x))
    }

    /// Thả chuột. Trả về true nếu vừa kết thúc một lần kéo (cần lưu cấu hình).
    pub fn release(&mut self) -> bool {
        self.dragging.take().is_some()
    }

    /// Lăn chuột trên thanh trượt đang rê tới: nhích từng nấc.
    pub fn wheel(&mut self, s: &mut Settings, delta: i32) -> bool {
        let Some(Hit::Slide(id)) = self.hover else { return false };
        let (low, _, step) = id.range();
        let value = id.get(s);
        let next = match delta.signum() {
            1 => value + step,
            -1 => value.saturating_sub(step).max(low),
            _ => value,
        };
        id.set(s, next)
    }

    pub fn click(&mut self, hit: Option<Hit>, s: &mut Settings) -> Request {
        // Bấm ra ngoài ô đang ghi thì huỷ ghi.
        self.recording = None;
        self.message.clear();
        let Some(hit) = hit else { return Request::None };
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
            // Thanh trượt xử lý bằng `press`/`drag_to`/`release`.
            Hit::Slide(_) => return Request::None,
            Hit::AddColor => return Request::PickColor(ColorTarget::Palette(s.palette.len())),
            Hit::RemoveColor(i) => {
                if s.palette.len() <= PALETTE_MIN || i >= s.palette.len() {
                    return Request::None;
                }
                s.palette.remove(i);
            }
            Hit::ToolStyle(tool, style) => s.tools[tool.index()].style = style,
            Hit::Separate => s.separate_tool_colors = !s.separate_tool_colors,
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
            Hit::OpenFolder => return Request::OpenFolder,
            Hit::LibraryFolder(i) => {
                let idx = self.gallery.page * PAGE + i;
                if let Some(group) = self.gallery.folders.get(idx) {
                    self.gallery.open_folder = Some(group.key.clone());
                    self.gallery.page = 0;
                    self.refresh_library(&s.save_folder);
                }
                return Request::None;
            }
            Hit::LibraryBack => {
                self.gallery.open_folder = None;
                self.gallery.page = 0;
                self.refresh_library(&s.save_folder);
                return Request::None;
            }
            Hit::Image(i) => {
                return self.gallery.thumbs.get(i).map_or(Request::None, |t| Request::OpenImage(t.saved.path.clone()));
            }
            Hit::Page(delta) => {
                let count = if self.gallery.open_folder.is_some() {
                    self.gallery.files.len()
                } else {
                    self.gallery.folders.len()
                };
                let last = count.saturating_sub(1) / PAGE;
                self.gallery.page = (self.gallery.page as i32 + delta).clamp(0, last as i32) as usize;
                return Request::None;
            }
            Hit::ClearFolder => {
                s.save_folder.clear();
                s.save_on_copy = false;
                self.gallery.open_folder = None;
                self.gallery.folders.clear();
                self.gallery.files.clear();
                self.gallery.thumbs.clear();
                self.gallery.page = 0;
            }
            Hit::AskSaveLocation => s.ask_save_location = !s.ask_save_location,
            Hit::SaveOnCopy => {
                if s.save_folder.is_empty() {
                    self.message = "Chọn thư mục lưu nhanh trước.".into();
                    return Request::None;
                }
                s.save_on_copy = !s.save_on_copy;
            }
            Hit::AutoCopy => s.auto_copy = !s.auto_copy,
            Hit::RememberSelection => s.remember_selection = !s.remember_selection,
            Hit::RecordFps(fps) => s.record_fps = if fps == 30 { 30 } else { 60 },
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
            Tab::General | Tab::Library => {}
        }
    }

    pub fn set_color(s: &mut Settings, target: ColorTarget, c: Rgb) {
        match target {
            ColorTarget::Tool(tool) => s.tools[tool.index()].color = c,
            ColorTarget::Common => s.common_color = c,
            // Chỉ số bằng độ dài bảng nghĩa là thêm ô mới.
            ColorTarget::Palette(i) => {
                if i < s.palette.len() {
                    s.palette[i] = c;
                } else if s.palette.len() < PALETTE_MAX {
                    s.palette.push(c);
                }
            }
            ColorTarget::Accent => s.accent = c,
        }
    }

    pub fn color_of(s: &Settings, target: ColorTarget) -> Rgb {
        match target {
            ColorTarget::Tool(tool) => s.tools[tool.index()].color,
            ColorTarget::Common => s.common_color,
            ColorTarget::Palette(i) => s.palette.get(i).copied().unwrap_or(s.accent),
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
            let size = TEXT * scale;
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
                    centered(target, font, 16.5 * scale, text, rgb);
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
                    let bd = if pressed {
                        accent_text_c
                    } else if hovered {
                        color_rgb(pal.hover_border, 255)
                    } else {
                        ctrl_border
                    };
                    boxed(target, bg, 16.0, 1.0, bd);
                    let label = if *is_dark { "Tối" } else { "Sáng" };
                    let lsize = 15.0 * scale;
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
                            let tick = [p(9.5, 16.5), p(14.0, 21.0), p(22.5, 11.5)];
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
                        (false, false, true) => (pal.hover, pal.text, color_rgb(pal.hover_border, 255), 1.0),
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
                    let bd = if pressed {
                        accent_text_c
                    } else if hovered {
                        color_rgb(pal.hover_border, 255)
                    } else {
                        ctrl_border
                    };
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
                Kind::Slider { ratio, knob, stops } => {
                    let ratio = ratio.clamp(0.0, 1.0);
                    let track_h = 6.0 * scale;
                    let cy = (a.top + a.bottom) / 2.0;
                    let knob_r = KNOB * scale;
                    // Thanh có núm thì chừa hai đầu đúng bằng bán kính núm, khớp với `SliderId::value_at`.
                    let inset = if *knob { knob_r } else { 0.0 };
                    let (from, to) = (a.left + inset, a.right - inset);
                    let track = Area { left: from, top: cy - track_h / 2.0, right: to, bottom: cy + track_h / 2.0 };
                    fill(target, rounded(track, track_h / 2.0), color_rgb(pal.control, 255));
                    stroke(target, rounded(track, track_h / 2.0), scale, ctrl_border);
                    let at = from + (to - from) * ratio;
                    if ratio > 0.0 {
                        let active = Area { right: at.max(from + track_h), ..track };
                        fill(target, rounded(active, track_h / 2.0), accent_c);
                    }
                    for k in 0..*stops {
                        let x = from + (to - from) * k as f32 / (*stops - 1).max(1) as f32;
                        fill(target, paint::circle(Point { x, y: cy }, 2.0 * scale), ctrl_border);
                    }
                    if *knob {
                        let active = hovered || pressed || w.hit == self.dragging.map(Hit::Slide);
                        let r = if active { knob_r } else { knob_r - scale };
                        fill(target, paint::circle(Point { x: at, y: cy }, r), color_rgb(pal.surface, 255));
                        stroke(target, paint::circle(Point { x: at, y: cy }, r - scale), 2.5 * scale, accent_text_c);
                    }
                }
                Kind::StyleOption { tool, style, selected } => {
                    let (bg, rgb, bd, sw) = if *selected {
                        (pal.selected_bg, pal.accent_text, accent_text_c, 1.6)
                    } else if hovered || pressed {
                        (pal.hover_control, pal.text, color_rgb(pal.hover_border, 255), 1.0)
                    } else {
                        (pal.control, pal.text, border_c, 1.0)
                    };
                    boxed(target, bg, 6.0, sw, bd);
                    let (pw, ph) = (a.width() - 12.0 * scale, 23.0 * scale);
                    if pw >= 1.0 && ph >= 1.0
                        && let Some(mut icon) = Pixmap::new(pw as u32, ph as u32)
                    {
                        icon.fill(color_rgb(bg, 255));
                        draw_sample(&mut icon, fonts, *tool, style_look(*style, rgb), scale, bg, true);
                        blit_at(target, &icon, a.left + 6.0 * scale, a.top + 3.0 * scale);
                    }
                    let font = if *selected { &fonts.bold } else { &fonts.regular };
                    let mut fsz = 12.5 * scale;
                    let text = tool.styles()[*style];
                    let room = a.width() - 6.0 * scale;
                    let wide = paint::text_width(font, fsz, text);
                    if wide > room {
                        fsz *= room / wide;
                    }
                    let x = a.left + (a.width() - paint::text_width(font, fsz, text)) / 2.0;
                    paint::text(target, font, fsz, x, a.top + 26.5 * scale, text, rgb);
                }
                Kind::Preview(preview) => {
                    if let Some(mut image) = render_preview(*preview, fonts, &pal, a.width() as u32, a.height() as u32, scale) {
                        round_corners(&mut image, 6.0 * scale);
                        blit_at(target, &image, a.left, a.top);
                    }
                    stroke(target, rounded(a, 6.0 * scale), scale, border_c);
                }
                Kind::FolderCard(idx) => {
                    let Some(group) = self.gallery.folders.get(*idx) else {
                        boxed(target, pal.control, 8.0, 1.0, border_c);
                        continue;
                    };
                    let bg = if pressed {
                        pal.control_pressed
                    } else if hovered {
                        pal.hover_control
                    } else {
                        pal.control
                    };
                    let (bd, sw) = if hovered || pressed { (accent_text_c, 1.6) } else { (border_c, 1.0) };
                    boxed(target, bg, 8.0, sw, bd);

                    // Biểu tượng thư mục vector theo màu nhấn.
                    let folder_back = paint::mix(pal.accent_fill, pal.surface, if dark { 0.28 } else { 0.22 });
                    let folder_front = paint::mix(pal.accent_fill, (255, 255, 255), if dark { 0.04 } else { 0.0 });
                    let tab = Area {
                        left: a.left + 16.0 * scale,
                        top: a.top + 18.0 * scale,
                        right: a.left + 40.0 * scale,
                        bottom: a.top + 30.0 * scale,
                    };
                    let back = Area {
                        left: a.left + 16.0 * scale,
                        top: a.top + 24.0 * scale,
                        right: a.left + 68.0 * scale,
                        bottom: a.top + 62.0 * scale,
                    };
                    let sheet = Area {
                        left: a.left + 21.0 * scale,
                        top: a.top + 28.0 * scale,
                        right: a.left + 63.0 * scale,
                        bottom: a.top + 42.0 * scale,
                    };
                    let front = Area {
                        left: a.left + 16.0 * scale,
                        top: a.top + 32.0 * scale,
                        right: a.left + 68.0 * scale,
                        bottom: a.top + 62.0 * scale,
                    };
                    fill(target, rounded(tab, 3.0 * scale), color_rgb(folder_back, 255));
                    fill(target, rounded(back, 5.0 * scale), color_rgb(folder_back, 255));
                    fill(target, rounded(sheet, 2.0 * scale), color_rgb(pal.surface, 220));
                    fill(target, rounded(front, 5.0 * scale), color_rgb(folder_front, 240));

                    // Nhãn dung lượng góc trên phải.
                    let size_label = library::format_size(group.total_bytes);
                    let ssz = 12.5 * scale;
                    let sw_txt = paint::text_width(&fonts.bold, ssz, &size_label);
                    let badge = Area {
                        left: a.right - sw_txt - 26.0 * scale,
                        top: a.top + 16.0 * scale,
                        right: a.right - 14.0 * scale,
                        bottom: a.top + 38.0 * scale,
                    };
                    fill(target, rounded(badge, 6.0 * scale), color_rgb(pal.surface, 255));
                    stroke(target, rounded(badge, 6.0 * scale), scale, border_c);
                    paint::text(
                        target,
                        &fonts.bold,
                        ssz,
                        badge.left + (badge.width() - sw_txt) / 2.0,
                        badge.top + (badge.height() - paint::line_height(&fonts.bold, ssz)) / 2.0,
                        &size_label,
                        pal.text,
                    );

                    // Tên thư mục (Tháng MM/YYYY).
                    let title_sz = 16.0 * scale;
                    let mut label = group.label.clone();
                    let max_w = a.width() - 32.0 * scale;
                    if paint::text_width(&fonts.bold, title_sz, &label) > max_w {
                        while !label.is_empty() && paint::text_width(&fonts.bold, title_sz, &format!("{label}…")) > max_w {
                            label.pop();
                        }
                        label.push('…');
                    }
                    paint::text(target, &fonts.bold, title_sz, a.left + 16.0 * scale, a.top + 82.0 * scale, &label, pal.text);

                    // Tóm tắt số ảnh / video.
                    let count_text = match (group.image_count, group.video_count) {
                        (i, 0) => format!("{i} ảnh"),
                        (0, v) => format!("{v} video"),
                        (i, v) => format!("{i} ảnh · {v} video"),
                    };
                    paint::text(target, &fonts.regular, 13.5 * scale, a.left + 16.0 * scale, a.top + 109.0 * scale, &count_text, pal.muted);
                }
                Kind::Thumbnail(i) => {
                    let Some(thumb) = self.gallery.thumbs.get(*i) else {
                        boxed(target, pal.control, 6.0, 1.0, border_c);
                        continue;
                    };
                    if thumb.saved.kind == MediaKind::Video {
                        let card_bg = if dark {
                            paint::mix((22, 24, 34), s.accent, 0.08)
                        } else {
                            paint::mix((34, 38, 52), s.accent, 0.08)
                        };
                        boxed(target, card_bg, 6.0, 1.0, border_c);
                        let cx = (a.left + a.right) / 2.0;
                        let cy = (a.top + a.bottom) / 2.0 - 4.0 * scale;
                        fill(target, paint::circle(Point { x: cx, y: cy }, 20.0 * scale), color_rgb(pal.accent_fill, 235));
                        let tri = [
                            Point { x: cx - 5.0 * scale, y: cy - 8.5 * scale },
                            Point { x: cx + 9.0 * scale, y: cy },
                            Point { x: cx - 5.0 * scale, y: cy + 8.5 * scale },
                        ];
                        fill(target, polyline(&tri, true), color_rgb(pal.accent_fg, 255));
                        let badge = Area {
                            left: a.right - 48.0 * scale,
                            top: a.bottom - 26.0 * scale,
                            right: a.right - 6.0 * scale,
                            bottom: a.bottom - 6.0 * scale,
                        };
                        fill(target, rounded(badge, 4.0 * scale), color_rgb((15, 16, 22), 230));
                        let bsz = 11.5 * scale;
                        let bw = paint::text_width(&fonts.bold, bsz, "MP4");
                        paint::text(
                            target,
                            &fonts.bold,
                            bsz,
                            badge.left + (badge.width() - bw) / 2.0,
                            badge.top + (badge.height() - paint::line_height(&fonts.bold, bsz)) / 2.0,
                            "MP4",
                            (255, 255, 255),
                        );
                    } else {
                        boxed(target, pal.control, 6.0, 1.0, border_c);
                        if let Some(image) = &thumb.image {
                            let pad = 4.0 * scale;
                            let (room_w, room_h) = (a.width() - 2.0 * pad, a.height() - 2.0 * pad);
                            let ratio = (room_w / image.width() as f32).min(room_h / image.height() as f32).min(scale);
                            let x = a.left + (a.width() - image.width() as f32 * ratio) / 2.0;
                            let y = a.top + (a.height() - image.height() as f32 * ratio) / 2.0;
                            let paint = PixmapPaint { quality: FilterQuality::Bilinear, ..PixmapPaint::default() };
                            target.draw_pixmap(0, 0, image.as_ref(), &paint, Transform::from_row(ratio, 0.0, 0.0, ratio, x, y), None);
                        } else {
                            centered(target, &fonts.regular, NOTE * scale, "Không đọc được ảnh", pal.muted);
                        }
                    }
                    if hovered || pressed {
                        stroke(target, rounded(a, 6.0 * scale), 2.0 * scale, accent_text_c);
                    }
                }
                Kind::Banner(message) => {
                    fill(target, rounded(a, 6.0 * scale), color_rgb(pal.banner_bg, 255));
                    let stripe = Area { right: a.left + 4.0 * scale, ..a };
                    fill(target, rounded(stripe, 2.0 * scale), accent_c);
                    let bsz = NOTE * scale;
                    paint::text(target, &fonts.bold, bsz, a.left + 12.0 * scale, text_top(&fonts.bold, bsz), message, pal.accent_text);
                }
                Kind::HexLabel(c) => {
                    boxed(target, pal.control, 6.0, 1.0, border_c);
                    let hex = format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2);
                    centered(target, &fonts.regular, 15.0 * scale, &hex, pal.muted);
                }
            }
        }
    }
}

fn level_name(tool: Tool, level: usize) -> &'static str {
    let names = match tool {
        Tool::Text | Tool::Number | Tool::Pixelate => ["Nhỏ", "Vừa", "Lớn"],
        _ => ["Mảnh", "Vừa", "Đậm"],
    };
    names[level.min(2)]
}

/// Nét dùng cho hình minh hoạ trên nút kiểu.
fn style_look(style: usize, color: Rgb) -> Look {
    Look { color, level: 0, line: 2.5, text_size: 16.0, style }
}

fn round_corners(pixmap: &mut Pixmap, radius: f32) {
    let (w, h) = (pixmap.width() as f32, pixmap.height() as f32);
    let r = radius.max(0.0).min(w / 2.0).min(h / 2.0);
    if r <= 0.5 {
        return;
    }
    let wi = pixmap.width() as usize;
    let hi = pixmap.height() as usize;
    let data = pixmap.data_mut();
    let max_y = (r.ceil() as usize).min(hi / 2);
    let max_x = (r.ceil() as usize).min(wi / 2);
    for y in 0..max_y {
        for x in 0..max_x {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let dist = (r - fx).hypot(r - fy);
            let cov = (r + 0.5 - dist).clamp(0.0, 1.0);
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
                data[i] = (data[i] as f32 * cov).round() as u8;
                data[i + 1] = (data[i + 1] as f32 * cov).round() as u8;
                data[i + 2] = (data[i + 2] as f32 * cov).round() as u8;
                data[i + 3] = (data[i + 3] as f32 * cov).round() as u8;
            }
        }
    }
}

fn blit_at(target: &mut Pixmap, image: &Pixmap, x: f32, y: f32) {
    target.draw_pixmap(x.round() as i32, y.round() as i32, image.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
}

/// Vẽ một hình mẫu của `tool` lấp đầy `canvas`, bằng đúng bộ vẽ dùng khi chụp.
fn draw_sample(canvas: &mut Pixmap, fonts: &Fonts, tool: Tool, mut look: Look, scale: f32, paper_bg: Rgb, icon: bool) {
    let (w, h) = (canvas.width() as f32, canvas.height() as f32);
    let p = |x: f32, y: f32| Point { x, y };
    let pad = if icon { 4.0 * scale } else { 10.0 * scale };
    let (left, right, mid) = (pad, w - pad, h / 2.0);
    let dark_paper = contrast(paper_bg) == (255, 255, 255);
    let backdrop_ink = if dark_paper { (208, 212, 226) } else { (72, 76, 92) };

    // Icon gọn, rõ cho các kiểu đặc biệt (tránh chữ bị chồng hoặc cắt mép).
    if icon && tool == Tool::Pixelate {
        if look.style == 1 {
            let pill = Area { left: w * 0.16, top: h * 0.22, right: w * 0.84, bottom: h * 0.78 };
            fill(canvas, rounded(pill, 4.0 * scale), color_rgb(look.color, 255));
            if paint::contrast_ratio(look.color, paper_bg) < 1.3 {
                stroke(canvas, rounded(pill, 4.0 * scale), scale, color_rgb(backdrop_ink, 160));
            }
        } else {
            let (cols, rows) = (4usize, 2usize);
            let cell = (h * 0.34).min((w - 2.0 * pad) / cols as f32);
            let ox = (w - cols as f32 * cell) / 2.0;
            let oy = (h - rows as f32 * cell) / 2.0;
            for r in 0..rows {
                for c in 0..cols {
                    let shade = if (r + c) % 2 == 0 {
                        paint::mix(paper_bg, backdrop_ink, 0.72)
                    } else {
                        paint::mix(paper_bg, backdrop_ink, 0.32)
                    };
                    let rect = Area {
                        left: ox + c as f32 * cell,
                        top: oy + r as f32 * cell,
                        right: ox + (c + 1) as f32 * cell,
                        bottom: oy + (r + 1) as f32 * cell,
                    };
                    fill_area(canvas, rect, color_rgb(shade, 255));
                }
            }
        }
        return;
    }

    if icon && tool == Tool::Arrow && look.style == 4 {
        let fsz = 11.5 * scale;
        let ty = (h - paint::line_height(&fonts.bold, fsz)) / 2.0;
        paint::text(canvas, &fonts.bold, fsz, left, ty, "A", look.color);
        let arrow = Annotation::new(
            Shape::Arrow(p(left + 12.0 * scale, mid), p(right, mid)),
            Look { style: 0, ..look },
            scale,
        );
        render::annotation(canvas, fonts, &arrow, false);
        return;
    }

    if icon && tool == Tool::Rectangle && look.style == 3 {
        let fsz = 10.0 * scale;
        let aw = paint::text_width(&fonts.bold, fsz, "A");
        paint::text(canvas, &fonts.bold, fsz, (w - aw) / 2.0, -0.5 * scale, "A", look.color);
        let box_rect = Area { left: w * 0.16, top: h * 0.50, right: w * 0.84, bottom: h * 0.92 };
        stroke(canvas, rounded(box_rect, 2.0 * scale), 1.8 * scale, color_rgb(look.color, 255));
        return;
    }

    // Chữ nền để thấy được độ trong của bút đánh dấu và tác dụng làm mờ.
    if matches!(tool, Tool::Marker | Tool::Pixelate) {
        let size = if icon { 11.5 * scale } else { 14.0 * scale };
        let sample = if icon {
            "Abc"
        } else if w < 190.0 * scale {
            "0900 123"
        } else {
            "Khách 0900 123"
        };
        let tx = if icon {
            (w - paint::text_width(&fonts.bold, size, sample)) / 2.0
        } else {
            left
        };
        let y = mid - paint::line_height(&fonts.bold, size) / 2.0;
        paint::text(canvas, &fonts.bold, size, tx, y, sample, backdrop_ink);
    }

    let shape = match tool {
        Tool::Move => return,
        Tool::Pen => {
            let wave = (0..=24).map(|i| {
                let t = i as f32 / 24.0;
                p(left + (right - left) * t, mid - (t * std::f32::consts::TAU).sin() * h * 0.22)
            });
            Shape::Pen(wave.collect())
        }
        Tool::Marker => Shape::Marker(vec![p(left, mid), p(right, mid)]),
        Tool::Line => Shape::Line(p(left, mid), p(right, mid)),
        Tool::Arrow if look.style == 3 => {
            let label = if icon { "" } else { "120" };
            Shape::Dimension(p(left, mid), p(right, mid), label.into())
        }
        Tool::Arrow if look.style == 4 => {
            look.text_size = look.text_size.min(12.0);
            let tail_x = if w < 190.0 * scale { w * 0.56 } else { w * 0.44 };
            Shape::ArrowText(p(tail_x, mid), p(right, mid), "Ghi chú".into())
        }
        Tool::Arrow => Shape::Arrow(p(left, mid), p(right, mid)),
        Tool::Rectangle if look.style == 3 => {
            look.text_size = look.text_size.min(11.5);
            Shape::RectText(p(left, h * 0.46), p(right, h * 0.92), "Ghi chú".into())
        }
        Tool::Rectangle => Shape::Rectangle(p(left, h * 0.16), p(right, h * 0.84)),
        Tool::Ellipse => Shape::Ellipse(p(left, h * 0.14), p(right, h * 0.86)),
        Tool::Pixelate => Shape::Pixelate(p(w * 0.28, h * 0.14), p(right, h * 0.86)),
        Tool::Text => {
            if !icon {
                look.text_size = look.text_size.min(22.0);
            }
            let label = if icon { "Aa" } else { "Chữ Aa" };
            let font = fonts.text.as_ref().unwrap_or(&fonts.bold);
            let x = (w - paint::text_width(font, look.text_size * scale, label)) / 2.0;
            Shape::Text(p(x.max(pad), mid), label.into())
        }
        Tool::Number => Shape::Number(p(w / 2.0, mid), 1),
    };
    // Số thứ tự cỡ lớn cao hơn nút, thu lại cho vừa.
    let shrink = if icon && tool == Tool::Number { 0.88 } else { 1.0 };
    render::annotation(canvas, fonts, &Annotation::new(shape, look, scale * shrink), false);
}

fn render_preview(preview: Preview, fonts: &Fonts, pal: &UiPalette, width: u32, height: u32, scale: f32) -> Option<Pixmap> {
    let mut canvas = Pixmap::new(width, height)?;
    let (w, h) = (width as f32, height as f32);
    // Nền xem trước đồng bộ Light/Dark theo giao diện, chỉ đảo sang nền tương phản khi màu mực quá chìm.
    let alt_paper = if contrast(pal.preview_bg) == (255, 255, 255) {
        (244, 245, 250)
    } else {
        (36, 38, 48)
    };
    let paper = |ink: Rgb| {
        if paint::contrast_ratio(ink, pal.preview_bg) < 2.2 {
            alt_paper
        } else {
            pal.preview_bg
        }
    };
    match preview {
        Preview::Tool { tool, look } => {
            let bg = if tool == Tool::Pixelate && look.style == 0 {
                pal.preview_bg
            } else {
                paper(look.color)
            };
            canvas.fill(color_rgb(bg, 255));
            draw_sample(&mut canvas, fonts, tool, look, scale, bg, false);
        }
        Preview::LineWidth(px) => {
            canvas.fill(color_rgb(pal.preview_bg, 255));
            let ends = [Point { x: 20.0 * scale, y: h / 2.0 }, Point { x: w - 20.0 * scale, y: h / 2.0 }];
            stroke(&mut canvas, polyline(&ends, false), px as f32 * scale, color_rgb(pal.text, 255));
        }
        Preview::TextSize(px) => {
            canvas.fill(color_rgb(pal.preview_bg, 255));
            let font = fonts.text.as_ref().unwrap_or(&fonts.bold);
            // Ô xem trước cao 36px: cỡ lớn hơn 26 được thu nhỏ và ghi rõ.
            let size = px.min(26) as f32 * scale;
            let y = (h - paint::line_height(font, size)) / 2.0;
            paint::text(&mut canvas, font, size, 8.0 * scale, y, "Aa 12", pal.text);
            if px > 26 {
                let small = 12.0 * scale;
                let x = w - paint::text_width(&fonts.regular, small, "thu nhỏ") - 4.0 * scale;
                paint::text(&mut canvas, &fonts.regular, small, x, h - 16.0 * scale, "thu nhỏ", pal.muted);
            }
        }
        Preview::Dim(percent) => {
            canvas.fill(color_rgb((246, 248, 252), 255));
            for row in 0..8 {
                let y = (8.0 + row as f32 * 12.0) * scale;
                let line = Area { left: 10.0 * scale, top: y, right: w - (14.0 + (row % 3) as f32 * 26.0) * scale, bottom: y + 5.0 * scale };
                fill_area(&mut canvas, line, color_rgb((120, 140, 190), 255));
            }
            let mut out = render::dimmed(&canvas, percent);
            let selection = Area { left: (w * 0.24).round(), top: (h * 0.24).round(), right: (w * 0.76).round(), bottom: (h * 0.76).round() };
            let (from, to) = (selection.left as usize, selection.right as usize);
            for y in selection.top as usize..selection.bottom as usize {
                let row = y * width as usize;
                out.data_mut()[(row + from) * 4..(row + to) * 4].copy_from_slice(&canvas.data()[(row + from) * 4..(row + to) * 4]);
            }
            let corners = [
                Point { x: selection.left, y: selection.top },
                Point { x: selection.right, y: selection.top },
                Point { x: selection.right, y: selection.bottom },
                Point { x: selection.left, y: selection.bottom },
            ];
            stroke(&mut out, polyline(&corners, true), 1.5 * scale, color_rgb(pal.accent_fill, 255));
            return Some(out);
        }
    }
    Some(canvas)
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
        for tab in [Tab::Tools, Tab::Appearance, Tab::Shortcuts, Tab::General, Tab::Library] {
            let states: &[UpdateState] = if tab == Tab::General { &update_states } else { &update_states[..1] };
            for separate in [true, false] {
                for system_dark in [false, true] {
                    for message in ["", "Thử nghiệm thông báo lỗi"] {
                        for state in states {
                            let mut s = Settings { separate_tool_colors: separate, ..Settings::default() };
                            if system_dark {
                                s.palette.resize(PALETTE_MAX, (1, 2, 3));
                            }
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
    fn sliders_drag_in_steps_and_clamp_outside_the_track() {
        let mut s = Settings::default();
        let mut p = Panel::new(false);
        p.tab = Tab::Appearance;
        assert_eq!(s.dim, 60);
        for id in [SliderId::Dim, SliderId::LineWidth(2), SliderId::TextSize(0)] {
            let a = p.slider_area(&s, id).unwrap();
            let (low, high, step) = id.range();
            assert!(p.press(&mut s, center(a)));
            p.drag_to(&mut s, Point { x: -50.0, y: 0.0 });
            assert_eq!(id.get(&s), low);
            p.drag_to(&mut s, Point { x: WIDTH + 50.0, y: 0.0 });
            assert_eq!(id.get(&s), high);
            p.drag_to(&mut s, Point { x: a.left + a.width() * 0.4, y: 0.0 });
            assert_eq!((id.get(&s) - low) % step, 0);
            assert!(p.release());
            assert!(!p.release());
        }
        assert!(!p.press(&mut s, Point { x: 1.0, y: 1.0 }));

        p.hover = Some(Hit::Slide(SliderId::Dim));
        s.dim = 60;
        assert!(p.wheel(&mut s, 120));
        assert_eq!(s.dim, 65);
        assert!(p.wheel(&mut s, -120));
        assert_eq!(s.dim, 60);
    }

    #[test]
    fn tool_width_slider_snaps_to_three_levels() {
        let mut s = Settings::default();
        let mut p = Panel::new(false);
        let id = SliderId::ToolWidth(Tool::Arrow);
        let a = p.slider_area(&s, id).unwrap();
        assert!(p.press(&mut s, Point { x: a.right - 1.0, y: a.top + 1.0 }));
        assert_eq!(s.tools[Tool::Arrow.index()].width, 2);
        p.drag_to(&mut s, Point { x: a.left, y: a.top });
        assert_eq!(s.tools[Tool::Arrow.index()].width, 0);
    }

    #[test]
    fn palette_colors_can_be_added_and_removed_within_limits() {
        let mut s = Settings::default();
        let mut p = Panel::new(false);
        assert_eq!(p.click(Some(Hit::AddColor), &mut s), Request::PickColor(ColorTarget::Palette(8)));
        assert_eq!(s.palette.len(), 8, "huỷ hộp chọn màu thì không thêm ô");
        for _ in 0..10 {
            let next = ColorTarget::Palette(s.palette.len());
            Panel::set_color(&mut s, next, (1, 2, 3));
        }
        assert_eq!(s.palette.len(), PALETTE_MAX);
        for _ in 0..20 {
            p.click(Some(Hit::RemoveColor(0)), &mut s);
        }
        assert_eq!(s.palette.len(), PALETTE_MIN);
    }

    #[test]
    fn library_pages_through_saved_images() {
        let root = std::env::temp_dir().join(format!("chupnhanh-panel-{}", std::process::id()));
        std::fs::create_dir_all(root.join("2027-01")).unwrap();
        for i in 0..PAGE + 2 {
            Pixmap::new(8, 8).unwrap().save_png(root.join(format!("2027-01/img_20270101_1200{i:02}.png"))).unwrap();
        }
        let mut s = Settings { save_folder: root.to_string_lossy().into_owned(), ..Settings::default() };
        let mut p = Panel::new(false);
        p.tab = Tab::Library;
        p.refresh_library(&s.save_folder);
        // Mặc định hiện danh sách thư mục tháng/năm trước.
        assert_eq!(p.gallery.folders.len(), 1);
        assert!(p.gallery.open_folder.is_none());
        assert!(p.gallery.folders[0].total_bytes > 0);
        assert!(p.gallery.thumbs.is_empty());
        for w in p.layout(&s).iter().filter(|w| w.hit.is_some()) {
            assert!(w.area.right <= WIDTH && w.area.bottom <= FOOTER || w.area.top >= FOOTER);
            assert_eq!(p.hit_at(&s, center(w.area)), w.hit);
        }
        // Bấm vào thư mục 2027-01 để xem tệp bên trong.
        assert_eq!(p.click(Some(Hit::LibraryFolder(0)), &mut s), Request::None);
        assert_eq!(p.gallery.open_folder.as_deref(), Some("2027-01"));
        assert_eq!(p.active_library_folder(&s), root.join("2027-01"));
        assert_eq!(p.gallery.thumbs.len(), PAGE);
        assert!(p.gallery.thumbs[0].saved.size > 0);
        for w in p.layout(&s).iter().filter(|w| w.hit.is_some()) {
            assert!(w.area.right <= WIDTH && w.area.bottom <= FOOTER || w.area.top >= FOOTER);
            assert_eq!(p.hit_at(&s, center(w.area)), w.hit);
        }
        assert!(matches!(p.click(Some(Hit::Image(0)), &mut s), Request::OpenImage(_)));
        p.click(Some(Hit::Page(5)), &mut s);
        p.refresh_library(&s.save_folder);
        assert_eq!(p.gallery.thumbs.len(), 2);
        assert_eq!(p.click(Some(Hit::Image(7)), &mut s), Request::None);
        // Quay lại danh sách thư mục.
        assert_eq!(p.click(Some(Hit::LibraryBack), &mut s), Request::None);
        assert!(p.gallery.open_folder.is_none());
        assert_eq!(p.active_library_folder(&s), root);
        std::fs::remove_dir_all(root).unwrap();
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

    #[test]
    fn toggle_ask_save_location_and_record_fps() {
        let mut s = Settings::default();
        let mut p = Panel::new(false);
        assert!(!s.ask_save_location);
        assert_eq!(p.click(Some(Hit::AskSaveLocation), &mut s), Request::Changed);
        assert!(s.ask_save_location);
        assert_eq!(p.click(Some(Hit::AskSaveLocation), &mut s), Request::Changed);
        assert!(!s.ask_save_location);

        assert_eq!(s.record_fps, 60);
        assert_eq!(p.click(Some(Hit::RecordFps(30)), &mut s), Request::Changed);
        assert_eq!(s.record_fps, 30);
        assert_eq!(p.click(Some(Hit::RecordFps(30)), &mut s), Request::Changed);
        assert_eq!(p.click(Some(Hit::RecordFps(60)), &mut s), Request::Changed);
        assert_eq!(s.record_fps, 60);
    }

    #[test]
    fn library_includes_mp4_without_decoding_as_png() {
        let root = std::env::temp_dir().join(format!("chupnhanh-panel-mp4-{}", std::process::id()));
        std::fs::create_dir_all(root.join("2027-01")).unwrap();
        let mp4 = root.join("2027-01/video_20270102_135453.mp4");
        std::fs::write(&mp4, b"not-a-png").unwrap();
        let png = root.join("2027-01/img_20270101_152255.png");
        Pixmap::new(8, 8).unwrap().save_png(&png).unwrap();

        let mut s = Settings { save_folder: root.to_string_lossy().into_owned(), ..Settings::default() };
        let mut p = Panel::new(false);
        p.tab = Tab::Library;
        p.refresh_library(&s.save_folder);
        assert_eq!(p.gallery.folders.len(), 1);
        assert_eq!(p.gallery.folders[0].image_count, 1);
        assert_eq!(p.gallery.folders[0].video_count, 1);
        assert!(p.gallery.folders[0].total_bytes >= 9);

        let regular = ab_glyph::FontVec::try_from_vec(
            std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf").unwrap(),
        )
        .unwrap();
        let bold = ab_glyph::FontVec::try_from_vec(
            std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf").unwrap(),
        )
        .unwrap();
        let fonts = Fonts { regular, bold, text: None };
        let mut canvas = Pixmap::new(WIDTH as u32, HEIGHT as u32).unwrap();
        p.render(&mut canvas, &s, &fonts, 1.0);

        p.click(Some(Hit::LibraryFolder(0)), &mut s);
        assert_eq!(p.gallery.thumbs.len(), 2);
        let vid = p.gallery.thumbs.iter().find(|t| t.saved.kind == MediaKind::Video).expect("missing mp4");
        assert!(vid.image.is_none());
        assert_eq!(vid.saved.size, 9);
        let img = p.gallery.thumbs.iter().find(|t| t.saved.kind == MediaKind::Image).expect("missing png");
        assert!(img.image.is_some());
        p.render(&mut canvas, &s, &fonts, 1.0);
        std::fs::remove_dir_all(root).unwrap();
    }
}
