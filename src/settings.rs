//! Cấu hình người dùng: màu, kiểu, phím tắt. Lưu dạng "khoá=giá trị" mỗi dòng.

pub type Rgb = (u8, u8, u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Move,
    Pen,
    Line,
    Arrow,
    Rectangle,
    Ellipse,
    Marker,
    Text,
    Number,
    Pixelate,
}

pub const TOOL_COUNT: usize = 10;

impl Tool {
    pub const ALL: [Tool; TOOL_COUNT] = [
        Tool::Move,
        Tool::Pen,
        Tool::Line,
        Tool::Arrow,
        Tool::Rectangle,
        Tool::Ellipse,
        Tool::Marker,
        Tool::Text,
        Tool::Number,
        Tool::Pixelate,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        [
            "Di chuyển",
            "Bút vẽ",
            "Đường thẳng",
            "Mũi tên",
            "Chữ nhật",
            "Ellipse",
            "Bút đánh dấu",
            "Chữ",
            "Đánh số",
            "Làm mờ",
        ][self.index()]
    }

    /// Các kiểu chọn được cho công cụ; rỗng nghĩa là chỉ có một kiểu.
    pub fn styles(self) -> &'static [&'static str] {
        match self {
            Tool::Line => &["Liền", "Nét đứt"],
            Tool::Arrow => &["Thon", "Đều", "Hai đầu", "Kích thước", "Kèm chữ"],
            Tool::Rectangle => &["Viền", "Bo góc", "Tô đặc", "Kèm chữ"],
            Tool::Ellipse => &["Viền", "Tô đặc"],
            Tool::Marker => &["Nhạt", "Vừa", "Đậm"],
            Tool::Text => &["Không nền", "Có nền"],
            Tool::Number => &["Tròn", "Vuông"],
            Tool::Pixelate => &["Pixel", "Che đặc"],
            _ => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Copy,
    Save,
    Undo,
    Redo,
    Tool(Tool),
    Pin,
    ScrollCapture,
    RecordVideo,
}

pub const COMMAND_COUNT: usize = 4 + TOOL_COUNT + 3;

impl Command {
    pub fn all() -> [Command; COMMAND_COUNT] {
        let mut list = [Command::Copy; COMMAND_COUNT];
        list[1] = Command::Save;
        list[2] = Command::Undo;
        list[3] = Command::Redo;
        for (i, tool) in Tool::ALL.into_iter().enumerate() {
            list[4 + i] = Command::Tool(tool);
        }
        list[14] = Command::Pin;
        list[15] = Command::ScrollCapture;
        list[16] = Command::RecordVideo;
        list
    }

    pub fn index(self) -> usize {
        match self {
            Command::Copy => 0,
            Command::Save => 1,
            Command::Undo => 2,
            Command::Redo => 3,
            Command::Tool(t) => 4 + t.index(),
            Command::Pin => 14,
            Command::ScrollCapture => 15,
            Command::RecordVideo => 16,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Command::Copy => "Sao chép",
            Command::Save => "Lưu file",
            Command::Undo => "Hoàn tác",
            Command::Redo => "Làm lại",
            Command::Tool(t) => t.name(),
            Command::Pin => "Ghim ảnh",
            Command::ScrollCapture => "Chụp cuộn",
            Command::RecordVideo => "Quay video",
        }
    }
}

pub const CONTROL: u8 = 1;
pub const SHIFT: u8 = 2;
pub const ALT: u8 = 4;
pub const WINDOWS: u8 = 8;

pub const VK_BACKSPACE: u16 = 0x08;
pub const VK_ENTER: u16 = 0x0D;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_PRINT_SCREEN: u16 = 0x2C;
pub const VK_DELETE: u16 = 0x2E;

/// Tổ hợp phím theo mã phím ảo của Windows; `key == 0` là chưa gán.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hotkey {
    pub modifiers: u8,
    pub key: u16,
}

impl Hotkey {
    pub const NONE: Hotkey = Hotkey { modifiers: 0, key: 0 };
    pub const WIN_SHIFT_S: Hotkey = Hotkey::new(WINDOWS | SHIFT, 'S' as u16);

    pub const fn new(modifiers: u8, key: u16) -> Self {
        Hotkey { modifiers, key }
    }

    pub fn is_set(self) -> bool {
        self.key != 0
    }

