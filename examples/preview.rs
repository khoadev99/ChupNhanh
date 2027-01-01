//! Dựng lại cảnh chụp màn hình (chọn cửa sổ, mũi tên kích thước, hình xoay/đang chọn) và 4 thẻ cài đặt.
use ab_glyph::FontVec;
use chupnhanh::editor::*;
use chupnhanh::paint::{self, Fonts};
use chupnhanh::panel::{HEIGHT, Panel, Tab, WIDTH};
use chupnhanh::render;
use chupnhanh::settings::{Command, Settings, Theme};
use chupnhanh::update::{ReleaseInfo, UpdateState};
use tiny_skia::Pixmap;

fn font(name: &str) -> FontVec {
    FontVec::try_from_vec(std::fs::read(format!("/usr/share/fonts/truetype/dejavu/{name}")).unwrap()).unwrap()
}

fn save_bgra_png(pixmap: &mut Pixmap, path: &str) {
    for px in pixmap.data_mut().chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    pixmap.save_png(path).unwrap();
}

fn make_bg(theme: Theme, fonts: &Fonts) -> Pixmap {
    let mut bg = Pixmap::new(960, 540).unwrap();
    let bg_color = if theme == Theme::Dark { (30, 32, 38) } else { (245, 246, 248) };
    let text_color = if theme == Theme::Dark { (220, 224, 232) } else { (40, 40, 40) };
    bg.fill(paint::color(bg_color.0, bg_color.1, bg_color.2, 255));
    for i in 0..8 {
        let y = 180.0 + i as f32 * 37.0;
        paint::text(&mut bg, &fonts.regular, 12.0, 175.0, y, &format!("#DH100{i}   Khách hàng   0900 000 00{i}"), text_color);
    }
    bg
}

fn render_window_hover(prefix: &str, fonts: &Fonts) {
    let bg = make_bg(Theme::Light, fonts);
    let win = Area { left: 150.0, top: 145.0, right: 780.0, bottom: 430.0 };
    let mut e = Editor::with_settings(960.0, 540.0, Vec::new(), Settings { theme: Theme::Dark, ..Settings::default() });
    e.windows = vec![win];
    e.mouse_move(Point { x: 420.0, y: 260.0 }, false);
    let dim = render::dimmed(&bg, 50);
    let mut frame = bg.clone();
    render::frame(&mut frame, &e, &bg, &dim, fonts);
    save_bgra_png(&mut frame, &format!("{prefix}.window_hover.png"));
}

fn render_overlay(prefix: &str, suffix: &str, theme: Theme, fonts: &Fonts) {
    let bg = make_bg(theme, fonts);
    let p = |x, y| Point { x, y };
    let settings = Settings { theme, ..Settings::default() };
    let mut e = Editor::with_settings(960.0, 540.0, Vec::new(), settings);
    let drag = |e: &mut Editor, a, b| {
        e.mouse_down(a);
        e.mouse_move(b, false);
        e.mouse_up();
    };
    drag(&mut e, p(162.0, 170.0), p(930.0, 421.0));
    e.tool = Tool::Rectangle;
    drag(&mut e, p(647.0, 238.0), p(744.0, 274.0));
    // Chọn và xoay nhẹ khung chữ nhật để xem trước tay nắm xoay.
    e.annotations[0].angle = 0.14;

    e.tool = Tool::Arrow;
    drag(&mut e, p(866.0, 312.0), p(834.0, 270.0));
    // Mũi tên ghi kích thước (style 3).
    e.command(Command::Tool(Tool::Arrow));
    e.command(Command::Tool(Tool::Arrow));
    e.command(Command::Tool(Tool::Arrow));
    drag(&mut e, p(180.0, 215.0), p(510.0, 215.0));
    for c in "1200 mm".chars() {
        e.character(c);
    }
    e.commit_text();

    e.tool = Tool::Number;
    e.mouse_down(p(637.0, 239.0));
    e.tool = Tool::Pixelate;
    drag(&mut e, p(380.0, 285.0), p(520.0, 345.0));
    e.tool = Tool::Marker;
    drag(&mut e, p(180.0, 373.0), p(330.0, 373.0));
    e.tool = Tool::Text;
    e.mouse_down(p(651.0, 347.0));
    for c in "Đơn này bị lỗi".chars() {
        e.character(c);
    }
    e.commit_text();

    // Chọn công cụ Di chuyển & bấm chọn khung chữ nhật xoay để thấy khung chọn + nút xoay.
    e.command(Command::Tool(Tool::Move));
    e.mouse_down(p(695.0, 256.0));
    e.mouse_up();
    let copy = e.toolbar().unwrap().buttons.iter().find(|(b, _)| *b == Button::Copy).unwrap().1;
    e.mouse_move(p(copy.left + 5.0, copy.top + 5.0), false);
    let dim = render::dimmed(&bg, 50);
    let mut frame = bg.clone();
    render::frame(&mut frame, &e, &bg, &dim, fonts);
    save_bgra_png(&mut frame, &format!("{prefix}.{suffix}.png"));
}

