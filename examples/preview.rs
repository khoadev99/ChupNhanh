//! Dựng lại cảnh chụp màn hình và 4 thẻ cửa sổ cài đặt (Light & Dark) để kiểm tra bằng mắt.
use ab_glyph::FontVec;
use chupnhanh::editor::*;
use chupnhanh::paint::{self, Fonts};
use chupnhanh::panel::{HEIGHT, Panel, Tab, WIDTH};
use chupnhanh::render;
use chupnhanh::settings::{Settings, Theme};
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

fn render_overlay(prefix: &str, suffix: &str, theme: Theme, fonts: &Fonts) {
    let mut bg = Pixmap::new(960, 540).unwrap();
    let bg_color = if theme == Theme::Dark { (30, 32, 38) } else { (245, 246, 248) };
    let text_color = if theme == Theme::Dark { (220, 224, 232) } else { (40, 40, 40) };
    bg.fill(paint::color(bg_color.0, bg_color.1, bg_color.2, 255));
    for i in 0..8 {
        let y = 180.0 + i as f32 * 37.0;
        paint::text(&mut bg, &fonts.regular, 12.0, 175.0, y, &format!("#DH100{i}   Khách hàng   0900 000 00{i}"), text_color);
    }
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
    drag(&mut e, p(647.0, 238.0), p(744.0, 269.0));
    e.tool = Tool::Arrow;
    drag(&mut e, p(722.0, 335.0), p(712.0, 273.0));
    drag(&mut e, p(866.0, 312.0), p(834.0, 270.0));
    e.tool = Tool::Number;
    e.mouse_down(p(637.0, 239.0));
    e.mouse_down(p(856.0, 239.0));
    e.tool = Tool::Pixelate;
    drag(&mut e, p(400.0, 180.0), p(520.0, 300.0));
    e.tool = Tool::Marker;
    drag(&mut e, p(180.0, 373.0), p(330.0, 373.0));
    e.tool = Tool::Ellipse;
    drag(&mut e, p(560.0, 330.0), p(620.0, 360.0));
    e.tool = Tool::Text;
    for (at, s) in [(p(651.0, 347.0), "Đơn này bị lỗi"), (p(850.0, 325.0), "Bấm đây")] {
        e.mouse_down(at);
        for c in s.chars() {
            e.character(c);
        }
    }
    e.commit_text();
    // Để công cụ Mũi tên đang chọn để nhìn thấy cả nút đổi kiểu "Thon" trên thanh công cụ.
    e.command(chupnhanh::settings::Command::Tool(Tool::Arrow));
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

    // Các trạng thái thẻ cập nhật trên thẻ Chung.
    panel.tab = Tab::General;
    panel.message.clear();
    panel.update = UpdateState::Available(ReleaseInfo {
        version: "0.7.0".into(),
        tag: "v0.7.0".into(),
        download_url: "https://github.com/khoadev99/ChupNhanh/releases/download/v0.7.0/ChupNhanh.exe".into(),
        html_url: "https://github.com/khoadev99/ChupNhanh/releases/tag/v0.7.0".into(),
    });
    let mut image = Pixmap::new(WIDTH as u32, HEIGHT as u32).unwrap();
    panel.render(&mut image, &settings, fonts, 1.0);
    save_bgra_png(&mut image, &format!("{prefix}.{suffix}.tab3.available.png"));

    panel.update = UpdateState::Downloading { version: "0.7.0".into(), percent: 62 };
    let mut image = Pixmap::new(WIDTH as u32, HEIGHT as u32).unwrap();
    panel.render(&mut image, &settings, fonts, 1.0);
    save_bgra_png(&mut image, &format!("{prefix}.{suffix}.tab3.downloading.png"));
}

fn main() {
    let prefix = std::env::args().nth(1).unwrap();
    let fonts = Fonts { regular: font("DejaVuSans.ttf"), bold: font("DejaVuSans-Bold.ttf"), text: None };
    render_overlay(&prefix, "light", Theme::Light, &fonts);
    render_overlay(&prefix, "dark", Theme::Dark, &fonts);
    render_tabs(&prefix, "light", Theme::Light, &fonts);
    render_tabs(&prefix, "dark", Theme::Dark, &fonts);
}