    pub fn label(self) -> String {
        if !self.is_set() {
            return "Chưa gán".into();
        }
        let mut parts: Vec<String> = [(WINDOWS, "Win"), (CONTROL, "Ctrl"), (ALT, "Alt"), (SHIFT, "Shift")]
            .iter()
            .filter(|(bit, _)| self.modifiers & bit != 0)
            .map(|(_, name)| name.to_string())
            .collect();
        parts.push(key_name(self.key));
        parts.join("+")
    }

    /// Phím tắt toàn hệ thống không được "cướp" phím gõ bình thường.
    pub fn allowed_globally(self) -> bool {
        self.modifiers & (CONTROL | ALT | WINDOWS) != 0
            || self.key == VK_PRINT_SCREEN
            || self.key == 0x13 // Pause
            || (0x70..=0x87).contains(&self.key)
    }

    /// Phím bảo mật cấp nhân Windows (Win+L, Ctrl+Alt+Del) không thể/không nên ghi đè.
    pub fn is_system_locked(self) -> bool {
        self == Hotkey::new(WINDOWS, 'L' as u16)
            || self == Hotkey::new(CONTROL | ALT, VK_DELETE)
    }

    /// Enter, Esc, Backspace, Delete và phím mũi tên đã có việc cố định.
    pub fn is_reserved_in_capture(self) -> bool {
        matches!(self.key, VK_ENTER | VK_ESCAPE | VK_BACKSPACE | VK_DELETE | 0x25..=0x28)
            || self == Hotkey::new(CONTROL, 'V' as u16)
    }
}