fn render_tabs(prefix: &str, suffix: &str, theme: Theme, fonts: &Fonts) {
    let settings = Settings {
        theme,
        save_folder: "C:\\Users\\Ban\\Pictures\\Chup".into(),
        remember_selection: true,
        ..Settings::default()
    };
    let mut panel = Panel::new(true);
    for (i, tab) in [Tab::Tools, Tab::Appearance, Tab::Shortcuts, Tab::General].into_iter().enumerate() {
        panel.tab = tab;
        if tab == Tab::Shortcuts {
            panel.message = "Đã đặt Win+Shift+S làm phím chụp mặc định (ưu tiên hơn Snip & Sketch).".into();
        } else {
            panel.message.clear();
        }
        let mut image = Pixmap::new(WIDTH as u32, HEIGHT as u32).unwrap();
        panel.render(&mut image, &settings, fonts, 1.0);
        save_bgra_png(&mut image, &format!("{prefix}.{suffix}.tab{i}.png"));
    }

    // Thư viện ảnh với vài ảnh mẫu.
    let folder = std::env::temp_dir().join("chupnhanh-preview");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("2027-01")).unwrap();
    for i in 0..10u8 {
        let mut shot = Pixmap::new(640, if i % 3 == 0 { 640 } else { 360 }).unwrap();
        shot.fill(tiny_skia::Color::from_rgba8(40 + i * 20, 110, 220 - i * 18, 255));
        shot.save_png(folder.join(format!("2027-01/anh-chup_2027-01-01_15-0{i}-00.png"))).unwrap();
    }
    let library = Settings { save_folder: folder.to_string_lossy().into_owned(), ..settings.clone() };
    panel.tab = Tab::Library;
    panel.refresh_library(&library.save_folder);
    let mut image = Pixmap::new(WIDTH as u32, HEIGHT as u32).unwrap();
    let shown = Settings { save_folder: "C:\\Users\\Ban\\Pictures\\Chup".into(), ..library };
    panel.render(&mut image, &shown, fonts, 1.0);
    save_bgra_png(&mut image, &format!("{prefix}.{suffix}.tab4.png"));

    panel.tab = Tab::General;
    panel.message.clear();
    panel.update = UpdateState::Available(ReleaseInfo {
        version: "0.8.0".into(),
        tag: "v0.8.0".into(),
        download_url: "https://github.com/khoadev99/ChupNhanh/releases/download/v0.8.0/ChupNhanh.exe".into(),
        html_url: "https://github.com/khoadev99/ChupNhanh/releases/tag/v0.8.0".into(),
    });
    let mut image = Pixmap::new(WIDTH as u32, HEIGHT as u32).unwrap();
    panel.render(&mut image, &settings, fonts, 1.0);
    save_bgra_png(&mut image, &format!("{prefix}.{suffix}.tab3.available.png"));
}

fn main() {
    let prefix = std::env::args().nth(1).unwrap();
    let fonts = Fonts { regular: font("DejaVuSans.ttf"), bold: font("DejaVuSans-Bold.ttf"), text: None };
    render_window_hover(&prefix, &fonts);
    render_overlay(&prefix, "light", Theme::Light, &fonts);
    render_overlay(&prefix, "dark", Theme::Dark, &fonts);
    render_tabs(&prefix, "light", Theme::Light, &fonts);
    render_tabs(&prefix, "dark", Theme::Dark, &fonts);
}
