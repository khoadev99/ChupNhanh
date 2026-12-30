//! Trạng thái vùng chọn, công cụ, chú thích, và xử lý chuột/phím.

use crate::settings::{Command, Rgb, Settings, TOOL_COUNT};
pub use crate::settings::Tool;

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
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Tool(Tool),
    Undo,
    Redo,
    Copy,
    Save,
    Close,
    Color(usize),
    Width(usize),
    Style,
}

pub const FIRST_ROW: [Button; 15] = [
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
    Button::Copy,
    Button::Save,
    Button::Close,
];

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Pen(Vec<Point>),
    Marker(Vec<Point>),
    Line(Point, Point),
    Arrow(Point, Point),
    Rectangle(Point, Point),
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

#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    pub shape: Shape,
    pub look: Look,
    /// Hệ số DPI của màn hình nơi chú thích được tạo.
    pub scale: f32,
}

/// Tay nắm: -1/0/1 cho mỗi trục (trái/giữa/phải, trên/giữa/dưới).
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

#[derive(Clone, Copy, Debug)]
enum Drag {
    None,
    Selecting(Point),
    Moving { grab: Point, original: Area },
    Resizing { handle: Handle, original: Area },
    Drawing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Enter,
    Escape,
    Copy,
    Save,
    Paste,
    Undo,
    Redo,
    Left,
    Right,
    Up,
    Down,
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
    pub selection: Option<Area>,
    pub tool: Tool,
    pub settings: Settings,
    colors: [Rgb; TOOL_COUNT],
    widths: [usize; TOOL_COUNT],
    styles: [usize; TOOL_COUNT],
    pub annotations: Vec<Annotation>,
    redo_stack: Vec<Annotation>,
    /// Chú thích đang kéo dở.
    pub draft: Option<Annotation>,
    /// Ô chữ đang gõ.
    pub typing: Option<Annotation>,
    pub hover: Option<Button>,
    pub cursor_pos: Option<Point>,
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
            redo_stack: Vec::new(),
            draft: None,
            typing: None,
            hover: None,
            cursor_pos: None,
            system_dark: false,
            clipboard_synced: false,
            drag: Drag::None,
        }
    }

    pub fn is_dark(&self) -> bool {
        self.settings.theme.is_dark(self.system_dark)
    }

    pub fn color(&self) -> Rgb {
        self.colors[self.tool.index()]
    }

    pub fn width(&self) -> usize {
        self.widths[self.tool.index()]
    }

    pub fn style(&self) -> usize {
        self.styles[self.tool.index()]
    }

    pub fn style_name(&self) -> Option<&'static str> {
        let styles = self.tool.styles();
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

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn is_dragging(&self) -> bool {
        !matches!(self.drag, Drag::None)
    }

    pub fn toolbar(&self) -> Option<ToolbarLayout> {
        let selection = self.selection?;
        if matches!(self.drag, Drag::Selecting(_)) {
            return None;
        }
        // Đặt thanh công cụ trên màn hình chứa góc dưới phải của vùng chọn.
        let anchor = Point { x: selection.right - 1.0, y: selection.bottom - 1.0 };
        let monitor = self.monitor_at(anchor);
        let scale = monitor.scale;
        let cell = 32.0 * scale;
        let pad = 6.0 * scale;
        let row_gap = 4.0 * scale;
        let div = 9.0 * scale;
        let width = 15.0 * cell + 2.0 * div + 2.0 * pad;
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

        let mut buttons = Vec::with_capacity(FIRST_ROW.len() + self.settings.palette.len() + 4);
        let mut dividers = Vec::with_capacity(4);

        for (i, b) in FIRST_ROW.iter().enumerate() {
            let offset = if i >= 12 {
                2.0 * div
            } else if i >= 10 {
                div
            } else {
                0.0
            };
            buttons.push((*b, make_cell(left + pad + i as f32 * cell + offset, y0, cell)));
        }
        dividers.push(make_div(left + pad + 10.0 * cell + 4.0 * scale, y0));
        dividers.push(make_div(left + pad + 12.0 * cell + div + 4.0 * scale, y0));

        let palette_len = self.settings.palette.len();
        for i in 0..palette_len {
            buttons.push((Button::Color(i), make_cell(left + pad + i as f32 * cell, y1, cell)));
        }
        dividers.push(make_div(left + pad + palette_len as f32 * cell + 4.0 * scale, y1));
        for i in 0..3 {
            let x = left + pad + (palette_len + i) as f32 * cell + div;
            buttons.push((Button::Width(i), make_cell(x, y1, cell)));
        }
        if self.tool.styles().len() > 1 {
            dividers.push(make_div(left + pad + (palette_len + 3) as f32 * cell + div + 4.0 * scale, y1));
            let style_left = left + pad + (palette_len + 3) as f32 * cell + 2.0 * div;
            let style_w = (panel.right - pad - style_left).max(cell);
            buttons.push((Button::Style, make_cell(style_left, y1, style_w)));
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

    pub fn cursor(&self, p: Point) -> Cursor {
        if let Some(toolbar) = self.toolbar()
            && toolbar.panel.contains(p)
        {
            return Cursor::Hand;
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

    fn edited(&mut self) -> Action {
        if self.settings.auto_copy && self.selection.is_some() {
            self.clipboard_synced = true;
            Action::RedrawAndSyncClipboard
        } else {
            self.clipboard_synced = false;
            Action::Redraw
        }
    }

    pub fn commit_text(&mut self) -> bool {
        if let Some(text) = self.typing.take()
            && matches!(&text.shape, Shape::Text(_, s) if !s.trim().is_empty())
        {
            self.push(text);
            return true;
        }
        false
    }

    fn push(&mut self, annotation: Annotation) {
        self.annotations.push(annotation);
        self.redo_stack.clear();
    }

    fn annotation(&self, shape: Shape, at: Point) -> Annotation {
        Annotation { shape, look: self.look(self.tool), scale: self.monitor_at(at).scale }
    }

    fn press_button(&mut self, button: Button) -> Action {
        match button {
            Button::Tool(tool) => {
                let committed = self.commit_text();
                self.tool = tool;
                if committed {
                    return self.edited();
                }
            }
            Button::Color(i) => {
                self.set_color(self.settings.palette[i]);
                self.restyle_text();
            }
            Button::Width(i) => {
                self.set_width(i);
                self.restyle_text();
            }
            Button::Style => {
                let len = self.tool.styles().len();
                if len > 1 {
                    let idx = self.tool.index();
                    self.styles[idx] = (self.styles[idx] + 1) % len;
                    self.restyle_text();
                }
            }
            Button::Undo => return self.key(Key::Undo),
            Button::Redo => return self.key(Key::Redo),
            Button::Copy => return self.key(Key::Copy),
            Button::Save => return self.key(Key::Save),
            Button::Close => return Action::Close,
        }
        Action::Redraw
    }

    fn restyle_text(&mut self) {
        let look = self.look(Tool::Text);
        if let Some(t) = &mut self.typing {
            t.look = look;
        }
    }

    /// Dịch vùng chọn theo `(dx, dy)` pixel, giữ trong màn hình.
    pub fn nudge(&mut self, dx: f32, dy: f32) -> Action {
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

    /// Chuột phải: huỷ gõ chữ, hoặc bỏ vùng chọn (nếu chưa vẽ chú thích), hoặc thoát.
    pub fn right_click(&mut self) -> Action {
        if self.is_dragging() {
            return Action::None;
        }
        if self.typing.take().is_some() {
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

    /// Lệnh gọi bằng phím tắt.
    pub fn command(&mut self, command: Command) -> Action {
        match command {
            Command::Copy => self.key(Key::Copy),
            Command::Save => self.key(Key::Save),
            Command::Undo => self.key(Key::Undo),
            Command::Redo => self.key(Key::Redo),
            Command::Tool(tool) => {
                if self.is_dragging() {
                    return Action::None;
                }
                self.press_button(Button::Tool(tool))
            }
        }
    }

    pub fn mouse_down(&mut self, p: Point) -> Action {
        if let Some(toolbar) = self.toolbar()
            && toolbar.panel.contains(p)
        {
            return match toolbar.buttons.iter().find(|(_, a)| a.contains(p)) {
                Some((button, _)) => self.press_button(*button),
                None => Action::None,
            };
        }
        let committed = self.commit_text();
        if let Some(selection) = self.selection {
            if let Some(handle) = self.handle_at(p) {
                self.drag = Drag::Resizing { handle, original: selection };
                return if committed { self.edited() } else { Action::Redraw };
            }
            if selection.contains(p) {
                match self.tool {
                    Tool::Move => self.drag = Drag::Moving { grab: p, original: selection },
                    Tool::Text => {
                        self.typing = Some(self.annotation(Shape::Text(p, String::new()), p));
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
                            Tool::Arrow => Shape::Arrow(p, p),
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
                return if committed { self.edited() } else { Action::Redraw };
            }
        }
        self.drag = Drag::Selecting(p);
        self.selection = Some(Area::from_points(p, p));
        self.clipboard_synced = false;
        Action::Redraw
    }

    /// `constrain` là khi giữ Shift: đường 45 độ, hình vuông, hình tròn.
    pub fn mouse_move(&mut self, p: Point, constrain: bool) -> Action {
        let screen = self.screen;
        let p = Point { x: p.x.clamp(0.0, screen.right), y: p.y.clamp(0.0, screen.bottom) };
        self.cursor_pos = Some(p);
        match self.drag {
            Drag::None => {
                let hover = self
                    .toolbar()
                    .and_then(|t| t.buttons.iter().find(|(_, a)| a.contains(p)).map(|(b, _)| *b));
                if hover == self.hover {
                    return if self.selection.is_none() { Action::Redraw } else { Action::None };
                }
                self.hover = hover;
            }
            Drag::Selecting(start) => self.selection = Some(Area::from_points(start, p)),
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
                        Shape::Line(a, b) | Shape::Arrow(a, b) => {
                            *b = if constrain { snap_angle(*a, p) } else { p };
                        }
                        Shape::Rectangle(a, b) | Shape::Ellipse(a, b) | Shape::Pixelate(a, b) => {
                            *b = if constrain { snap_square(*a, p) } else { p };
                        }
                        Shape::Text(..) | Shape::Number(..) => {}
                    }
                }
            }
        }
        Action::Redraw
    }

    pub fn mouse_up(&mut self) -> Action {
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Selecting(_) | Drag::Resizing { .. } => {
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
            Drag::Drawing => {
                if let Some(draft) = self.draft.take() {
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
            _ => {}
        }
        Action::Redraw
    }

    /// Ký tự từ WM_CHAR. Bộ gõ (Unikey, Telex của Windows) gửi Backspace (8) rồi ký tự mới.
    pub fn character(&mut self, c: char) -> Action {
        let Some(Annotation { shape: Shape::Text(_, text), .. }) = &mut self.typing else {
            return Action::None;
        };
        match c {
            '\u{8}' => {
                text.pop();
            }
            '\r' | '\n' => text.push('\n'),
            c if !c.is_control() => text.push(c),
            _ => return Action::None,
        }
        Action::Redraw
    }

    pub fn key(&mut self, key: Key) -> Action {
        match key {
            Key::Escape => {
                if self.typing.take().is_some() {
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
            Key::Copy | Key::Save => {
                self.commit_text();
                if self.selection.is_none() {
                    // Chưa chọn vùng thì lấy cả màn hình.
                    self.selection = Some(self.screen);
                }
                if key == Key::Copy { Action::Copy } else { Action::Save }
            }
            Key::Paste => {
                if self.typing.is_some() { Action::Paste } else { Action::None }
            }
            Key::Undo => {
                if self.typing.take().is_none()
                    && let Some(a) = self.annotations.pop()
                {
                    self.redo_stack.push(a);
                    return self.edited();
                }
                Action::Redraw
            }
            Key::Redo => {
                if let Some(a) = self.redo_stack.pop() {
                    self.annotations.push(a);
                    return self.edited();
                }
                Action::Redraw
            }
            Key::Left => self.nudge(-1.0, 0.0),
            Key::Right => self.nudge(1.0, 0.0),
            Key::Up => self.nudge(0.0, -1.0),
            Key::Down => self.nudge(0.0, 1.0),
        }
    }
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
        assert_eq!(drag(&mut e, point(500.0, 400.0), point(540.0, 420.0)), Action::RedrawAndSyncClipboard);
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
        // Đang ở công cụ di chuyển thì chọn màu cho tất cả.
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
    fn style_cycles_on_toolbar_button() {
        let mut e = selected();
        e.command(Command::Tool(Tool::Arrow));
        assert_eq!(e.style(), 0);
        assert_eq!(e.style_name(), Some("Thon"));
        assert_eq!(e.press_button(Button::Style), Action::Redraw);
        assert_eq!(e.style(), 1);
        assert_eq!(e.style_name(), Some("Đều"));
        e.press_button(Button::Style);
        assert_eq!(e.style(), 2);
        assert_eq!(e.style_name(), Some("Hai đầu"));
        e.press_button(Button::Style);
        assert_eq!(e.style(), 0);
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
}
