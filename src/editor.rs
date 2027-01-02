//! Trạng thái vùng chọn, chọn cửa sổ 1-click, công cụ, chú thích xoay/sửa được, và xử lý chuột/phím.

use crate::paint::{self, Fonts};
use crate::settings::{Command, Rgb, Settings, TOOL_COUNT};
pub use crate::settings::Tool;

const MAX_UNDO_STEPS: usize = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Area {
    pub fn from_points(a: Point, b: Point) -> Self {
        Area { left: a.x.min(b.x), top: a.y.min(b.y), right: a.x.max(b.x), bottom: a.y.max(b.y) }
    }
    pub fn width(&self) -> f32 {
        self.right - self.left
    }
    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.left && p.x < self.right && p.y >= self.top && p.y < self.bottom
    }
    pub fn expanded(&self, pad: f32) -> Self {
        Area { left: self.left - pad, top: self.top - pad, right: self.right + pad, bottom: self.bottom + pad }
    }
    pub fn union(&self, other: Area) -> Area {
        Area {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
    pub fn intersects(&self, other: Area) -> bool {
        self.left < other.right && self.right > other.left && self.top < other.bottom && self.bottom > other.top
    }
    pub fn clamped_to(&self, bounds: Area) -> Self {
        Area {
            left: self.left.clamp(bounds.left, bounds.right),
            top: self.top.clamp(bounds.top, bounds.bottom),
            right: self.right.clamp(bounds.left, bounds.right),
            bottom: self.bottom.clamp(bounds.top, bounds.bottom),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Tool(Tool),
    Undo,
    Redo,
    Pin,
    ScrollCapture,
    RecordVideo,
    Copy,
    Save,
    Close,
    Color(usize),
    Width(usize),
    Style,
}

pub const FIRST_ROW: [Button; 18] = [
    Button::Tool(Tool::Move),
    Button::Tool(Tool::Pen),
    Button::Tool(Tool::Line),
    Button::Tool(Tool::Arrow),
    Button::Tool(Tool::Rectangle),
    Button::Tool(Tool::Ellipse),
    Button::Tool(Tool::Marker),
    Button::Tool(Tool::Text),
    Button::Tool(Tool::Number),
    Button::Tool(Tool::Pixelate),
    Button::Undo,
    Button::Redo,
    Button::Pin,
    Button::ScrollCapture,
    Button::RecordVideo,
    Button::Save,
    Button::Copy,
    Button::Close,
];

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Pen(Vec<Point>),
    Marker(Vec<Point>),
    Line(Point, Point),
    Arrow(Point, Point),
    /// Mũi tên ghi kích thước `<-- 1200 mm -->`.
    Dimension(Point, Point, String),
    /// Mũi tên kèm chữ ghi chú ở đuôi mũi tên.
    ArrowText(Point, Point, String),
    Rectangle(Point, Point),
    /// Khung chữ nhật kèm chữ ghi chú bên ngoài mép trên/dưới.
    RectText(Point, Point, String),
    Ellipse(Point, Point),
    Pixelate(Point, Point),
    Text(Point, String),
    Number(Point, u32),
}

/// Kiểu vẽ chốt lại lúc tạo, đơn vị px ở DPI 100%.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub color: Rgb,
    /// 0 mảnh, 1 vừa, 2 đậm.
    pub level: usize,
    pub line: f32,
    pub text_size: f32,
    pub style: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnnHandle {
    Start,
    End,
    Corner(i8, i8),
    Rotate,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    pub shape: Shape,
    pub look: Look,
    /// Hệ số DPI của màn hình nơi chú thích được tạo.
    pub scale: f32,
    /// Góc xoay quanh tâm hình (radian).
    pub angle: f32,
}

impl Annotation {
    pub fn new(shape: Shape, look: Look, scale: f32) -> Self {
        Annotation { shape, look, scale, angle: 0.0 }
    }

    pub fn tool(&self) -> Tool {
        match self.shape {
            Shape::Pen(_) => Tool::Pen,
            Shape::Marker(_) => Tool::Marker,
            Shape::Line(..) => Tool::Line,
            Shape::Arrow(..) | Shape::Dimension(..) | Shape::ArrowText(..) => Tool::Arrow,
            Shape::Rectangle(..) | Shape::RectText(..) => Tool::Rectangle,
            Shape::Ellipse(..) => Tool::Ellipse,
            Shape::Pixelate(..) => Tool::Pixelate,
            Shape::Text(..) => Tool::Text,
            Shape::Number(..) => Tool::Number,
        }
    }

    pub fn is_text_editable(&self) -> bool {
        matches!(
            self.shape,
            Shape::Text(..) | Shape::Dimension(..) | Shape::ArrowText(..) | Shape::RectText(..)
        )
    }

    pub fn text_content(&self) -> Option<&str> {
        match &self.shape {
            Shape::Text(_, s)
            | Shape::Dimension(_, _, s)
            | Shape::ArrowText(_, _, s)
            | Shape::RectText(_, _, s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn text_content_mut(&mut self) -> Option<&mut String> {
        match &mut self.shape {
            Shape::Text(_, s)
            | Shape::Dimension(_, _, s)
            | Shape::ArrowText(_, _, s)
            | Shape::RectText(_, _, s) => Some(s),
            _ => None,
        }
    }

    pub fn can_rotate(&self) -> bool {
        !matches!(self.shape, Shape::Pixelate(..))
    }

    pub fn rotate_point(p: Point, center: Point, angle: f32) -> Point {
        let (sin, cos) = angle.sin_cos();
        let (dx, dy) = (p.x - center.x, p.y - center.y);
        Point { x: center.x + dx * cos - dy * sin, y: center.y + dx * sin + dy * cos }
    }

    /// Khung bao ước lượng của riêng phần hình (hoặc chữ) trong hệ toạ độ chưa xoay.
    pub fn approx_bounds(&self) -> Area {
        match &self.shape {
            Shape::Pen(pts) | Shape::Marker(pts) => {
                let pad = if matches!(self.shape, Shape::Marker(_)) {
                    self.look.line * 2.0 * self.scale
                } else {
                    self.look.line * 0.5 * self.scale
                };
                let (mut l, mut t, mut r, mut b) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
                for p in pts {
                    l = l.min(p.x);
                    t = t.min(p.y);
                    r = r.max(p.x);
                    b = b.max(p.y);
                }
                if !l.is_finite() {
                    return Area::default();
                }
                Area { left: l - pad, top: t - pad, right: r + pad, bottom: b + pad }
            }
            Shape::Line(a, b)
            | Shape::Arrow(a, b)
            | Shape::Dimension(a, b, _)
            | Shape::ArrowText(a, b, _)
            | Shape::Rectangle(a, b)
            | Shape::RectText(a, b, _)
            | Shape::Ellipse(a, b)
            | Shape::Pixelate(a, b) => Area::from_points(*a, *b),
            Shape::Text(origin, content) => {
                let size = self.look.text_size * self.scale;
                let step = size * 1.25;
                let lines: Vec<&str> = content.split('\n').collect();
                let max_chars = lines.iter().map(|l| l.chars().count()).max().unwrap_or(2).max(2);
                let w = (max_chars as f32 * size * 0.62).max(48.0 * self.scale);
                let h = step * lines.len().max(1) as f32;
                let top = origin.y - step / 2.0;
                Area { left: origin.x, top, right: origin.x + w, bottom: top + h }
            }
            Shape::Number(center, _) => {
                let r = [11.0, 14.0, 19.0][self.look.level.min(2)] * self.scale;
                Area { left: center.x - r, top: center.y - r, right: center.x + r, bottom: center.y + r }
            }
        }
    }

    pub fn center(&self) -> Point {
        let b = self.approx_bounds();
        Point { x: (b.left + b.right) / 2.0, y: (b.top + b.bottom) / 2.0 }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        let shift = |p: &mut Point| {
            p.x += dx;
            p.y += dy;
        };
        match &mut self.shape {
            Shape::Pen(pts) | Shape::Marker(pts) => pts.iter_mut().for_each(shift),
            Shape::Line(a, b)
            | Shape::Arrow(a, b)
            | Shape::Dimension(a, b, _)
            | Shape::ArrowText(a, b, _)
            | Shape::Rectangle(a, b)
            | Shape::RectText(a, b, _)
            | Shape::Ellipse(a, b)
            | Shape::Pixelate(a, b) => {
                shift(a);
                shift(b);
            }
            Shape::Text(o, _) | Shape::Number(o, _) => shift(o),
        }
    }

    pub fn handles(&self) -> Vec<(AnnHandle, Point)> {
        match &self.shape {
            Shape::Line(a, b)
            | Shape::Arrow(a, b)
            | Shape::Dimension(a, b, _)
            | Shape::ArrowText(a, b, _) => {
                vec![(AnnHandle::Start, *a), (AnnHandle::End, *b)]
            }
            Shape::Rectangle(a, b)
            | Shape::RectText(a, b, _)
            | Shape::Ellipse(a, b)
            | Shape::Pixelate(a, b) => {
                let bounds = Area::from_points(*a, *b);
                let c = self.center();
                let mut out = vec![
                    (AnnHandle::Corner(-1, -1), Self::rotate_point(Point { x: bounds.left, y: bounds.top }, c, self.angle)),
                    (AnnHandle::Corner(1, -1), Self::rotate_point(Point { x: bounds.right, y: bounds.top }, c, self.angle)),
                    (AnnHandle::Corner(1, 1), Self::rotate_point(Point { x: bounds.right, y: bounds.bottom }, c, self.angle)),
                    (AnnHandle::Corner(-1, 1), Self::rotate_point(Point { x: bounds.left, y: bounds.bottom }, c, self.angle)),
                ];
                if self.can_rotate() {
                    let r = Self::rotate_point(Point { x: c.x, y: bounds.top - 24.0 * self.scale }, c, self.angle);
                    out.push((AnnHandle::Rotate, r));
                }
                out
            }
            Shape::Text(..) | Shape::Number(..) | Shape::Pen(..) | Shape::Marker(..) => {
                let bounds = self.approx_bounds();
                let c = self.center();
                let r = Self::rotate_point(Point { x: c.x, y: bounds.top - 24.0 * self.scale }, c, self.angle);
                vec![(AnnHandle::Rotate, r)]
            }
        }
    }

    pub fn hit_test(&self, p: Point) -> bool {
        let c = self.center();
        let lp = if self.angle.abs() >= 1e-4 { Self::rotate_point(p, c, -self.angle) } else { p };
        let pad = 6.0 * self.scale;
        match &self.shape {
            Shape::Pen(pts) | Shape::Marker(pts) => {
                let reach = if matches!(self.shape, Shape::Marker(_)) {
                    (self.look.line * 2.0 * self.scale).max(pad)
                } else {
                    (self.look.line * 0.6 * self.scale + 4.0 * self.scale).max(pad)
                };
                if pts.len() == 1 {
                    return (lp.x - pts[0].x).hypot(lp.y - pts[0].y) <= reach;
                }
                pts.windows(2).any(|w| dist_to_segment(lp, w[0], w[1]) <= reach)
            }
            Shape::Line(a, b) | Shape::Arrow(a, b) | Shape::Dimension(a, b, _) => {
                let reach = (self.look.line * 0.8 * self.scale + 6.0 * self.scale).max(pad + 2.0 * self.scale);
                dist_to_segment(lp, *a, *b) <= reach
            }
            Shape::ArrowText(a, b, s) => {
                let reach = (self.look.line * 0.8 * self.scale + 6.0 * self.scale).max(pad + 2.0 * self.scale);
                if dist_to_segment(lp, *a, *b) <= reach {
                    return true;
                }
                if !s.is_empty() {
                    let size = (self.look.text_size * 0.85).max(13.0) * self.scale;
                    let tw = s.split('\n').map(|l| l.chars().count()).max().unwrap_or(1) as f32 * size * 0.62;
                    let th = size * 1.25 * s.split('\n').count().max(1) as f32;
                    if let Some(o) = callout_text_origin(&self.shape, self.scale, tw, th, Area { left: -10000.0, top: -10000.0, right: 10000.0, bottom: 10000.0 }) {
                        let box_a = Area { left: o.x, top: o.y - th / 2.0, right: o.x + tw, bottom: o.y + th / 2.0 };
                        return box_a.expanded(pad).contains(lp);
                    }
                }
                false
            }
            Shape::RectText(a, b, s) => {
                if self.approx_bounds().expanded(pad).contains(lp) {
                    return true;
                }
                if !s.is_empty() {
                    let size = (self.look.text_size * 0.85).max(13.0) * self.scale;
                    let tw = s.split('\n').map(|l| l.chars().count()).max().unwrap_or(1) as f32 * size * 0.62;
                    let th = size * 1.25 * s.split('\n').count().max(1) as f32;
                    let r = Area::from_points(*a, *b);
                    let top_box = Area { left: r.left, top: r.top - th - 10.0 * self.scale, right: r.left + tw, bottom: r.top };
                    let bot_box = Area { left: r.left, top: r.bottom, right: r.left + tw, bottom: r.bottom + th + 10.0 * self.scale };
                    return top_box.expanded(pad).contains(lp) || bot_box.expanded(pad).contains(lp);
                }
                false
            }
            Shape::Number(center, _) => {
                let r = [11.0, 14.0, 19.0][self.look.level.min(2)] * self.scale + 4.0 * self.scale;
                (lp.x - center.x).hypot(lp.y - center.y) <= r
            }
            Shape::Rectangle(..) | Shape::Ellipse(..) | Shape::Pixelate(..) | Shape::Text(..) => {
                self.approx_bounds().expanded(pad).contains(lp)
            }
        }
    }
}

/// Tính điểm gốc dòng đầu tiên (y là tâm dòng đầu) cho chữ gắn kèm `ArrowText` / `RectText`.
pub fn callout_text_origin(shape: &Shape, scale: f32, text_w: f32, text_h: f32, screen: Area) -> Option<Point> {
    let pad = 4.0 * scale;
    let half_h = text_h / 2.0;
    let clamp_pt = |x: f32, y: f32| Point {
        x: x.clamp(screen.left + pad, (screen.right - text_w - pad).max(screen.left + pad)),
        y: y.clamp(screen.top + half_h + pad, (screen.bottom - half_h - pad).max(screen.top + half_h + pad)),
    };
    match shape {
        Shape::ArrowText(tail, tip, _) => {
            let x = if tip.x >= tail.x {
                tail.x - 10.0 * scale - text_w
            } else {
                tail.x + 10.0 * scale
            };
            Some(clamp_pt(x, tail.y))
        }
        Shape::RectText(a, b, _) => {
            let r = Area::from_points(*a, *b);
            let above_y = r.top - half_h - 8.0 * scale;
            let y = if above_y - half_h >= screen.top + pad {
                above_y
            } else {
                r.bottom + half_h + 8.0 * scale
            };
            Some(clamp_pt(r.left, y))
        }
        _ => None,
    }
}

/// Tay nắm vùng chọn: -1/0/1 cho mỗi trục (trái/giữa/phải, trên/giữa/dưới).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handle(pub i8, pub i8);

pub const HANDLES: [Handle; 8] = [
    Handle(-1, -1),
    Handle(0, -1),
    Handle(1, -1),
    Handle(-1, 0),
    Handle(1, 0),
    Handle(-1, 1),
    Handle(0, 1),
    Handle(1, 1),
];

#[derive(Clone, Debug)]
enum Drag {
    None,
    Selecting { start: Point, window: Option<Area> },
    Moving { grab: Point, original: Area },
    Resizing { handle: Handle, original: Area },
    Drawing,
    SelectingText,
    MoveAnnotation { idx: usize, grab: Point, original: Annotation, before: Vec<Annotation>, duplicated: bool },
    ResizeAnnotation { idx: usize, handle: AnnHandle, original: Annotation, before: Vec<Annotation> },
    RotateAnnotation { idx: usize, center: Point, start_angle: f32, base_angle: f32, original: Annotation, before: Vec<Annotation> },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Enter,
    CopyNow,
    Escape,
    Copy,
    Save,
    Paste,
    SelectAll,
    Delete,
    Undo,
    Redo,
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextKey {
    Left,
    Right,
    Home,
    End,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    None,
    Redraw,
    /// Vẽ lại và tự động cập nhật ảnh hiện tại vào clipboard (không đóng cửa sổ phủ).
    RedrawAndSyncClipboard,
    Copy,
    Save,
    Paste,
    Pin,
    ScrollCapture,
    RecordVideo,
    MoveCursor(i32, i32),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cursor {
    Arrow,
    Cross,
    Move,
    Text,
    Hand,
    ResizeHorizontal,
    ResizeVertical,
    ResizeDownRight,
    ResizeDownLeft,
}

#[derive(Clone, Copy, Debug)]
pub struct Monitor {
    pub area: Area,
    pub scale: f32,
}

pub struct ToolbarLayout {
    pub panel: Area,
    pub buttons: Vec<(Button, Area)>,
    pub dividers: Vec<Area>,
    pub scale: f32,
}

pub struct Editor {
    pub screen: Area,
    pub monitors: Vec<Monitor>,
    /// Danh sách khung cửa sổ theo thứ tự Z-order (trên cùng trước) để chọn 1-click.
    pub windows: Vec<Area>,
    pub hovered_window: Option<Area>,
    pub selection: Option<Area>,
    pub tool: Tool,
    pub settings: Settings,
    colors: [Rgb; TOOL_COUNT],
    widths: [usize; TOOL_COUNT],
    styles: [usize; TOOL_COUNT],
    pub annotations: Vec<Annotation>,
    pub annotations_rev: u64,
    undo_stack: Vec<Vec<Annotation>>,
    redo_stack: Vec<Vec<Annotation>>,
    pub selected_annotation: Option<usize>,
    /// Chú thích đang kéo dở.
    pub draft: Option<Annotation>,
    /// Ô chữ hoặc hình kèm chữ đang gõ.
    pub typing: Option<Annotation>,
    pub text_cursor: usize,
    pub text_anchor: usize,
    pub ime_composition: Option<String>,
    editing_annotation: Option<(usize, Annotation)>,
    pub hover: Option<Button>,
    pub cursor_pos: Option<Point>,
    pub ctrl_held: bool,
    pub system_dark: bool,
    pub clipboard_synced: bool,
    drag: Drag,
}

impl Editor {
    pub fn new(screen_width: f32, screen_height: f32, monitors: Vec<Monitor>) -> Self {
        Self::with_settings(screen_width, screen_height, monitors, Settings::default())
    }

    pub fn with_settings(screen_width: f32, screen_height: f32, mut monitors: Vec<Monitor>, settings: Settings) -> Self {
        let screen = Area { left: 0.0, top: 0.0, right: screen_width, bottom: screen_height };
        if monitors.is_empty() {
            monitors.push(Monitor { area: screen, scale: 1.0 });
        }
        Editor {
            screen,
            monitors,
            windows: Vec::new(),
            hovered_window: None,
            selection: None,
            tool: settings.default_tool,
            colors: std::array::from_fn(|i| {
                if settings.separate_tool_colors { settings.tools[i].color } else { settings.common_color }
            }),
            widths: std::array::from_fn(|i| {
                if settings.separate_tool_colors { settings.tools[i].width } else { settings.common_width }
            }),
            styles: std::array::from_fn(|i| settings.tools[i].style),
            settings,
            annotations: Vec::new(),
            annotations_rev: 0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            selected_annotation: None,
            draft: None,
            typing: None,
            text_cursor: 0,
            text_anchor: 0,
            ime_composition: None,
            editing_annotation: None,
            hover: None,
            cursor_pos: None,
            ctrl_held: false,
            system_dark: false,
            clipboard_synced: false,
            drag: Drag::None,
        }
    }

    fn bump_rev(&mut self) {
        self.annotations_rev = self.annotations_rev.wrapping_add(1);
    }

    pub fn is_pristine(&self) -> bool {
        self.annotations.is_empty() && self.typing.is_none() && self.draft.is_none()
    }

    pub fn set_ctrl(&mut self, held: bool) -> Action {
        if self.ctrl_held == held {
            return Action::None;
        }
        self.ctrl_held = held;
        Action::Redraw
    }

    /// Kính lúp chỉ hiện khi giữ `Ctrl` trong lúc chưa chọn vùng hoặc đang kéo/đổi cỡ vùng chọn.
    pub fn show_magnifier(&self) -> bool {
        self.ctrl_held
            && (self.selection.is_none()
                || matches!(self.drag, Drag::Selecting { .. } | Drag::Resizing { .. }))
    }

    pub fn is_selecting_or_resizing(&self) -> bool {
        matches!(self.drag, Drag::Selecting { .. } | Drag::Resizing { .. })
    }

    /// Đặt vùng chọn nhớ từ lần trước (kẹp trong màn hình hiện tại).
    pub fn set_initial_selection(&mut self, area: Area) {
        let clamped = area.clamped_to(self.screen);
        if clamped.width() >= 10.0 && clamped.height() >= 10.0 {
            self.selection = Some(clamped);
            self.hovered_window = None;
        }
    }

    pub fn is_dark(&self) -> bool {
        self.settings.theme.is_dark(self.system_dark)
    }

    fn selected_ann(&self) -> Option<&Annotation> {
        if self.tool == Tool::Move {
            self.selected_annotation.and_then(|i| self.annotations.get(i))
        } else {
            None
        }
    }

    pub fn active_tool(&self) -> Tool {
        self.selected_ann().map_or(self.tool, Annotation::tool)
    }

    pub fn color(&self) -> Rgb {
        self.selected_ann().map_or(self.colors[self.tool.index()], |a| a.look.color)
    }

    pub fn width(&self) -> usize {
        self.selected_ann().map_or(self.widths[self.tool.index()], |a| a.look.level)
    }

    pub fn style(&self) -> usize {
        self.selected_ann().map_or(self.styles[self.tool.index()], |a| a.look.style)
    }

    pub fn style_name(&self) -> Option<&'static str> {
        let styles = self.active_tool().styles();
        if styles.len() > 1 {
            styles.get(self.style()).copied()
        } else {
            None
        }
    }

    /// Công cụ riêng màu thì chỉ đổi công cụ đang chọn. Đang ở "di chuyển" thì đổi tất cả.
    fn set_color(&mut self, color: Rgb) {
        if self.settings.separate_tool_colors && self.tool != Tool::Move {
            self.colors[self.tool.index()] = color;
        } else {
            self.colors = [color; TOOL_COUNT];
        }
    }

    fn set_width(&mut self, width: usize) {
        if self.settings.separate_tool_colors && self.tool != Tool::Move {
            self.widths[self.tool.index()] = width;
        } else {
            self.widths = [width; TOOL_COUNT];
        }
    }

    fn look(&self, tool: Tool) -> Look {
        let level = self.widths[tool.index()];
        Look {
            color: self.colors[tool.index()],
            level,
            line: self.settings.line_widths[level] as f32,
            text_size: self.settings.text_sizes[level] as f32,
            style: self.styles[tool.index()],
        }
    }

    pub fn monitor_at(&self, p: Point) -> Monitor {
        *self.monitors.iter().find(|m| m.area.contains(p)).unwrap_or(&self.monitors[0])
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn is_dragging(&self) -> bool {
        !matches!(self.drag, Drag::None)
    }

    pub fn toolbar(&self) -> Option<ToolbarLayout> {
        let selection = self.selection?;
        if matches!(self.drag, Drag::Selecting { .. }) {
            return None;
        }
        // Đặt thanh công cụ trên màn hình chứa góc dưới phải của vùng chọn.
        let anchor = Point { x: selection.right - 1.0, y: selection.bottom - 1.0 };
        let monitor = self.monitor_at(anchor);
        let scale = monitor.scale;
        let cell = 30.0 * scale;
        let pad = 6.0 * scale;
        let row_gap = 4.0 * scale;
        let div = 8.0 * scale;
        let hide_colors = self.active_tool() == Tool::Pixelate && self.style() == 0;
        let palette_len = if hide_colors { 0 } else { self.settings.palette.len() };
        let has_style = self.active_tool().styles().len() > 1;

        let row1_w = FIRST_ROW.len() as f32 * cell + 3.0 * div + 2.0 * pad;
        let row2_style_min = if has_style { 4.0 * cell } else { 0.0 };
        let row2_divs = usize::from(!hide_colors) + usize::from(has_style);
        let row2_w = (palette_len + 3) as f32 * cell
            + row2_style_min
            + row2_divs as f32 * div
            + 2.0 * pad;
        let width = row1_w.max(row2_w);
        let extra = width - row1_w;
        let height = 2.0 * cell + row_gap + 2.0 * pad;
        let gap = 10.0 * scale;
        let bounds = monitor.area;
        let left = (selection.right - width).min(bounds.right - width).max(bounds.left);
        let top = if selection.bottom + gap + height <= bounds.bottom {
            selection.bottom + gap
        } else if selection.top - gap - height >= bounds.top {
            selection.top - gap - height
        } else {
            (selection.bottom - gap - height).min(bounds.bottom - height).max(bounds.top)
        };
        let panel = Area { left, top, right: left + width, bottom: top + height };
        let y0 = top + pad;
        let y1 = y0 + cell + row_gap;
        let make_cell = |x: f32, y: f32, w: f32| Area { left: x, top: y, right: x + w, bottom: y + cell };
        let make_div = |x: f32, y: f32| Area {
            left: x,
            top: y + 5.0 * scale,
            right: x + scale,
            bottom: y + cell - 5.0 * scale,
        };

        let mut buttons = Vec::with_capacity(FIRST_ROW.len() + palette_len + 4);
        let mut dividers = Vec::with_capacity(5);

        // Hàng 1: [10 công cụ] | [Undo, Redo] | [Ghim, Cuộn, Quay] | [Lưu, Chép, Đóng]
        for (i, b) in FIRST_ROW.iter().enumerate() {
            let offset = if i >= 15 {
                extra + 3.0 * div
            } else if i >= 12 {
                extra + 2.0 * div
            } else if i >= 10 {
                extra + div
            } else {
                0.0
            };
            buttons.push((*b, make_cell(left + pad + i as f32 * cell + offset, y0, cell)));
        }
        dividers.push(make_div(left + pad + 10.0 * cell + extra + 3.5 * scale, y0));
        dividers.push(make_div(left + pad + 12.0 * cell + extra + div + 3.5 * scale, y0));
        dividers.push(make_div(left + pad + 15.0 * cell + extra + 2.0 * div + 3.5 * scale, y0));

        // Hàng 2: [Bảng màu?] | [3 độ dày] | [Nút đổi kiểu?]
        let mut cursor_x = left + pad;
        if !hide_colors {
            for i in 0..palette_len {
                buttons.push((Button::Color(i), make_cell(cursor_x + i as f32 * cell, y1, cell)));
            }
            cursor_x += palette_len as f32 * cell;
            dividers.push(make_div(cursor_x + 3.5 * scale, y1));
            cursor_x += div;
        }
        for i in 0..3 {
            buttons.push((Button::Width(i), make_cell(cursor_x + i as f32 * cell, y1, cell)));
        }
        cursor_x += 3.0 * cell;
        if has_style {
            dividers.push(make_div(cursor_x + 3.5 * scale, y1));
            cursor_x += div;
            let remaining = (panel.right - pad - cursor_x).max(cell);
            let style_w = if hide_colors { remaining.min(132.0 * scale) } else { remaining };
            buttons.push((Button::Style, make_cell(cursor_x, y1, style_w)));
        }
        Some(ToolbarLayout { panel, buttons, dividers, scale })
    }

    pub fn handle_position(area: Area, handle: Handle) -> Point {
        let pick = |low: f32, high: f32, side: i8| match side {
            -1 => low,
            1 => high,
            _ => (low + high) / 2.0,
        };
        Point { x: pick(area.left, area.right, handle.0), y: pick(area.top, area.bottom, handle.1) }
    }

    fn handle_at(&self, p: Point) -> Option<Handle> {
        let selection = self.selection?;
        let reach = 7.0 * self.monitor_at(p).scale;
        HANDLES.into_iter().find(|h| {
            let q = Self::handle_position(selection, *h);
            (p.x - q.x).abs() <= reach && (p.y - q.y).abs() <= reach
        })
    }

    fn ann_handle_at(&self, p: Point) -> Option<(usize, AnnHandle)> {
        if self.tool != Tool::Move {
            return None;
        }
        let idx = self.selected_annotation?;
        let ann = self.annotations.get(idx)?;
        let reach = 8.0 * ann.scale;
        ann.handles()
            .into_iter()
            .find(|(_, hp)| (p.x - hp.x).hypot(p.y - hp.y) <= reach)
            .map(|(h, _)| (idx, h))
    }

    pub fn cursor(&self, p: Point) -> Cursor {
        if let Some(toolbar) = self.toolbar()
            && toolbar.panel.contains(p)
        {
            return Cursor::Hand;
        }
        if let Drag::RotateAnnotation { .. } = self.drag {
            return Cursor::Hand;
        }
        if let Drag::MoveAnnotation { .. } = self.drag {
            return Cursor::Move;
        }
        if let Some((_, ah)) = self.ann_handle_at(p) {
            return match ah {
                AnnHandle::Rotate => Cursor::Hand,
                AnnHandle::Start | AnnHandle::End => Cursor::Move,
                AnnHandle::Corner(x, y) if x == y => Cursor::ResizeDownRight,
                AnnHandle::Corner(..) => Cursor::ResizeDownLeft,
            };
        }
        let handle = match self.drag {
            Drag::Resizing { handle, .. } => Some(handle),
            Drag::None => self.handle_at(p),
            _ => None,
        };
        if let Some(Handle(x, y)) = handle {
            return match (x, y) {
                (0, _) => Cursor::ResizeVertical,
                (_, 0) => Cursor::ResizeHorizontal,
                _ if x == y => Cursor::ResizeDownRight,
                _ => Cursor::ResizeDownLeft,
            };
        }
        match self.selection {
            Some(s) if s.contains(p) => match self.tool {
                Tool::Move => Cursor::Move,
                Tool::Text => Cursor::Text,
                _ => Cursor::Cross,
            },
            _ => Cursor::Cross,
        }
    }

    fn save_undo(&mut self, before: Vec<Annotation>) {
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(before);
        self.redo_stack.clear();
        self.bump_rev();
    }

    fn edited(&mut self) -> Action {
        if self.settings.auto_copy && self.selection.is_some() {
            self.clipboard_synced = true;
            Action::RedrawAndSyncClipboard
        } else {
            self.clipboard_synced = false;
            Action::Redraw
        }
    }

    fn typing_text_mut(&mut self) -> Option<&mut String> {
        self.typing.as_mut().and_then(Annotation::text_content_mut)
    }

    pub fn typing_text(&self) -> Option<&str> {
        self.typing.as_ref().and_then(Annotation::text_content)
    }

    fn typing_allows_newlines(&self) -> bool {
        !matches!(self.typing, Some(Annotation { shape: Shape::Dimension(..), .. }))
    }

    fn begin_edit_annotation(&mut self, idx: usize) {
        let orig = self.annotations.remove(idx);
        let Some(len) = orig.text_content().map(|s| s.chars().count()) else {
            self.annotations.insert(idx, orig);
            return;
        };
        self.bump_rev();
        self.selected_annotation = None;
        self.editing_annotation = Some((idx, orig.clone()));
        self.typing = Some(orig);
        self.text_cursor = len;
        self.text_anchor = len;
        self.ime_composition = None;
    }

    /// Trả về `(đã huỷ ô gõ, có thay đổi danh sách annotations)`.
    fn cancel_typing(&mut self) -> (bool, bool) {
        self.ime_composition = None;
        let Some(ann) = self.typing.take() else {
            return (false, false);
        };
        self.text_cursor = 0;
        self.text_anchor = 0;
        if let Some((idx, orig)) = self.editing_annotation.take() {
            let pos = idx.min(self.annotations.len());
            self.annotations.insert(pos, orig);
            self.selected_annotation = Some(pos);
            self.bump_rev();
            return (true, true);
        }
        // Với hình kèm chữ mới vẽ, bấm Esc sẽ giữ lại phần hình sạch thay vì xoá mất.
        let keep_bare_shape = matches!(
            ann.shape,
            Shape::Dimension(..) | Shape::ArrowText(..) | Shape::RectText(..)
        );
        if keep_bare_shape {
            let mut bare = ann;
            if let Some(s) = bare.text_content_mut() {
                s.clear();
            }
            self.push(bare);
            return (true, true);
        }
        (true, false)
    }

    pub fn commit_text(&mut self) -> bool {
        self.ime_composition = None;
        let Some(ann) = self.typing.take() else { return false };
        let keep = match &ann.shape {
            Shape::Text(_, s) => !s.trim().is_empty(),
            Shape::Dimension(..) | Shape::ArrowText(..) | Shape::RectText(..) => true,
            _ => false,
        };
        self.text_cursor = 0;
        self.text_anchor = 0;
        if let Some((idx, orig)) = self.editing_annotation.take() {
            let mut before = self.annotations.clone();
            before.insert(idx.min(before.len()), orig.clone());
            if keep {
                if ann == orig {
                    // Không thay đổi gì thì trả về chỗ cũ mà không ghi lịch sử undo.
                    let pos = idx.min(self.annotations.len());
                    self.annotations.insert(pos, orig);
                    self.bump_rev();
                    return false;
                }
                self.save_undo(before);
                let pos = idx.min(self.annotations.len());
                self.annotations.insert(pos, ann);
            } else {
                self.save_undo(before);
            }
            return true;
        }
        if keep {
            let before = self.annotations.clone();
            self.save_undo(before);
            self.annotations.push(ann);
            return true;
        }
        false
    }

    fn push(&mut self, annotation: Annotation) {
        let before = self.annotations.clone();
        self.save_undo(before);
        self.annotations.push(annotation);
    }

    fn annotation(&self, shape: Shape, at: Point) -> Annotation {
        Annotation::new(shape, self.look(self.tool), self.monitor_at(at).scale)
    }

    /// Trả về chỉ số ký tự nếu `p` nằm trong hộp chữ đang gõ.
    fn hit_typing_char(&self, p: Point, fonts: &Fonts) -> Option<usize> {
        let ann = self.typing.as_ref()?;
        let content = ann.text_content()?;
        let c = ann.center();
        let lp = if ann.angle.abs() >= 1e-4 { Annotation::rotate_point(p, c, -ann.angle) } else { p };
        let font = fonts.text.as_ref().unwrap_or(&fonts.bold);
        let s = ann.scale;
        let lines: Vec<&str> = content.split('\n').collect();
        match &ann.shape {
            Shape::Text(origin, _) => {
                let size = ann.look.text_size * s;
                let step = paint::line_height(font, size);
                let top = origin.y - step / 2.0;
                let widest = lines.iter().map(|t| paint::text_width(font, size, t)).fold(0.0, f32::max);
                let pad = 6.0 * s;
                let box_a = Area {
                    left: origin.x - pad,
                    top: top - pad * 0.6,
                    right: origin.x + widest.max(60.0 * s) + pad,
                    bottom: top + step * lines.len().max(1) as f32 + pad * 0.6,
                };
                if !box_a.contains(lp) {
                    return None;
                }
                let row = ((lp.y - top) / step).floor().clamp(0.0, (lines.len().saturating_sub(1)) as f32) as usize;
                let col = paint::char_index_at(font, size, lines[row], lp.x - origin.x);
                let base: usize = lines[..row].iter().map(|l| l.chars().count() + 1).sum();
                Some(base + col)
            }
            Shape::ArrowText(..) | Shape::RectText(..) => {
                let size = (ann.look.text_size * 0.85).max(13.0) * s;
                let step = paint::line_height(font, size);
                let widest = lines.iter().map(|t| paint::text_width(font, size, t)).fold(0.0, f32::max);
                let total_h = step * lines.len().max(1) as f32;
                let origin = callout_text_origin(&ann.shape, s, widest.max(48.0 * s), total_h, self.screen)?;
                let top = origin.y - total_h / 2.0;
                let pad = 6.0 * s;
                let box_a = Area {
                    left: origin.x - pad,
                    top: top - pad * 0.6,
                    right: origin.x + widest.max(48.0 * s) + pad,
                    bottom: top + total_h + pad * 0.6,
                };
                if !box_a.contains(lp) {
                    return None;
                }
                let row = ((lp.y - top) / step).floor().clamp(0.0, (lines.len().saturating_sub(1)) as f32) as usize;
                let col = paint::char_index_at(font, size, lines[row], lp.x - origin.x);
                let base: usize = lines[..row].iter().map(|l| l.chars().count() + 1).sum();
                Some(base + col)
            }
            Shape::Dimension(tail, tip, _) => {
                let (dx, dy) = (tip.x - tail.x, tip.y - tail.y);
                let length = dx.hypot(dy);
                if length < 1.0 {
                    return None;
                }
                let font_size = (ann.look.text_size * s * 0.72).max(12.0 * s);
                let text_w = paint::text_width(font, font_size, content);
                let text_h = paint::line_height(font, font_size);
                let pad_x = 7.0 * s;
                let pad_y = 3.0 * s;
                let box_w = (text_w + pad_x * 2.0).max(34.0 * s);
                let box_h = text_h + pad_y * 2.0;
                let split_gap = box_w + 6.0 * s;
                let head = (ann.look.line * s * 4.0).min(length * 0.42);
                let mut ang = dy.atan2(dx);
                if ang > std::f32::consts::FRAC_PI_2 {
                    ang -= std::f32::consts::PI;
                } else if ang < -std::f32::consts::FRAC_PI_2 {
                    ang += std::f32::consts::PI;
                }
                let lift = if length > split_gap + head * 2.0 { 0.0 } else { -(box_h * 0.72) };
                let mid_x = (tail.x + tip.x) / 2.0 - ang.sin() * lift;
                let mid_y = (tail.y + tip.y) / 2.0 + ang.cos() * lift;
                let local = Annotation::rotate_point(lp, Point { x: mid_x, y: mid_y }, -ang);
                let pill = Area {
                    left: mid_x - box_w / 2.0,
                    top: mid_y - box_h / 2.0,
                    right: mid_x + box_w / 2.0,
                    bottom: mid_y + box_h / 2.0,
                };
                if !pill.expanded(4.0 * s).contains(local) {
                    return None;
                }
                let tx = mid_x - text_w / 2.0;
                Some(paint::char_index_at(font, font_size, content, local.x - tx))
            }
            _ => None,
        }
    }

    pub fn set_ime_composition(&mut self, comp: Option<String>) -> Action {
        if self.typing.is_none() {
            let changed = self.ime_composition.take().is_some();
            return if changed { Action::Redraw } else { Action::None };
        }
        let next = comp.filter(|s| !s.is_empty());
        if self.ime_composition == next {
            return Action::None;
        }
        self.ime_composition = next;
        Action::Redraw
    }

    pub fn commit_ime(&mut self, text: &str) -> Action {
        self.ime_composition = None;
        if self.typing.is_none() || text.is_empty() {
            return Action::Redraw;
        }
        self.paste_text(text)
    }

    fn press_button(&mut self, button: Button) -> Action {
        match button {
            Button::Tool(tool) => {
                let committed = self.commit_text();
                self.tool = tool;
                if tool != Tool::Move {
                    self.selected_annotation = None;
                }
                if committed {
                    return self.edited();
                }
            }
            Button::Color(i) => {
                let c = self.settings.palette[i];
                if self.tool == Tool::Move
                    && let Some(idx) = self.selected_annotation
                    && idx < self.annotations.len()
                {
                    if self.annotations[idx].look.color != c {
                        let before = self.annotations.clone();
                        self.save_undo(before);
                        self.annotations[idx].look.color = c;
                        return self.edited();
                    }
                    return Action::None;
                }
                self.set_color(c);
                self.restyle_text();
            }
            Button::Width(i) => {
                if self.tool == Tool::Move
                    && let Some(idx) = self.selected_annotation
                    && idx < self.annotations.len()
                {
                    if self.annotations[idx].look.level != i {
                        let before = self.annotations.clone();
                        self.save_undo(before);
                        let look = &mut self.annotations[idx].look;
                        look.level = i;
                        look.line = self.settings.line_widths[i] as f32;
                        look.text_size = self.settings.text_sizes[i] as f32;
                        return self.edited();
                    }
                    return Action::None;
                }
                self.set_width(i);
                self.restyle_text();
            }
            Button::Style => {
                if self.tool == Tool::Move
                    && let Some(idx) = self.selected_annotation
                    && idx < self.annotations.len()
                {
                    let len = self.annotations[idx].tool().styles().len();
                    if len > 1 {
                        let before = self.annotations.clone();
                        self.save_undo(before);
                        let ann = &mut self.annotations[idx];
                        let next = (ann.look.style + 1) % len;
                        ann.look.style = next;
                        match &ann.shape {
                            Shape::Arrow(a, b)
                            | Shape::Dimension(a, b, _)
                            | Shape::ArrowText(a, b, _) => {
                                let existing = ann.text_content().unwrap_or("").to_string();
                                ann.shape = match next {
                                    3 => Shape::Dimension(*a, *b, existing),
                                    4 => Shape::ArrowText(*a, *b, existing),
                                    _ => Shape::Arrow(*a, *b),
                                };
                            }
                            Shape::Rectangle(a, b) | Shape::RectText(a, b, _) => {
                                let existing = ann.text_content().unwrap_or("").to_string();
                                ann.shape = if next == 3 {
                                    Shape::RectText(*a, *b, existing)
                                } else {
                                    Shape::Rectangle(*a, *b)
                                };
                            }
                            _ => {}
                        }
                        return self.edited();
                    }
                    return Action::None;
                }
                let len = self.tool.styles().len();
                if len > 1 {
                    let idx = self.tool.index();
                    self.styles[idx] = (self.styles[idx] + 1) % len;
                    self.restyle_text();
                }
            }
            Button::Undo => return self.key(Key::Undo),
            Button::Redo => return self.key(Key::Redo),
            Button::Pin => return self.command(Command::Pin),
            Button::ScrollCapture => return self.command(Command::ScrollCapture),
            Button::RecordVideo => return self.command(Command::RecordVideo),
            Button::Copy => return self.key(Key::Copy),
            Button::Save => return self.key(Key::Save),
            Button::Close => return Action::Close,
        }
        Action::Redraw
    }

    fn restyle_text(&mut self) {
        if let Some(tool) = self.typing.as_ref().map(Annotation::tool) {
            let look = self.look(tool);
            if let Some(t) = &mut self.typing {
                t.look = look;
            }
        }
    }

    /// Dịch chú thích đang chọn (nếu có) hoặc vùng chọn theo `(dx, dy)` pixel.
    pub fn nudge(&mut self, dx: f32, dy: f32) -> Action {
        if self.tool == Tool::Move
            && let Some(idx) = self.selected_annotation
            && idx < self.annotations.len()
        {
            if dx == 0.0 && dy == 0.0 {
                return Action::None;
            }
            let before = self.annotations.clone();
            self.save_undo(before);
            self.annotations[idx].translate(dx, dy);
            return self.edited();
        }
        let Some(s) = self.selection else { return Action::None };
        let dx = dx.clamp(-s.left, self.screen.right - s.right);
        let dy = dy.clamp(-s.top, self.screen.bottom - s.bottom);
        if dx == 0.0 && dy == 0.0 {
            return Action::None;
        }
        self.selection = Some(Area {
            left: s.left + dx,
            top: s.top + dy,
            right: s.right + dx,
            bottom: s.bottom + dy,
        });
        self.edited()
    }

    /// Lăn chuột: đổi độ dày nét / cỡ chữ (hoặc áp dụng ngay lên hình đang chọn).
    pub fn wheel(&mut self, delta: i32) -> Action {
        if self.is_dragging() || self.selection.is_none() || delta == 0 {
            return Action::None;
        }
        let step = if delta > 0 { 1 } else { -1 };
        if self.tool == Tool::Move
            && let Some(idx) = self.selected_annotation
            && idx < self.annotations.len()
        {
            let cur = self.annotations[idx].look.level as i32;
            let next = (cur + step).clamp(0, 2) as usize;
            if next == cur as usize {
                return Action::None;
            }
            let before = self.annotations.clone();
            self.save_undo(before);
            let look = &mut self.annotations[idx].look;
            look.level = next;
            look.line = self.settings.line_widths[next] as f32;
            look.text_size = self.settings.text_sizes[next] as f32;
            return self.edited();
        }
        let cur = self.width() as i32;
        let next = (cur + step).clamp(0, 2) as usize;
        if next == cur as usize {
            return Action::None;
        }
        self.set_width(next);
        self.restyle_text();
        Action::Redraw
    }

    /// Chuột phải: huỷ gõ chữ, bỏ chọn hình, bỏ vùng chọn rỗng, hoặc thoát.
    pub fn right_click(&mut self) -> Action {
        if self.is_dragging() {
            return Action::None;
        }
        let (was_typing, mutated) = self.cancel_typing();
        if was_typing {
            return if mutated { self.edited() } else { Action::Redraw };
        }
        if self.selected_annotation.take().is_some() {
            return Action::Redraw;
        }
        if self.selection.is_some() && self.annotations.is_empty() {
            self.selection = None;
            self.clipboard_synced = false;
            self.hover = None;
            return Action::Redraw;
        }
        if self.selection.is_none() {
            return Action::Close;
        }
        Action::None
    }

    /// Nhấp đúp: chọn cả từ khi đang gõ chữ, hoặc mở sửa chú thích chữ / hình kèm chữ khi ở công cụ Di chuyển.
    pub fn double_click(&mut self, p: Point) -> Action {
        self.double_click_with(p, None)
    }

    pub fn double_click_with(&mut self, p: Point, fonts: Option<&Fonts>) -> Action {
        if self.typing.is_some() {
            if let Some(idx) = fonts.and_then(|f| self.hit_typing_char(p, f))
                && let Some(text) = self.typing_text()
            {
                let (lo, hi) = paint::word_range_at(text, idx);
                self.text_anchor = lo;
                self.text_cursor = hi;
                return Action::Redraw;
            }
            return Action::None;
        }
        if self.tool != Tool::Move || self.is_dragging() {
            return Action::None;
        }
        if let Some((idx, _)) = self
            .annotations
            .iter()
            .enumerate()
            .rev()
            .find(|(_, a)| a.is_text_editable() && a.hit_test(p))
        {
            self.begin_edit_annotation(idx);
            return Action::Redraw;
        }
        Action::None
    }

    /// Lệnh gọi bằng phím tắt. Bấm lặp lại phím công cụ đang chọn sẽ xoay qua các kiểu vẽ.
    pub fn command(&mut self, command: Command) -> Action {
        match command {
            Command::Copy => self.key(Key::Copy),
            Command::Save => self.key(Key::Save),
            Command::Undo => self.key(Key::Undo),
            Command::Redo => self.key(Key::Redo),
            Command::Pin => {
                self.commit_text();
                self.selected_annotation = None;
                if self.selection.is_none() {
                    return Action::None;
                }
                Action::Pin
            }
            Command::ScrollCapture => {
                self.commit_text();
                self.selected_annotation = None;
                if self.selection.is_none() {
                    return Action::None;
                }
                Action::ScrollCapture
            }
            Command::RecordVideo => {
                self.commit_text();
                self.selected_annotation = None;
                if self.selection.is_none() {
                    return Action::None;
                }
                Action::RecordVideo
            }
            Command::Tool(tool) => {
                if self.is_dragging() {
                    return Action::None;
                }
                if self.typing.is_none() && self.tool == tool && tool.styles().len() > 1 {
                    return self.press_button(Button::Style);
                }
                self.press_button(Button::Tool(tool))
            }
        }
    }

    pub fn mouse_down(&mut self, p: Point) -> Action {
        self.mouse_down_with(p, false, None)
    }

    pub fn mouse_down_with(&mut self, p: Point, ctrl: bool, fonts: Option<&Fonts>) -> Action {
        self.ctrl_held = ctrl;
        if let Some(toolbar) = self.toolbar()
            && toolbar.panel.contains(p)
        {
            return match toolbar.buttons.iter().find(|(_, a)| a.contains(p)) {
                Some((button, _)) => self.press_button(*button),
                None => Action::None,
            };
        }
        // Bấm vào chính khung chữ đang gõ -> đặt con trỏ / kéo bôi đen thay vì chốt chữ.
        if self.typing.is_some()
            && let Some(f) = fonts
            && let Some(char_idx) = self.hit_typing_char(p, f)
        {
            self.text_cursor = char_idx;
            self.text_anchor = char_idx;
            self.drag = Drag::SelectingText;
            return Action::Redraw;
        }
        let committed = self.commit_text();
        if let Some(selection) = self.selection {
            // Ưu tiên tay nắm của chú thích đang chọn (có thể nằm sát mép hoặc hơi ngoài vùng chọn).
            if let Some((idx, ah)) = self.ann_handle_at(p) {
                let original = self.annotations[idx].clone();
                let before = self.annotations.clone();
                self.drag = match ah {
                    AnnHandle::Rotate => {
                        let center = original.center();
                        let start_angle = (p.y - center.y).atan2(p.x - center.x);
                        let base_angle = original.angle;
                        Drag::RotateAnnotation { idx, center, start_angle, base_angle, original, before }
                    }
                    handle => Drag::ResizeAnnotation { idx, handle, original, before },
                };
                return if committed { self.edited() } else { Action::Redraw };
            }
            if let Some(handle) = self.handle_at(p) {
                self.selected_annotation = None;
                self.drag = Drag::Resizing { handle, original: selection };
                return if committed { self.edited() } else { Action::Redraw };
            }
            if selection.contains(p) {
                match self.tool {
                    Tool::Move => {
                        if let Some((idx, _)) =
                            self.annotations.iter().enumerate().rev().find(|(_, a)| a.hit_test(p))
                        {
                            if ctrl {
                                // Giữ Ctrl + kéo để nhân bản hình ngay tại chỗ.
                                let before = self.annotations.clone();
                                let cloned = self.annotations[idx].clone();
                                let new_idx = self.annotations.len();
                                self.annotations.push(cloned.clone());
                                self.bump_rev();
                                self.selected_annotation = Some(new_idx);
                                self.drag = Drag::MoveAnnotation {
                                    idx: new_idx,
                                    grab: p,
                                    original: cloned,
                                    before,
                                    duplicated: true,
                                };
                            } else {
                                self.selected_annotation = Some(idx);
                                let original = self.annotations[idx].clone();
                                let before = self.annotations.clone();
                                self.drag = Drag::MoveAnnotation {
                                    idx,
                                    grab: p,
                                    original,
                                    before,
                                    duplicated: false,
                                };
                            }
                        } else {
                            self.selected_annotation = None;
                            self.drag = Drag::Moving { grab: p, original: selection };
                        }
                    }
                    Tool::Text => {
                        if let Some((idx, _)) = self
                            .annotations
                            .iter()
                            .enumerate()
                            .rev()
                            .find(|(_, a)| a.is_text_editable() && a.hit_test(p))
                        {
                            self.begin_edit_annotation(idx);
                        } else {
                            self.typing = Some(self.annotation(Shape::Text(p, String::new()), p));
                            self.text_cursor = 0;
                            self.text_anchor = 0;
                        }
                    }
                    Tool::Number => {
                        let next = 1 + self
                            .annotations
                            .iter()
                            .filter(|a| matches!(a.shape, Shape::Number(..)))
                            .count() as u32;
                        let badge = self.annotation(Shape::Number(p, next), p);
                        self.push(badge);
                        return self.edited();
                    }
                    tool => {
                        let shape = match tool {
                            Tool::Pen => Shape::Pen(vec![p]),
                            Tool::Marker => Shape::Marker(vec![p]),
                            Tool::Line => Shape::Line(p, p),
                            Tool::Arrow if self.style() == 3 => Shape::Dimension(p, p, String::new()),
                            Tool::Arrow if self.style() == 4 => Shape::ArrowText(p, p, String::new()),
                            Tool::Arrow => Shape::Arrow(p, p),
                            Tool::Rectangle if self.style() == 3 => Shape::RectText(p, p, String::new()),
                            Tool::Rectangle => Shape::Rectangle(p, p),
                            Tool::Ellipse => Shape::Ellipse(p, p),
                            _ => Shape::Pixelate(p, p),
                        };
                        self.draft = Some(self.annotation(shape, p));
                        self.drag = Drag::Drawing;
                    }
                }
                return if committed { self.edited() } else { Action::Redraw };
            }
            // Đã có chú thích thì bấm ra ngoài không được xoá mất công vẽ.
            if !self.annotations.is_empty() {
                self.selected_annotation = None;
                return if committed { self.edited() } else { Action::Redraw };
            }
        }
        let window = if self.selection.is_none() { self.hovered_window } else { None };
        self.drag = Drag::Selecting { start: p, window };
        self.selection = Some(Area::from_points(p, p));
        self.clipboard_synced = false;
        Action::Redraw
    }

    /// `constrain` là khi giữ Shift: đường 45 độ, hình vuông, hình tròn, xoay nấc 15°, dời thẳng hàng.
    pub fn mouse_move(&mut self, p: Point, constrain: bool) -> Action {
        self.mouse_move_with(p, constrain, self.ctrl_held, None)
    }

    pub fn mouse_move_with(&mut self, p: Point, constrain: bool, ctrl: bool, fonts: Option<&Fonts>) -> Action {
        let screen = self.screen;
        let p = Point { x: p.x.clamp(0.0, screen.right), y: p.y.clamp(0.0, screen.bottom) };
        let ctrl_changed = self.ctrl_held != ctrl;
        self.ctrl_held = ctrl;
        self.cursor_pos = Some(p);
        match self.drag.clone() {
            Drag::None => {
                if self.selection.is_none() {
                    self.hovered_window = self.windows.iter().copied().find(|w| w.contains(p));
                    return Action::Redraw;
                }
                let hover = self
                    .toolbar()
                    .and_then(|t| t.buttons.iter().find(|(_, a)| a.contains(p)).map(|(b, _)| *b));
                if hover == self.hover && !ctrl_changed {
                    return Action::None;
                }
                self.hover = hover;
            }
            Drag::SelectingText => {
                if let Some(f) = fonts
                    && let Some(char_idx) = self.hit_typing_char(p, f)
                {
                    self.text_cursor = char_idx;
                }
            }
            Drag::Selecting { start, .. } => {
                if (p.x - start.x).abs() >= 3.0 || (p.y - start.y).abs() >= 3.0 {
                    self.hovered_window = None;
                }
                self.selection = Some(Area::from_points(start, p));
            }
            Drag::Moving { grab, original } => {
                let dx = (p.x - grab.x).clamp(-original.left, screen.right - original.right);
                let dy = (p.y - grab.y).clamp(-original.top, screen.bottom - original.bottom);
                self.selection = Some(Area {
                    left: original.left + dx,
                    top: original.top + dy,
                    right: original.right + dx,
                    bottom: original.bottom + dy,
                });
            }
            Drag::Resizing { handle, original } => {
                let mut a = Point { x: original.left, y: original.top };
                let mut b = Point { x: original.right, y: original.bottom };
                match handle.0 {
                    -1 => a.x = p.x,
                    1 => b.x = p.x,
                    _ => {}
                }
                match handle.1 {
                    -1 => a.y = p.y,
                    1 => b.y = p.y,
                    _ => {}
                }
                self.selection = Some(Area::from_points(a, b));
            }
            Drag::Drawing => {
                if let Some(draft) = &mut self.draft {
                    match &mut draft.shape {
                        Shape::Pen(points) | Shape::Marker(points) => points.push(p),
                        Shape::Line(a, b)
                        | Shape::Arrow(a, b)
                        | Shape::Dimension(a, b, _)
                        | Shape::ArrowText(a, b, _) => {
                            *b = if constrain { snap_angle(*a, p) } else { p };
                        }
                        Shape::Rectangle(a, b)
                        | Shape::RectText(a, b, _)
                        | Shape::Ellipse(a, b)
                        | Shape::Pixelate(a, b) => {
                            *b = if constrain { snap_square(*a, p) } else { p };
                        }
                        Shape::Text(..) | Shape::Number(..) => {}
                    }
                }
            }
            Drag::MoveAnnotation { idx, grab, original, .. } => {
                if let Some(target) = self.annotations.get_mut(idx) {
                    let (mut dx, mut dy) = (p.x - grab.x, p.y - grab.y);
                    if constrain {
                        if dx.abs() >= dy.abs() {
                            dy = 0.0;
                        } else {
                            dx = 0.0;
                        }
                    }
                    let mut moved = original;
                    moved.translate(dx, dy);
                    *target = moved;
                    self.bump_rev();
                }
            }
            Drag::ResizeAnnotation { idx, handle, original, .. } => {
                if let Some(target) = self.annotations.get_mut(idx) {
                    let mut updated = original.clone();
                    match (&mut updated.shape, handle) {
                        (
                            Shape::Line(a, b)
                            | Shape::Arrow(a, b)
                            | Shape::Dimension(a, b, _)
                            | Shape::ArrowText(a, b, _),
                            AnnHandle::Start,
                        ) => {
                            *a = if constrain { snap_angle(*b, p) } else { p };
                        }
                        (
                            Shape::Line(a, b)
                            | Shape::Arrow(a, b)
                            | Shape::Dimension(a, b, _)
                            | Shape::ArrowText(a, b, _),
                            AnnHandle::End,
                        ) => {
                            *b = if constrain { snap_angle(*a, p) } else { p };
                        }
                        (
                            Shape::Rectangle(a, b)
                            | Shape::RectText(a, b, _)
                            | Shape::Ellipse(a, b)
                            | Shape::Pixelate(a, b),
                            AnnHandle::Corner(sx, sy),
                        ) => {
                            let bounds = Area::from_points(*a, *b);
                            let c = original.center();
                            let lp = if original.angle.abs() >= 1e-4 {
                                Annotation::rotate_point(p, c, -original.angle)
                            } else {
                                p
                            };
                            let anchor = Point {
                                x: if sx < 0 { bounds.right } else { bounds.left },
                                y: if sy < 0 { bounds.bottom } else { bounds.top },
                            };
                            let moving = if constrain { snap_square(anchor, lp) } else { lp };
                            *a = anchor;
                            *b = moving;
                        }
                        _ => {}
                    }
                    *target = updated;
                    self.bump_rev();
                }
            }
            Drag::RotateAnnotation { idx, center, start_angle, base_angle, original, .. } => {
                if let Some(target) = self.annotations.get_mut(idx) {
                    let cur_angle = (p.y - center.y).atan2(p.x - center.x);
                    let raw = base_angle + (cur_angle - start_angle);
                    let step = std::f32::consts::PI / 12.0; // 15 độ
                    let snapped = if constrain { (raw / step).round() * step } else { raw };
                    let delta = snapped - base_angle;
                    let mut rotated = original;
                    match &mut rotated.shape {
                        Shape::Pen(pts) | Shape::Marker(pts) => {
                            for pt in pts.iter_mut() {
                                *pt = Annotation::rotate_point(*pt, center, delta);
                            }
                            rotated.angle = 0.0;
                        }
                        _ => {
                            rotated.angle = snapped;
                        }
                    }
                    *target = rotated;
                    self.bump_rev();
                }
            }
        }
        Action::Redraw
    }

    pub fn mouse_up(&mut self) -> Action {
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::SelectingText => return Action::Redraw,
            Drag::Selecting { window, .. } => {
                if self.selection.is_some_and(|s| s.width() < 3.0 && s.height() < 3.0)
                    && let Some(w) = window
                {
                    self.selection = Some(w);
                    self.hovered_window = None;
                    return self.edited();
                }
                if self.selection.is_some_and(|s| s.width() < 3.0 || s.height() < 3.0) {
                    self.selection = None;
                    self.clipboard_synced = false;
                } else {
                    self.hovered_window = None;
                    return self.edited();
                }
            }
            Drag::Resizing { .. } => {
                if self.selection.is_some_and(|s| s.width() < 3.0 || s.height() < 3.0) {
                    self.selection = None;
                    self.clipboard_synced = false;
                } else {
                    return self.edited();
                }
            }
            Drag::Moving { original, .. } => {
                if self.selection != Some(original) {
                    return self.edited();
                }
            }
            Drag::MoveAnnotation { idx, original, before, duplicated, .. } => {
                if duplicated || self.annotations.get(idx).is_some_and(|cur| cur != &original) {
                    self.save_undo(before);
                    return self.edited();
                }
            }
            Drag::ResizeAnnotation { idx, original, before, .. }
            | Drag::RotateAnnotation { idx, original, before, .. } => {
                if self.annotations.get(idx).is_some_and(|cur| cur != &original) {
                    self.save_undo(before);
                    return self.edited();
                }
            }
            Drag::Drawing => {
                if let Some(draft) = self.draft.take() {
                    if let Shape::Dimension(a, b, _) | Shape::ArrowText(a, b, _) = &draft.shape {
                        if (a.x - b.x).hypot(a.y - b.y) >= 8.0 {
                            self.typing = Some(draft);
                            self.text_cursor = 0;
                            self.text_anchor = 0;
                        }
                        return Action::Redraw;
                    }
                    if let Shape::RectText(a, b, _) = &draft.shape {
                        if (a.x - b.x).abs() >= 6.0 && (a.y - b.y).abs() >= 6.0 {
                            self.typing = Some(draft);
                            self.text_cursor = 0;
                            self.text_anchor = 0;
                        }
                        return Action::Redraw;
                    }
                    let empty = match &draft.shape {
                        Shape::Line(a, b)
                        | Shape::Arrow(a, b)
                        | Shape::Rectangle(a, b)
                        | Shape::Ellipse(a, b)
                        | Shape::Pixelate(a, b) => (a.x - b.x).abs() < 2.0 && (a.y - b.y).abs() < 2.0,
                        _ => false,
                    };
                    if !empty {
                        self.push(draft);
                        return self.edited();
                    }
                }
            }
            Drag::None => {}
        }
        Action::Redraw
    }

    fn delete_text_selection(&mut self) -> bool {
        let lo = self.text_cursor.min(self.text_anchor);
        let hi = self.text_cursor.max(self.text_anchor);
        if lo == hi {
            return false;
        }
        let Some(text) = self.typing_text_mut() else { return false };
        let b_lo = char_to_byte(text, lo);
        let b_hi = char_to_byte(text, hi);
        text.replace_range(b_lo..b_hi, "");
        self.text_cursor = lo;
        self.text_anchor = lo;
        true
    }

    pub fn text_select_all(&mut self) -> Action {
        let Some(len) = self.typing_text().map(|s| s.chars().count()) else {
            return Action::None;
        };
        self.text_anchor = 0;
        self.text_cursor = len;
        Action::Redraw
    }

    pub fn paste_text(&mut self, incoming: &str) -> Action {
        if self.typing.is_none() {
            return Action::None;
        }
        let allow_nl = self.typing_allows_newlines();
        let cleaned: String = incoming
            .chars()
            .filter(|c| *c != '\r')
            .map(|c| if !allow_nl && c == '\n' { ' ' } else { c })
            .collect();
        self.delete_text_selection();
        let cursor = self.text_cursor;
        let Some(text) = self.typing_text_mut() else { return Action::None };
        let byte = char_to_byte(text, cursor);
        text.insert_str(byte, &cleaned);
        let added = cleaned.chars().count();
        self.text_cursor = cursor + added;
        self.text_anchor = self.text_cursor;
        Action::Redraw
    }

    pub fn text_key(&mut self, key: TextKey, shift: bool, ctrl: bool) -> Action {
        if self.typing.is_none() {
            return Action::None;
        }
        match key {
            TextKey::Delete => {
                if !self.delete_text_selection() {
                    let cursor = self.text_cursor;
                    if let Some(text) = self.typing_text_mut() {
                        let len = text.chars().count();
                        if cursor < len {
                            let b_lo = char_to_byte(text, cursor);
                            let b_hi = char_to_byte(text, cursor + 1);
                            text.replace_range(b_lo..b_hi, "");
                        }
                    }
                }
                return Action::Redraw;
            }
            TextKey::Left | TextKey::Right | TextKey::Home | TextKey::End => {
                let Some(snapshot) = self.typing_text().map(|s| s.chars().collect::<Vec<_>>()) else {
                    return Action::None;
                };
                let len = snapshot.len();
                let mut cur = self.text_cursor.min(len);
                let anchor = self.text_anchor.min(len);
                match key {
                    TextKey::Left => {
                        if !shift && cur != anchor {
                            cur = cur.min(anchor);
                        } else if ctrl {
                            while cur > 0 && snapshot[cur - 1].is_whitespace() {
                                cur -= 1;
                            }
                            while cur > 0 && !snapshot[cur - 1].is_whitespace() {
                                cur -= 1;
                            }
                        } else {
                            cur = cur.saturating_sub(1);
                        }
                    }
                    TextKey::Right => {
                        if !shift && cur != anchor {
                            cur = cur.max(anchor);
                        } else if ctrl {
                            while cur < len && !snapshot[cur].is_whitespace() {
                                cur += 1;
                            }
                            while cur < len && snapshot[cur].is_whitespace() {
                                cur += 1;
                            }
                        } else {
                            cur = (cur + 1).min(len);
                        }
                    }
                    TextKey::Home => {
                        while cur > 0 && snapshot[cur - 1] != '\n' {
                            cur -= 1;
                        }
                    }
                    TextKey::End => {
                        while cur < len && snapshot[cur] != '\n' {
                            cur += 1;
                        }
                    }
                    TextKey::Delete => unreachable!(),
                }
                self.text_cursor = cur;
                if !shift {
                    self.text_anchor = cur;
                }
            }
        }
        Action::Redraw
    }

    /// Ký tự từ WM_CHAR. Bộ gõ (Unikey, Telex của Windows) gửi Backspace (8) rồi ký tự mới.
    pub fn character(&mut self, c: char) -> Action {
        if self.typing.is_none() {
            return Action::None;
        }
        let allow_nl = self.typing_allows_newlines();
        match c {
            '\u{8}' => {
                if !self.delete_text_selection() && self.text_cursor > 0 {
                    let cursor = self.text_cursor;
                    if let Some(text) = self.typing_text_mut() {
                        let b_lo = char_to_byte(text, cursor - 1);
                        let b_hi = char_to_byte(text, cursor);
                        text.replace_range(b_lo..b_hi, "");
                        self.text_cursor = cursor - 1;
                        self.text_anchor = self.text_cursor;
                    }
                }
            }
            '\r' | '\n' => {
                if !allow_nl {
                    return Action::None;
                }
                self.delete_text_selection();
                let cursor = self.text_cursor;
                if let Some(text) = self.typing_text_mut() {
                    let byte = char_to_byte(text, cursor);
                    text.insert(byte, '\n');
                    self.text_cursor = cursor + 1;
                    self.text_anchor = self.text_cursor;
                }
            }
            c if !c.is_control() => {
                self.delete_text_selection();
                let cursor = self.text_cursor;
                if let Some(text) = self.typing_text_mut() {
                    let byte = char_to_byte(text, cursor);
                    text.insert(byte, c);
                    self.text_cursor = cursor + 1;
                    self.text_anchor = self.text_cursor;
                }
            }
            _ => return Action::None,
        }
        Action::Redraw
    }

    pub fn key(&mut self, key: Key) -> Action {
        match key {
            Key::Escape => {
                let (was_typing, mutated) = self.cancel_typing();
                if was_typing {
                    return if mutated { self.edited() } else { Action::Redraw };
                }
                if self.selected_annotation.take().is_some() {
                    return Action::Redraw;
                }
                Action::Close
            }
            Key::Enter => {
                if self.typing.is_some() {
                    return if self.commit_text() { self.edited() } else { Action::Redraw };
                }
                self.key(Key::Copy)
            }
            Key::CopyNow => {
                self.commit_text();
                self.selected_annotation = None;
                if self.selection.is_none() {
                    self.selection = Some(self.screen);
                }
                Action::Copy
            }
            Key::Copy | Key::Save => {
                self.commit_text();
                self.selected_annotation = None;
                if self.selection.is_none() {
                    self.selection = Some(self.screen);
                }
                if key == Key::Copy { Action::Copy } else { Action::Save }
            }
            Key::Paste => {
                if self.typing.is_some() { Action::Paste } else { Action::None }
            }
            Key::SelectAll => {
                if self.typing.is_some() {
                    return self.text_select_all();
                }
                let monitor = self.monitor_at(self.cursor_pos.unwrap_or_default());
                self.selection = Some(monitor.area);
                self.hovered_window = None;
                self.selected_annotation = None;
                self.edited()
            }
            Key::Delete => {
                if self.typing.is_some() {
                    return self.text_key(TextKey::Delete, false, false);
                }
                if let Some(idx) = self.selected_annotation.take()
                    && idx < self.annotations.len()
                {
                    let before = self.annotations.clone();
                    self.save_undo(before);
                    self.annotations.remove(idx);
                    return self.edited();
                }
                Action::None
            }
            Key::Undo => {
                let (was_typing, mutated) = self.cancel_typing();
                if was_typing {
                    return if mutated { self.edited() } else { Action::Redraw };
                }
                if let Some(prev) = self.undo_stack.pop() {
                    let current = std::mem::replace(&mut self.annotations, prev);
                    self.redo_stack.push(current);
                    self.selected_annotation = None;
                    self.bump_rev();
                    return self.edited();
                }
                Action::Redraw
            }
            Key::Redo => {
                if let Some(next) = self.redo_stack.pop() {
                    let current = std::mem::replace(&mut self.annotations, next);
                    self.undo_stack.push(current);
                    self.selected_annotation = None;
                    self.bump_rev();
                    return self.edited();
                }
                Action::Redraw
            }
            Key::Left | Key::Right | Key::Up | Key::Down => {
                let (dx, dy) = match key {
                    Key::Left => (-1, 0),
                    Key::Right => (1, 0),
                    Key::Up => (0, -1),
                    _ => (0, 1),
                };
                if self.ctrl_held && (self.selection.is_none() || self.is_selecting_or_resizing()) {
                    return Action::MoveCursor(dx, dy);
                }
                self.nudge(dx as f32, dy as f32)
            }
        }
    }
}

fn char_to_byte(s: &str, char_idx: usize) -> usize {
    s.char_indices().nth(char_idx).map_or(s.len(), |(i, _)| i)
}

fn dist_to_segment(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len_sq = dx * dx + dy * dy;
    if len_sq < 1e-6 {
        return (p.x - a.x).hypot(p.y - a.y);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len_sq).clamp(0.0, 1.0);
    let proj = Point { x: a.x + t * dx, y: a.y + t * dy };
    (p.x - proj.x).hypot(p.y - proj.y)
}

fn snap_angle(a: Point, b: Point) -> Point {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let step = std::f32::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / step).round() * step;
    let length = dx.hypot(dy);
    Point { x: a.x + length * angle.cos(), y: a.y + length * angle.sin() }
}

fn snap_square(a: Point, b: Point) -> Point {
    let side = (b.x - a.x).abs().max((b.y - a.y).abs());
    Point { x: a.x + side.copysign(b.x - a.x), y: a.y + side.copysign(b.y - a.y) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{DEFAULT_MAGENTA, Theme};

    fn point(x: f32, y: f32) -> Point {
        Point { x, y }
    }

    fn drag(e: &mut Editor, a: Point, b: Point) -> Action {
        e.mouse_down(a);
        e.mouse_move(b, false);
        e.mouse_up()
    }

    fn selected() -> Editor {
        let mut e = Editor::new(1920.0, 1080.0, Vec::new());
        drag(&mut e, point(100.0, 100.0), point(900.0, 600.0));
        e
    }

    #[test]
    fn select_resize_and_move() {
        let mut e = selected();
        assert_eq!(e.tool, Tool::Arrow);
        drag(&mut e, point(900.0, 600.0), point(1000.0, 700.0));
        assert_eq!(e.selection.unwrap().right, 1000.0);
        e.tool = Tool::Move;
        drag(&mut e, point(500.0, 400.0), point(-500.0, 400.0));
        assert_eq!(e.selection.unwrap().left, 0.0);
        assert_eq!(e.selection.unwrap().width(), 900.0);
    }

    #[test]
    fn hover_and_single_click_selects_window() {
        let mut e = Editor::new(1920.0, 1080.0, Vec::new());
        let front = Area { left: 200.0, top: 150.0, right: 800.0, bottom: 550.0 };
        let back = Area { left: 0.0, top: 0.0, right: 1200.0, bottom: 800.0 };
        e.windows = vec![front, back];

        e.mouse_move(point(300.0, 250.0), false);
        assert_eq!(e.hovered_window, Some(front));

        // Nhấp đơn chọn cửa sổ trên cùng.
        e.mouse_down(point(300.0, 250.0));
        assert_eq!(e.mouse_up(), Action::RedrawAndSyncClipboard);
        assert_eq!(e.selection, Some(front));
        assert!(e.hovered_window.is_none());

        // Bỏ chọn rồi kéo tự do -> không bị ép theo cửa sổ.
        e.right_click();
        assert!(e.selection.is_none());
        e.mouse_move(point(300.0, 250.0), false);
        drag(&mut e, point(300.0, 250.0), point(450.0, 380.0));
        assert_eq!(e.selection, Some(Area { left: 300.0, top: 250.0, right: 450.0, bottom: 380.0 }));
    }

    #[test]
    fn select_move_resize_rotate_delete_and_undo_annotation() {
        let mut e = selected();
        e.command(Command::Tool(Tool::Rectangle));
        drag(&mut e, point(200.0, 200.0), point(400.0, 300.0));
        assert_eq!(e.annotations.len(), 1);

        e.command(Command::Tool(Tool::Move));
        // Bấm chọn khung chữ nhật.
        e.mouse_down(point(300.0, 250.0));
        e.mouse_move(point(350.0, 280.0), false);
        assert_eq!(e.mouse_up(), Action::RedrawAndSyncClipboard);
        assert_eq!(e.selected_annotation, Some(0));
        assert_eq!(e.annotations[0].approx_bounds().left, 250.0);

        // Kéo tay nắm xoay với Shift -> bắt nấc 15 độ.
        let rotate_handle = e.annotations[0]
            .handles()
            .into_iter()
            .find(|(h, _)| *h == AnnHandle::Rotate)
            .unwrap()
            .1;
        let center = e.annotations[0].center();
        e.mouse_down(rotate_handle);
        e.mouse_move(point(center.x + 100.0, center.y), true);
        assert_eq!(e.mouse_up(), Action::RedrawAndSyncClipboard);
        assert!((e.annotations[0].angle - std::f32::consts::FRAC_PI_2).abs() < 0.01);

        // Đổi màu trực tiếp trên hình đang chọn.
        let blue = e.settings.palette[5];
        assert_eq!(e.press_button(Button::Color(5)), Action::RedrawAndSyncClipboard);
        assert_eq!(e.annotations[0].look.color, blue);

        // Delete xoá riêng hình đang chọn, Undo khôi phục nguyên vẹn.
        assert_eq!(e.key(Key::Delete), Action::RedrawAndSyncClipboard);
        assert!(e.annotations.is_empty());
        assert_eq!(e.key(Key::Undo), Action::RedrawAndSyncClipboard);
        assert_eq!(e.annotations.len(), 1);
        assert_eq!(e.annotations[0].look.color, blue);
        assert_eq!(e.key(Key::Undo), Action::RedrawAndSyncClipboard);
        assert_eq!(e.annotations[0].look.color, DEFAULT_MAGENTA);
        assert_eq!(e.key(Key::Redo), Action::RedrawAndSyncClipboard);
        assert_eq!(e.annotations[0].look.color, blue);
    }

    #[test]
    fn rich_text_cursor_selection_and_in_place_edit() {
        let mut e = selected();
        e.command(Command::Tool(Tool::Text));
        e.mouse_down(point(200.0, 200.0));
        for c in "Chao ban".chars() {
            e.character(c);
        }
        // Dời con trỏ về đầu dòng rồi nhảy qua từ đầu và xoá/chèn giữa dòng.
        e.text_key(TextKey::Home, false, false);
        assert_eq!(e.text_cursor, 0);
        e.text_key(TextKey::Right, true, true);
        e.paste_text("Xin ");
        assert_eq!(e.typing_text(), Some("Xin ban"));
        e.text_key(TextKey::End, false, false);
        e.character('!');
        assert_eq!(e.typing_text(), Some("Xin ban!"));
        assert_eq!(e.key(Key::Enter), Action::RedrawAndSyncClipboard);

        // Nhấp đúp khi ở công cụ Move để sửa chữ cũ tại chỗ.
        e.command(Command::Tool(Tool::Move));
        assert_eq!(e.double_click(point(220.0, 200.0)), Action::Redraw);
        assert_eq!(e.typing_text(), Some("Xin ban!"));
        e.text_select_all();
        e.paste_text("OK");
        // Ctrl+Enter chép & đóng ngay cả khi đang gõ.
        assert_eq!(e.key(Key::CopyNow), Action::Copy);
        assert!(matches!(&e.annotations[0].shape, Shape::Text(_, s) if s == "OK"));
    }

    #[test]
    fn dimension_arrow_draw_and_type() {
        let mut e = selected();
        // Bấm lặp phím Arrow 3 lần -> sang kiểu "Kích thước" (style 3).
        e.command(Command::Tool(Tool::Arrow));
        e.command(Command::Tool(Tool::Arrow));
        e.command(Command::Tool(Tool::Arrow));
        assert_eq!(e.style(), 3);
        assert_eq!(e.style_name(), Some("Kích thước"));

        assert_eq!(drag(&mut e, point(200.0, 300.0), point(500.0, 300.0)), Action::Redraw);
        assert!(matches!(e.typing.as_ref().map(|a| &a.shape), Some(Shape::Dimension(..))));
        for c in "1200 mm".chars() {
            e.character(c);
        }
        assert_eq!(e.key(Key::Enter), Action::RedrawAndSyncClipboard);
        assert!(matches!(&e.annotations[0].shape, Shape::Dimension(_, _, s) if s == "1200 mm"));
    }

    #[test]
    fn wheel_changes_width_and_selected_annotation() {
        let mut e = selected();
        assert_eq!(e.width(), 1);
        assert_eq!(e.wheel(120), Action::Redraw);
        assert_eq!(e.width(), 2);
        assert_eq!(e.wheel(120), Action::None);
        assert_eq!(e.wheel(-120), Action::Redraw);
        assert_eq!(e.width(), 1);

        drag(&mut e, point(200.0, 200.0), point(400.0, 300.0));
        e.command(Command::Tool(Tool::Move));
        e.mouse_down(point(300.0, 250.0));
        e.mouse_up();
        assert_eq!(e.annotations[0].look.level, 1);
        assert_eq!(e.wheel(-120), Action::RedrawAndSyncClipboard);
        assert_eq!(e.annotations[0].look.level, 0);
    }

    #[test]
    fn ctrl_a_and_remember_selection() {
        let m1 = Monitor { area: Area { left: 0.0, top: 0.0, right: 1920.0, bottom: 1080.0 }, scale: 1.0 };
        let m2 = Monitor { area: Area { left: 1920.0, top: 0.0, right: 3840.0, bottom: 1080.0 }, scale: 1.0 };
        let mut e = Editor::new(3840.0, 1080.0, vec![m1, m2]);
        e.cursor_pos = Some(point(2500.0, 400.0));
        assert_eq!(e.key(Key::SelectAll), Action::RedrawAndSyncClipboard);
        assert_eq!(e.selection, Some(m2.area));

        let mut e2 = Editor::new(1920.0, 1080.0, vec![m1]);
        e2.set_initial_selection(Area { left: 1500.0, top: 900.0, right: 2400.0, bottom: 1300.0 });
        assert_eq!(e2.selection, Some(Area { left: 1500.0, top: 900.0, right: 1920.0, bottom: 1080.0 }));
    }

    #[test]
    fn draw_undo_redo_and_numbering() {
        let mut e = selected();
        e.tool = Tool::Number;
        e.mouse_down(point(200.0, 200.0));
        e.mouse_down(point(300.0, 200.0));
        assert!(matches!(e.annotations[1].shape, Shape::Number(_, 2)));
        e.key(Key::Undo);
        assert_eq!(e.annotations.len(), 1);
        e.key(Key::Redo);
        assert_eq!(e.annotations.len(), 2);
        e.key(Key::Undo);
        e.tool = Tool::Arrow;
        drag(&mut e, point(200.0, 200.0), point(300.0, 300.0));
        assert!(!e.can_redo());
    }

    #[test]
    fn vietnamese_typing_with_backspace_replacement() {
        let mut e = selected();
        e.tool = Tool::Text;
        e.mouse_down(point(200.0, 200.0));
        // Unikey: gõ "Ba", xoá "a", gửi "ấ".
        for c in ['B', 'a', '\u{8}', 'ấ', 'm'] {
            e.character(c);
        }
        assert_eq!(e.key(Key::Enter), Action::RedrawAndSyncClipboard);
        assert!(matches!(&e.annotations[0].shape, Shape::Text(_, s) if s == "Bấm"));
        assert_eq!(e.key(Key::Enter), Action::Copy);
    }

    #[test]
    fn auto_copy_triggers_on_select_and_every_edit() {
        let mut e = Editor::new(1920.0, 1080.0, Vec::new());
        assert_eq!(e.tool, Tool::Arrow);
        assert_eq!(drag(&mut e, point(100.0, 100.0), point(900.0, 600.0)), Action::RedrawAndSyncClipboard);
        assert!(e.clipboard_synced);
        // Vẽ mũi tên mặc định.
        assert_eq!(drag(&mut e, point(200.0, 200.0), point(400.0, 350.0)), Action::RedrawAndSyncClipboard);
        // Đánh số.
        e.command(Command::Tool(Tool::Number));
        assert_eq!(e.mouse_down(point(300.0, 300.0)), Action::RedrawAndSyncClipboard);
        // Gõ chữ rồi đổi công cụ để commit.
        e.command(Command::Tool(Tool::Text));
        e.mouse_down(point(500.0, 300.0));
        e.character('A');
        assert_eq!(e.command(Command::Tool(Tool::Arrow)), Action::RedrawAndSyncClipboard);
        // Hoàn tác / làm lại.
        assert_eq!(e.key(Key::Undo), Action::RedrawAndSyncClipboard);
        assert_eq!(e.key(Key::Redo), Action::RedrawAndSyncClipboard);
        // Đổi kích thước, di chuyển, dịch bằng phím mũi tên.
        assert_eq!(drag(&mut e, point(900.0, 600.0), point(960.0, 640.0)), Action::RedrawAndSyncClipboard);
        e.command(Command::Tool(Tool::Move));
        assert_eq!(drag(&mut e, point(500.0, 480.0), point(540.0, 500.0)), Action::RedrawAndSyncClipboard);
        assert_eq!(e.nudge(10.0, 0.0), Action::RedrawAndSyncClipboard);
        // Bị chặn ở mép thì không cần đồng bộ lại.
        e.nudge(-2000.0, 0.0);
        assert_eq!(e.nudge(-1.0, 0.0), Action::None);

        // Khi tắt auto_copy thì chỉ trả về Redraw.
        let s = Settings { auto_copy: false, ..Settings::default() };
        let mut off = Editor::with_settings(1920.0, 1080.0, Vec::new(), s);
        assert_eq!(drag(&mut off, point(100.0, 100.0), point(500.0, 400.0)), Action::Redraw);
        assert!(!off.clipboard_synced);
        assert_eq!(drag(&mut off, point(150.0, 150.0), point(300.0, 300.0)), Action::Redraw);
        assert_eq!(off.key(Key::Undo), Action::Redraw);
    }

    #[test]
    fn close_preserves_clipboard_synced_state() {
        let mut e = Editor::new(1920.0, 1080.0, Vec::new());
        assert_eq!(drag(&mut e, point(100.0, 100.0), point(500.0, 400.0)), Action::RedrawAndSyncClipboard);
        assert_eq!(e.key(Key::Escape), Action::Close);
        assert!(e.clipboard_synced && e.selection.is_some());
        assert_eq!(e.press_button(Button::Close), Action::Close);
        assert!(e.clipboard_synced && e.selection.is_some());

        assert_eq!(e.right_click(), Action::Redraw);
        assert!(!e.clipboard_synced && e.selection.is_none());
        assert_eq!(e.right_click(), Action::Close);
        assert!(!e.clipboard_synced);

        e.set_initial_selection(Area { left: 100.0, top: 100.0, right: 500.0, bottom: 400.0 });
        assert_eq!(e.key(Key::Escape), Action::Close);
        assert!(!e.clipboard_synced);
    }

    #[test]
    fn click_outside_keeps_annotations() {
        let mut e = selected();
        e.tool = Tool::Number;
        e.mouse_down(point(200.0, 200.0));
        let before = e.selection;
        drag(&mut e, point(1500.0, 900.0), point(1600.0, 950.0));
        assert_eq!(e.selection, before);
    }

    #[test]
    fn toolbar_stays_on_monitor() {
        let mut e = Editor::new(1920.0, 1080.0, Vec::new());
        drag(&mut e, point(0.0, 0.0), point(1920.0, 1080.0));
        let panel = e.toolbar().unwrap().panel;
        assert!(panel.left >= 0.0 && panel.right <= 1920.0 && panel.bottom <= 1080.0);
    }

    #[test]
    fn each_tool_keeps_its_own_color() {
        let mut e = selected();
        let yellow = e.settings.palette[3];
        e.command(Command::Tool(Tool::Marker));
        assert_eq!(e.color(), yellow);
        e.command(Command::Tool(Tool::Arrow));
        assert_eq!(e.color(), DEFAULT_MAGENTA);
        e.press_button(Button::Color(5));
        e.command(Command::Tool(Tool::Marker));
        assert_eq!(e.color(), yellow);
        // Đang ở công cụ di chuyển (không chọn hình nào) thì chọn màu cho tất cả.
        e.command(Command::Tool(Tool::Move));
        e.press_button(Button::Color(4));
        e.command(Command::Tool(Tool::Arrow));
        assert_eq!(e.color(), e.settings.palette[4]);
    }

    #[test]
    fn one_shared_color_when_separate_colors_are_off() {
        let settings = Settings { separate_tool_colors: false, ..Settings::default() };
        let mut e = Editor::with_settings(800.0, 600.0, Vec::new(), settings);
        e.press_button(Button::Color(5));
        e.command(Command::Tool(Tool::Marker));
        assert_eq!(e.color(), e.settings.palette[5]);
    }

    #[test]
    fn toolbar_widens_to_hold_every_palette_color() {
        let mut settings = Settings::default();
        settings.palette.resize(12, (1, 2, 3));
        let mut e = Editor::with_settings(1920.0, 1080.0, Vec::new(), settings);
        e.set_initial_selection(Area { left: 100.0, top: 100.0, right: 900.0, bottom: 600.0 });
        let toolbar = e.toolbar().unwrap();
        for (button, area) in &toolbar.buttons {
            assert!(area.left >= toolbar.panel.left && area.right <= toolbar.panel.right, "{button:?}");
        }
        assert_eq!(toolbar.buttons.iter().filter(|(b, _)| matches!(b, Button::Color(_))).count(), 12);
    }

    #[test]
    fn style_cycles_on_toolbar_button() {
        let mut e = selected();
        assert_eq!(e.tool, Tool::Arrow);
        assert_eq!(e.style(), 0);
        assert_eq!(e.style_name(), Some("Thon"));
        assert_eq!(e.press_button(Button::Style), Action::Redraw);
        assert_eq!(e.style(), 1);
        assert_eq!(e.style_name(), Some("Đều"));
        e.press_button(Button::Style);
        assert_eq!(e.style(), 2);
        assert_eq!(e.style_name(), Some("Hai đầu"));
        e.press_button(Button::Style);
        assert_eq!(e.style(), 3);
        assert_eq!(e.style_name(), Some("Kích thước"));
        e.press_button(Button::Style);
        assert_eq!(e.style(), 4);
        assert_eq!(e.style_name(), Some("Kèm chữ"));
        e.press_button(Button::Style);
        assert_eq!(e.style(), 0);
        // Bấm lặp phím tắt công cụ đang chọn cũng xoay qua kiểu.
        assert_eq!(e.command(Command::Tool(Tool::Arrow)), Action::Redraw);
        assert_eq!(e.style(), 1);
        // Công cụ chỉ có 1 kiểu thì không có nút đổi kiểu.
        e.command(Command::Tool(Tool::Move));
        assert_eq!(e.style_name(), None);
        assert!(!e.toolbar().unwrap().buttons.iter().any(|(b, _)| *b == Button::Style));
    }

    #[test]
    fn nudge_moves_and_clamps_selection() {
        let mut e = selected();
        assert_eq!(e.nudge(10.0, -20.0), Action::RedrawAndSyncClipboard);
        assert_eq!(e.selection.unwrap().left, 110.0);
        assert_eq!(e.selection.unwrap().top, 80.0);
        e.nudge(-500.0, 2000.0);
        assert_eq!(e.selection.unwrap().left, 0.0);
        assert_eq!(e.selection.unwrap().bottom, 1080.0);
    }

    #[test]
    fn right_click_clears_empty_selection_or_closes_or_protects_annotations() {
        let mut e = Editor::new(1920.0, 1080.0, Vec::new());
        assert_eq!(e.right_click(), Action::Close);

        drag(&mut e, point(100.0, 100.0), point(500.0, 400.0));
        assert_eq!(e.right_click(), Action::Redraw);
        assert!(e.selection.is_none());
        assert!(!e.clipboard_synced);

        drag(&mut e, point(100.0, 100.0), point(500.0, 400.0));
        e.tool = Tool::Number;
        e.mouse_down(point(200.0, 200.0));
        assert_eq!(e.right_click(), Action::None);
        assert!(e.selection.is_some());
    }

    #[test]
    fn is_dark_follows_theme_and_system() {
        let mut e = Editor::new(800.0, 600.0, Vec::new());
        assert!(!e.is_dark());
        e.system_dark = true;
        assert!(e.is_dark());
        e.settings.theme = Theme::Light;
        assert!(!e.is_dark());
        e.settings.theme = Theme::Dark;
        e.system_dark = false;
        assert!(e.is_dark());
    }

    #[test]
    fn arrow_text_and_rect_text_commit_and_esc_keeps_bare_shape() {
        let mut e = selected();
        // Arrow style 4 = Kèm chữ.
        for _ in 0..4 {
            e.command(Command::Tool(Tool::Arrow));
        }
        assert_eq!(e.style(), 4);
        assert_eq!(drag(&mut e, point(200.0, 250.0), point(400.0, 250.0)), Action::Redraw);
        assert!(matches!(e.typing.as_ref().map(|a| &a.shape), Some(Shape::ArrowText(..))));
        for c in "Ghi chú".chars() {
            e.character(c);
        }
        assert_eq!(e.key(Key::Enter), Action::RedrawAndSyncClipboard);
        assert!(matches!(&e.annotations[0].shape, Shape::ArrowText(_, _, s) if s == "Ghi chú"));

        // Vẽ ArrowText mới rồi nhấn Esc -> vẫn giữ lại mũi tên sạch (chữ rỗng).
        drag(&mut e, point(200.0, 320.0), point(400.0, 320.0));
        e.character('X');
        assert_eq!(e.key(Key::Escape), Action::RedrawAndSyncClipboard);
        assert!(matches!(&e.annotations[1].shape, Shape::ArrowText(_, _, s) if s.is_empty()));

        // RectText (Rectangle style 3).
        e.command(Command::Tool(Tool::Rectangle));
        for _ in 0..3 {
            e.command(Command::Tool(Tool::Rectangle));
        }
        assert_eq!(e.style(), 3);
        drag(&mut e, point(300.0, 380.0), point(500.0, 480.0));
        assert!(matches!(e.typing.as_ref().map(|a| &a.shape), Some(Shape::RectText(..))));
        for c in "Lỗi UI".chars() {
            e.character(c);
        }
        assert_eq!(e.key(Key::Enter), Action::RedrawAndSyncClipboard);
        assert!(matches!(&e.annotations[2].shape, Shape::RectText(_, _, s) if s == "Lỗi UI"));
    }

    #[test]
    fn ctrl_drag_duplicates_annotation_and_shift_locks_axis() {
        let mut e = selected();
        e.command(Command::Tool(Tool::Rectangle));
        drag(&mut e, point(200.0, 200.0), point(350.0, 300.0));
        let rev_before = e.annotations_rev;
        assert_eq!(e.annotations.len(), 1);
        assert!(!e.is_pristine());

        e.command(Command::Tool(Tool::Move));
        // Giữ Ctrl kéo lệch ngang nhiều hơn dọc + giữ Shift -> khoá trục ngang.
        e.mouse_down_with(point(250.0, 250.0), true, None);
        e.mouse_move_with(point(350.0, 265.0), true, true, None);
        assert_eq!(e.mouse_up(), Action::RedrawAndSyncClipboard);
        assert_eq!(e.annotations.len(), 2);
        assert!(e.annotations_rev > rev_before);
        assert_eq!(e.annotations[1].approx_bounds().left, 300.0);
        assert_eq!(e.annotations[1].approx_bounds().top, 200.0);

        // Undo xoá bản sao, giữ bản gốc.
        assert_eq!(e.key(Key::Undo), Action::RedrawAndSyncClipboard);
        assert_eq!(e.annotations.len(), 1);
    }

    #[test]
    fn magnifier_and_pixelate_hides_colors_and_new_commands() {
        let mut e = Editor::new(1920.0, 1080.0, Vec::new());
        assert!(e.is_pristine());
        assert!(!e.show_magnifier());
        assert_eq!(e.set_ctrl(true), Action::Redraw);
        assert!(e.show_magnifier());
        assert_eq!(e.key(Key::Right), Action::MoveCursor(1, 0));

        e.set_ctrl(false);
        drag(&mut e, point(100.0, 100.0), point(900.0, 600.0));
        assert!(!e.show_magnifier());
        assert_eq!(e.command(Command::Pin), Action::Pin);
        assert_eq!(e.command(Command::ScrollCapture), Action::ScrollCapture);
        assert_eq!(e.command(Command::RecordVideo), Action::RecordVideo);

        e.command(Command::Tool(Tool::Pixelate));
        let tb = e.toolbar().unwrap();
        assert!(!tb.buttons.iter().any(|(b, _)| matches!(b, Button::Color(_))));
        // Chuyển sang Che đặc -> hiện lại bảng màu.
        e.press_button(Button::Style);
        let tb2 = e.toolbar().unwrap();
        assert!(tb2.buttons.iter().any(|(b, _)| matches!(b, Button::Color(_))));
    }

    #[test]
    fn mouse_text_selection_double_click_and_ime() {
        let regular = ab_glyph::FontVec::try_from_vec(
            std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf").unwrap(),
        )
        .unwrap();
        let bold = ab_glyph::FontVec::try_from_vec(
            std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf").unwrap(),
        )
        .unwrap();
        let fonts = Fonts { regular, bold, text: None };
        let mut e = selected();
        e.command(Command::Tool(Tool::Text));
        e.mouse_down_with(point(200.0, 200.0), false, Some(&fonts));
        e.paste_text("Xin chao ban");
        let w_xin = paint::text_width(&fonts.bold, 22.0, "Xin ch");
        e.double_click_with(point(200.0 + w_xin, 200.0), Some(&fonts));
        assert_eq!((e.text_anchor, e.text_cursor), (4, 8)); // "chao"
        assert_eq!(e.set_ime_composition(Some("chào".into())), Action::Redraw);
        assert_eq!(e.ime_composition.as_deref(), Some("chào"));
        assert_eq!(e.commit_ime("chào"), Action::Redraw);
        assert!(e.ime_composition.is_none());
        assert_eq!(e.typing_text(), Some("Xin chào ban"));
    }
}