pub fn is_modifier_key(key: u16) -> bool {
    matches!(key, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

fn key_name(key: u16) -> String {
    match key {
        0x30..=0x39 | 0x41..=0x5A => (key as u8 as char).to_string(),
        0x70..=0x87 => format!("F{}", key - 0x6F),
        0x60..=0x69 => format!("Num {}", key - 0x60),
        VK_PRINT_SCREEN => "PrtSc".into(),
        VK_ENTER => "Enter".into(),
        VK_ESCAPE => "Esc".into(),
        VK_DELETE => "Delete".into(),
        0x09 => "Tab".into(),
        0x13 => "Pause".into(),
        0x20 => "Space".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x2D => "Insert".into(),
        0xBA => ";".into(),
        0xBB => "=".into(),
        0xBC => ",".into(),
        0xBD => "-".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0xC0 => "`".into(),
        0xDB => "[".into(),
        0xDC => "\\".into(),
        0xDD => "]".into(),
        0xDE => "'".into(),
        _ => format!("Phím {key:#04X}"),
    }
}

pub const FONTS: [(&str, &str); 4] = [
    ("Segoe UI", "segoeuib.ttf"),
    ("Arial", "arialbd.ttf"),
    ("Tahoma", "tahomabd.ttf"),
    ("Consolas", "consolab.ttf"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

    pub fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Theme::System => system_dark,
            Theme::Light => false,
            Theme::Dark => true,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "system" => Some(Theme::System),
            "light" => Some(Theme::Light),
            "dark" => Some(Theme::Dark),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Theme::System => "Theo hệ thống",
            Theme::Light => "Sáng",
            Theme::Dark => "Tối",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolSetting {
    pub color: Rgb,
    /// 0 mảnh, 1 vừa, 2 đậm.
    pub width: usize,
    pub style: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorEffects {
    pub highlight: bool,
    pub big_cursor: bool,
    pub big_cursor_hand: bool,
    /// Chỉ số màu con trỏ to (0..6): vàng, đen, hồng, xanh lá, xanh dương, trắng.
    pub big_cursor_color: u8,
    pub click_ring: bool,
    pub mouse_hud: bool,
    pub click_sound: bool,
    pub magnifier: bool,
}

impl CursorEffects {
    pub fn serialize(self) -> String {
        let b = |v: bool| if v { '1' } else { '0' };
        format!(
            "{},{},{},{},{},{},{},{}",
            b(self.highlight),
            b(self.big_cursor),
            b(self.big_cursor_hand),
            self.big_cursor_color.min(5),
            b(self.click_ring),
            b(self.mouse_hud),
            b(self.click_sound),
            b(self.magnifier),
        )
    }

    pub fn parse(s: &str) -> Option<Self> {
        let mut p = s.split(',');
        let flag = |v: &str| v == "1" || v == "true";
        Some(CursorEffects {
            highlight: flag(p.next()?),
            big_cursor: flag(p.next()?),
            big_cursor_hand: flag(p.next()?),
            big_cursor_color: p.next()?.parse::<u8>().ok()?.min(5),
            click_ring: flag(p.next()?),
            mouse_hud: flag(p.next()?),
            click_sound: flag(p.next()?),
            magnifier: flag(p.next()?),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Màu trên thanh công cụ, từ `PALETTE_MIN` đến `PALETTE_MAX` ô.
    pub palette: Vec<Rgb>,
    pub tools: [ToolSetting; TOOL_COUNT],
    /// Tắt thì mọi công cụ dùng chung một màu và một độ dày.
    pub separate_tool_colors: bool,
    pub common_color: Rgb,
    pub common_width: usize,
    pub line_widths: [u32; 3],
    pub text_sizes: [u32; 3],
    pub font: usize,
    pub accent: Rgb,
    pub theme: Theme,
    /// Phần trăm làm tối nền.
    pub dim: u32,
    pub default_tool: Tool,
    pub capture_hotkeys: [Hotkey; 2],
    pub bindings: [Hotkey; COMMAND_COUNT],
    /// Rỗng: hỏi nơi lưu mỗi lần.
    pub save_folder: String,
    pub ask_save_location: bool,
    pub save_on_copy: bool,
    pub auto_copy: bool,
    pub remember_selection: bool,
    pub last_selection: Option<[f32; 4]>,
    pub record_fps: u32,
    pub record_system_audio: bool,
    pub record_mic: bool,
    pub cursor_effects: CursorEffects,
    pub update_repo: String,
}

pub const DEFAULT_MAGENTA: Rgb = (217, 22, 152); // #D91698 (4.65:1 với #FFFFFF)
pub const SETTINGS_VERSION: u32 = 4;

pub const PALETTE_MIN: usize = 2;
pub const PALETTE_MAX: usize = 12;

pub const DIM_MAX: u32 = 80;
pub const DIM_STEP: u32 = 5;
pub const DEFAULT_DIM: u32 = 60;
pub const LINE_WIDTH_RANGE: (u32, u32) = (1, 30);
pub const TEXT_SIZE_RANGE: (u32, u32) = (8, 96);

pub const ACCENT_PRESETS: [(&str, Rgb); 5] = [
    ("Magenta", DEFAULT_MAGENTA),
    ("Tím", (124, 58, 237)),         // #7C3AED (5.70:1 với #FFFFFF)
    ("Xanh dương", (21, 101, 192)),  // #1565C0 (5.75:1 với #FFFFFF)
    ("Xanh lá", (4, 120, 87)),       // #047857 (5.48:1 với #FFFFFF)
    ("Cam", (194, 65, 12)),          // #C2410C (5.18:1 với #FFFFFF)
];

pub const DEFAULT_PALETTE: [Rgb; 8] = [
    DEFAULT_MAGENTA,   // 0: Magenta
    (229, 57, 53),     // 1: Đỏ
    (251, 140, 0),     // 2: Cam
    (253, 216, 53),    // 3: Vàng
    (67, 160, 71),     // 4: Xanh lá
    (30, 136, 229),    // 5: Xanh dương
    (33, 33, 33),      // 6: Đen
    (255, 255, 255),   // 7: Trắng
];

impl Default for Settings {
    fn default() -> Self {
        let mut tools = [ToolSetting { color: DEFAULT_PALETTE[0], width: 1, style: 0 }; TOOL_COUNT];
        tools[Tool::Marker.index()] = ToolSetting { color: DEFAULT_PALETTE[3], width: 1, style: 1 };
        tools[Tool::Pixelate.index()].color = DEFAULT_PALETTE[6];
        let mut bindings = [Hotkey::NONE; COMMAND_COUNT];
        bindings[Command::Copy.index()] = Hotkey::new(CONTROL, 'C' as u16);
        bindings[Command::Save.index()] = Hotkey::new(CONTROL, 'S' as u16);
        bindings[Command::Undo.index()] = Hotkey::new(CONTROL, 'Z' as u16);
        bindings[Command::Redo.index()] = Hotkey::new(CONTROL, 'Y' as u16);
        for (tool, key) in Tool::ALL.into_iter().zip("VPLAROMTNB".chars()) {
            bindings[Command::Tool(tool).index()] = Hotkey::new(0, key as u16);
        }
        bindings[Command::Pin.index()] = Hotkey::new(CONTROL, 'P' as u16);
        bindings[Command::ScrollCapture.index()] = Hotkey::new(CONTROL, 'D' as u16);
        bindings[Command::RecordVideo.index()] = Hotkey::new(CONTROL, 'R' as u16);
        Settings {
            palette: DEFAULT_PALETTE.to_vec(),
            tools,
            separate_tool_colors: true,
            common_color: DEFAULT_PALETTE[0],
            common_width: 1,
            line_widths: [2, 4, 7],
            text_sizes: [17, 22, 32],
            font: 0,
            accent: DEFAULT_MAGENTA,
            theme: Theme::System,
            dim: DEFAULT_DIM,
            default_tool: Tool::Arrow,
            capture_hotkeys: [Hotkey::WIN_SHIFT_S, Hotkey::new(0, VK_PRINT_SCREEN)],
            bindings,
            save_folder: String::new(),
            ask_save_location: false,
            save_on_copy: false,
            auto_copy: true,
            remember_selection: false,
            last_selection: None,
            record_fps: 60,
            record_system_audio: false,
            record_mic: false,
            cursor_effects: CursorEffects::default(),
            update_repo: crate::update::DEFAULT_UPDATE_REPO.to_string(),
        }
    }
}

fn hex(c: Rgb) -> String {
    format!("{:02X}{:02X}{:02X}", c.0, c.1, c.2)
}

fn parse_hex(s: &str) -> Option<Rgb> {
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    let part = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    Some((part(0)?, part(2)?, part(4)?))
}

fn parse_hotkey(s: &str) -> Option<Hotkey> {
    let (modifiers, key) = s.split_once(':')?;
    Some(Hotkey::new(modifiers.parse().ok()?, key.parse().ok()?))
}

fn parse_selection(s: &str) -> Option<[f32; 4]> {
    let mut parts = s.split(',');
    let l: f32 = parts.next()?.trim().parse().ok()?;
    let t: f32 = parts.next()?.trim().parse().ok()?;
    let r: f32 = parts.next()?.trim().parse().ok()?;
    let b: f32 = parts.next()?.trim().parse().ok()?;
    if [l, t, r, b].iter().all(|v| v.is_finite()) && r > l && b > t {
        Some([l, t, r, b])
    } else {
        None
    }
}

impl Settings {
    /// Gán phím cho một lệnh, gỡ phím đó khỏi lệnh khác. Trả về lệnh bị gỡ.
    pub fn bind(&mut self, command: Command, hotkey: Hotkey) -> Option<Command> {
        let mut removed = None;
        if hotkey.is_set() {
            for other in Command::all() {
                if other != command && self.bindings[other.index()] == hotkey {
                    self.bindings[other.index()] = Hotkey::NONE;
                    removed = Some(other);
                }
            }
        }
        self.bindings[command.index()] = hotkey;
        removed
    }

    pub fn command_for(&self, hotkey: Hotkey) -> Option<Command> {
        if !hotkey.is_set() {
            return None;
        }
        Command::all().into_iter().find(|c| self.bindings[c.index()] == hotkey)
    }

    pub fn serialize(&self) -> String {
        let mut out = String::new();
        let mut put = |key: String, value: String| {
            out.push_str(&format!("{key}={value}\n"));
        };
        put("version".into(), SETTINGS_VERSION.to_string());
        put("palette.count".into(), self.palette.len().to_string());
        for (i, c) in self.palette.iter().enumerate() {
            put(format!("palette.{i}"), hex(*c));
        }
        for (i, t) in self.tools.iter().enumerate() {
            put(format!("tool.{i}"), format!("{},{},{}", hex(t.color), t.width, t.style));
        }
        put("separate_tool_colors".into(), self.separate_tool_colors.to_string());
        put("common_color".into(), hex(self.common_color));
        put("common_width".into(), self.common_width.to_string());
        for i in 0..3 {
            put(format!("line_width.{i}"), self.line_widths[i].to_string());
            put(format!("text_size.{i}"), self.text_sizes[i].to_string());
        }
        put("font".into(), self.font.to_string());
        put("accent".into(), hex(self.accent));
        put("theme".into(), self.theme.as_str().to_string());
        put("dim".into(), self.dim.to_string());
        put("default_tool".into(), self.default_tool.index().to_string());
        for (i, h) in self.capture_hotkeys.iter().enumerate() {
            put(format!("capture.{i}"), format!("{}:{}", h.modifiers, h.key));
        }
        for (i, h) in self.bindings.iter().enumerate() {
            put(format!("binding.{i}"), format!("{}:{}", h.modifiers, h.key));
        }
        put("save_folder".into(), self.save_folder.clone());
        put("ask_save_location".into(), self.ask_save_location.to_string());
        put("save_on_copy".into(), self.save_on_copy.to_string());
        put("auto_copy".into(), self.auto_copy.to_string());
        put("remember_selection".into(), self.remember_selection.to_string());
        if let Some([l, t, r, b]) = self.last_selection {
            put("last_selection".into(), format!("{l:.0},{t:.0},{r:.0},{b:.0}"));
        }
        put("record_fps".into(), self.record_fps.to_string());
        put("record_system_audio".into(), self.record_system_audio.to_string());
        put("record_mic".into(), self.record_mic.to_string());
        put("cursor_effects".into(), self.cursor_effects.serialize());
        put("update_repo".into(), self.update_repo.clone());
        out
    }

    /// Dòng lạ hoặc giá trị hỏng được bỏ qua, giữ mặc định.
    pub fn parse(text: &str) -> Settings {
        Self::parse_with_migration(text).0
    }

    /// Phân tích cấu hình và tự nâng cấp `default_tool=Move` (< v2) sang `Tool::Arrow`,
    /// `dim=50` (< v3) sang `DEFAULT_DIM`. Trả về `(settings, migrated)`.
    pub fn parse_with_migration(text: &str) -> (Settings, bool) {
        let mut s = Settings::default();
        let mut version = 0u32;
        // Số ô và màu được gom lại rồi áp một lần, để thứ tự dòng trong file không quan trọng.
        let mut palette_count = None;
        let mut palette_colors = [None; PALETTE_MAX];
        for line in text.trim_start_matches('\u{FEFF}').lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let (name, index) = match key.split_once('.') {
                Some((name, i)) => (name, i.parse::<usize>().unwrap_or(usize::MAX)),
                None => (key, 0),
            };
            let number = value.parse::<u32>().ok();
            match name {
                "version" => version = number.unwrap_or(0),
                "palette" if key == "palette.count" => palette_count = number,
                "palette" => {
                    if let (Some(slot), Some(c)) = (palette_colors.get_mut(index), parse_hex(value)) {
                        *slot = Some(c);
                    }
                }
                "tool" => {
                    let mut parts = value.split(',');
                    let color = parts.next().and_then(parse_hex);
                    let width = parts.next().and_then(|v| v.parse::<usize>().ok());
                    let style = parts.next().and_then(|v| v.parse::<usize>().ok());
                    if let (Some(tool), Some(color), Some(width), Some(style)) =
                        (Tool::ALL.get(index), color, width, style)
                    {
                        let styles = tool.styles().len().max(1);
                        s.tools[index] = ToolSetting { color, width: width.min(2), style: style.min(styles - 1) };
                    }
                }
                "separate_tool_colors" => s.separate_tool_colors = value == "true",
                "common_color" => s.common_color = parse_hex(value).unwrap_or(s.common_color),
                "common_width" => s.common_width = number.map_or(s.common_width, |n| n.min(2) as usize),
                "line_width" => {
                    if let (Some(slot), Some(n)) = (s.line_widths.get_mut(index), number) {
                        *slot = n.clamp(LINE_WIDTH_RANGE.0, LINE_WIDTH_RANGE.1);
                    }
                }
                "text_size" => {
                    if let (Some(slot), Some(n)) = (s.text_sizes.get_mut(index), number) {
                        *slot = n.clamp(TEXT_SIZE_RANGE.0, TEXT_SIZE_RANGE.1);
                    }
                }
                "font" => s.font = number.map_or(s.font, |n| (n as usize).min(FONTS.len() - 1)),
                "accent" => s.accent = parse_hex(value).unwrap_or(s.accent),
                "theme" => s.theme = Theme::parse(value).unwrap_or(s.theme),
                "dim" => s.dim = number.map_or(s.dim, |n| n.min(DIM_MAX)),
                "default_tool" => {
                    if let Some(tool) = number.and_then(|n| Tool::ALL.get(n as usize)) {
                        s.default_tool = *tool;
                    }
                }
                "capture" => {
                    if let (Some(slot), Some(h)) = (s.capture_hotkeys.get_mut(index), parse_hotkey(value)) {
                        *slot = h;
                    }
                }
                "binding" => {
                    if let (Some(slot), Some(h)) = (s.bindings.get_mut(index), parse_hotkey(value)) {
                        *slot = h;
                    }
                }
                "save_folder" => s.save_folder = value.to_string(),
                "ask_save_location" => s.ask_save_location = value == "true",
                "save_on_copy" => s.save_on_copy = value == "true",
                "auto_copy" => s.auto_copy = value == "true",
                "remember_selection" => s.remember_selection = value == "true",
                "last_selection" => s.last_selection = parse_selection(value),
                "record_fps" => {
                    s.record_fps = if number == Some(30) { 30 } else { 60 };
                }
                "record_system_audio" => s.record_system_audio = value == "true",
                "record_mic" => s.record_mic = value == "true",
                "cursor_effects" => {
                    if let Some(fx) = CursorEffects::parse(value) {
                        s.cursor_effects = fx;
                    }
                }
                "update_repo" => {
                    if let Some(repo) = crate::update::normalize_repo(value) {
                        s.update_repo = repo;
                    }
                }
                _ => {}
            }
        }
        let count = palette_count.map_or(DEFAULT_PALETTE.len(), |n| (n as usize).clamp(PALETTE_MIN, PALETTE_MAX));
        s.palette = (0..count)
            .map(|i| palette_colors[i].unwrap_or(DEFAULT_PALETTE[i % DEFAULT_PALETTE.len()]))
            .collect();
        let mut migrated = false;
        if version < 2 && s.default_tool == Tool::Move {
            s.default_tool = Tool::Arrow;
            migrated = true;
        }
        // Bản < v3 mặc định tối 50%: ai còn đúng mức đó được nâng lên mặc định mới.
        if version < 3 && s.dim == 50 && text.contains("dim=") {
            s.dim = DEFAULT_DIM;
            migrated = true;
        }
        (s, migrated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut s = Settings {
            separate_tool_colors: false,
            save_folder: "D:\\Ảnh = chụp".into(),
            ask_save_location: true,
            default_tool: Tool::Pen,
            auto_copy: false,
            remember_selection: true,
            last_selection: Some([10.0, 20.0, 500.0, 300.0]),
            record_fps: 30,
            record_system_audio: true,
            record_mic: true,
            cursor_effects: CursorEffects {
                highlight: true,
                big_cursor: true,
                big_cursor_hand: true,
                big_cursor_color: 4,
                click_ring: true,
                mouse_hud: false,
                click_sound: true,
                magnifier: true,
            },
            theme: Theme::Dark,
            ..Settings::default()
        };
        s.palette[7] = (1, 2, 3);
        s.palette.push((4, 5, 6));
        s.tools[Tool::Arrow.index()].style = 4;
        s.tools[Tool::Rectangle.index()].style = 3;
        s.capture_hotkeys[1] = Hotkey::NONE;
        assert_eq!(Settings::parse(&s.serialize()), s);
    }

    #[test]
    fn defaults_use_magenta_and_system_theme() {
        let s = Settings::default();
        assert_eq!(s.accent, DEFAULT_MAGENTA);
        assert_eq!(s.common_color, DEFAULT_MAGENTA);
        assert_eq!(s.palette[0], DEFAULT_MAGENTA);
        assert_eq!(s.tools[Tool::Pen.index()].color, DEFAULT_MAGENTA);
        assert_eq!(s.tools[Tool::Arrow.index()].color, DEFAULT_MAGENTA);
        assert_eq!(s.tools[Tool::Rectangle.index()].color, DEFAULT_MAGENTA);
        assert_eq!(s.tools[Tool::Text.index()].color, DEFAULT_MAGENTA);
        assert_eq!(s.tools[Tool::Marker.index()].color, DEFAULT_PALETTE[3]);
        assert_eq!(s.tools[Tool::Pixelate.index()].color, DEFAULT_PALETTE[6]);
        assert_eq!(s.theme, Theme::System);
        assert_eq!(s.default_tool, Tool::Arrow);
        assert!(s.auto_copy);
        assert!(!s.remember_selection);
        assert!(!s.ask_save_location);
        assert_eq!(s.record_fps, 60);
        assert_eq!(s.bindings[Command::Pin.index()], Hotkey::new(CONTROL, 'P' as u16));
        assert_eq!(s.bindings[Command::ScrollCapture.index()], Hotkey::new(CONTROL, 'D' as u16));
        assert_eq!(s.bindings[Command::RecordVideo.index()], Hotkey::new(CONTROL, 'R' as u16));
        assert!(!Theme::Light.is_dark(true));
        assert!(Theme::Dark.is_dark(false));
        assert!(Theme::System.is_dark(true));
        assert!(!Theme::System.is_dark(false));
    }

    #[test]
    fn missing_auto_copy_defaults_to_true() {
        assert!(Settings::parse("dim=40\n").auto_copy);
        assert!(!Settings::parse("auto_copy=false\n").auto_copy);
    }

    #[test]
    fn remember_selection_round_trip_and_arrow_styles() {
        assert!(!Settings::parse("dim=40\n").remember_selection);
        assert!(Settings::parse("remember_selection=true\n").remember_selection);
        assert_eq!(
            Tool::Arrow.styles(),
            &["Thon", "Đều", "Hai đầu", "Kích thước", "Kèm chữ"]
        );
        assert_eq!(
            Tool::Rectangle.styles(),
            &["Viền", "Bo góc", "Tô đặc", "Kèm chữ"]
        );
        // Tương thích ngược: style 3 của Arrow ở v3 vẫn là "Kích thước".
        let parsed = Settings::parse("version=3\ntool.3=D91698,1,3\n");
        assert_eq!(parsed.tools[Tool::Arrow.index()].style, 3);
        assert_eq!(parsed.bindings[Command::Pin.index()], Hotkey::new(CONTROL, 'P' as u16));
        assert_eq!(parsed.record_fps, 60);
    }

    #[test]
    fn theme_round_trip_and_fallback() {
        for theme in Theme::ALL {
            let s = Settings { theme, ..Settings::default() };
            assert_eq!(Settings::parse(&s.serialize()).theme, theme);
        }
        assert_eq!(Settings::parse("theme=foo\n").theme, Theme::System);
    }

    #[test]
    fn bad_values_keep_defaults() {
        let s = Settings::parse(
            "palette.99=000000\ntool.3=zz,9,9\ndim=abc\nfont=50\ntheme=invalid\nrecord_fps=144\nlast_selection=bad\ncursor_effects=x,y\nrác\n",
        );
        assert_eq!(s.tools, Settings::default().tools);
        assert_eq!(s.dim, DEFAULT_DIM);
        assert_eq!(s.font, FONTS.len() - 1);
        assert_eq!(s.theme, Theme::System);
        assert_eq!(s.record_fps, 60);
        assert_eq!(s.last_selection, None);
        assert_eq!(s.cursor_effects, CursorEffects::default());
    }

    #[test]
    fn legacy_7_color_palette_loads_cleanly() {
        let legacy = (0..7).map(|i| format!("palette.{i}=112233")).collect::<Vec<_>>().join("\n");
        let s = Settings::parse(&legacy);
        assert_eq!(s.palette[0], (0x11, 0x22, 0x33));
        assert_eq!(s.palette[7], DEFAULT_PALETTE[7]);
    }

    #[test]
    fn palette_size_round_trips_and_is_clamped() {
        let mut s = Settings::default();
        s.palette.truncate(3);
        assert_eq!(Settings::parse(&s.serialize()).palette, s.palette);
        assert_eq!(Settings::parse("palette.count=0\n").palette.len(), PALETTE_MIN);
        assert_eq!(Settings::parse("palette.count=99\n").palette.len(), PALETTE_MAX);
    }

    #[test]
    fn old_default_dim_is_upgraded_once() {
        let (s, migrated) = Settings::parse_with_migration("version=2\ndim=50\ndefault_tool=0\n");
        assert!(migrated);
        assert_eq!(s.dim, DEFAULT_DIM);
        // Người dùng v2 đã chủ động chọn "Di chuyển" thì giữ nguyên.
        assert_eq!(s.default_tool, Tool::Move);
        assert_eq!(Settings::parse("version=2\ndim=40\n").dim, 40);
        assert_eq!(Settings::parse("version=3\ndim=50\n").dim, 50);
    }

    #[test]
    fn binding_a_used_key_moves_it() {
        let mut s = Settings::default();
        let arrow = Command::Tool(Tool::Arrow);
        let removed = s.bind(Command::Tool(Tool::Line), s.bindings[arrow.index()]);
        assert_eq!(removed, Some(arrow));
        assert!(!s.bindings[arrow.index()].is_set());
    }

    #[test]
    fn global_hotkeys_must_not_steal_typing() {
        assert!(!Hotkey::new(0, 'A' as u16).allowed_globally());
        assert!(!Hotkey::new(SHIFT, 'A' as u16).allowed_globally());
        assert!(Hotkey::new(CONTROL, 'A' as u16).allowed_globally());
        assert!(Hotkey::new(0, VK_PRINT_SCREEN).allowed_globally());
        assert!(Hotkey::WIN_SHIFT_S.allowed_globally());
        assert_eq!(Hotkey::new(CONTROL | SHIFT, 'X' as u16).label(), "Ctrl+Shift+X");
        assert_eq!(Hotkey::WIN_SHIFT_S.label(), "Win+Shift+S");
    }

    #[test]
    fn default_capture_hotkeys_and_system_locked() {
        let s = Settings::default();
        assert_eq!(s.capture_hotkeys, [Hotkey::WIN_SHIFT_S, Hotkey::new(0, VK_PRINT_SCREEN)]);
        assert!(Hotkey::new(WINDOWS, 'L' as u16).is_system_locked());
        assert!(Hotkey::new(CONTROL | ALT, VK_DELETE).is_system_locked());
        assert!(!Hotkey::WIN_SHIFT_S.is_system_locked());
    }

    #[test]
    fn update_repo_round_trip_and_fallback() {
        let mut s = Settings::default();
        assert_eq!(s.update_repo, crate::update::DEFAULT_UPDATE_REPO);
        s.update_repo = "other-user/OtherRepo".into();
        assert_eq!(Settings::parse(&s.serialize()).update_repo, "other-user/OtherRepo");
        assert_eq!(
            Settings::parse("update_repo=bad/repo/extra\n").update_repo,
            crate::update::DEFAULT_UPDATE_REPO
        );
        assert_eq!(
            Settings::parse("update_repo=\n").update_repo,
            crate::update::DEFAULT_UPDATE_REPO
        );
        assert_eq!(
            Settings::parse("update_repo= /khoadev99/ChupNhanh/ \n").update_repo,
            "khoadev99/ChupNhanh"
        );
    }

    #[test]
    fn legacy_settings_migrates_move_default_to_arrow() {
        let (legacy, migrated) = Settings::parse_with_migration("default_tool=0\ndim=45\n");
        assert!(migrated);
        assert_eq!(legacy.default_tool, Tool::Arrow);
        assert_eq!(legacy.dim, 45);

        let (v2, migrated_v2) = Settings::parse_with_migration("version=2\ndefault_tool=0\n");
        assert!(!migrated_v2);
        assert_eq!(v2.default_tool, Tool::Move);

        let round_tripped = Settings::parse_with_migration(&Settings::default().serialize());
        assert!(!round_tripped.1);
        assert_eq!(round_tripped.0.default_tool, Tool::Arrow);
    }

    #[test]
    fn v3_to_v4_migration_and_new_fields_round_trip() {
        let (v3, migrated) = Settings::parse_with_migration("version=3\ndim=45\n");
        assert!(!migrated);
        assert!(!v3.ask_save_location);
        assert_eq!(v3.record_fps, 60);
        assert_eq!(v3.cursor_effects, CursorEffects::default());

        let custom = Settings {
            ask_save_location: true,
            record_fps: 30,
            cursor_effects: CursorEffects {
                highlight: true,
                big_cursor: true,
                big_cursor_color: 4,
                big_cursor_hand: true,
                click_ring: true,
                mouse_hud: true,
                click_sound: true,
                magnifier: true,
            },
            ..Settings::default()
        };
        let parsed = Settings::parse(&custom.serialize());
        assert!(parsed.ask_save_location);
        assert_eq!(parsed.record_fps, 30);
        assert_eq!(parsed.cursor_effects, custom.cursor_effects);

        let clamped = Settings::parse("record_fps=120\ncursor_effects=1,1,0,99,0,0,0,0\n");
        assert_eq!(clamped.record_fps, 60);
        assert_eq!(clamped.cursor_effects.big_cursor_color, 5);
    }
}
