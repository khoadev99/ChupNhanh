//! Dựng lại cảnh chụp màn hình (chọn cửa sổ, kính lúp Ctrl, callout kèm chữ, viền chữ thông minh) và 5 thẻ cài đặt.
use std::path::PathBuf;

use ab_glyph::FontVec;
use chupnhanh::editor::*;
use chupnhanh::paint::{self, Fonts};
use chupnhanh::panel::{HEIGHT, Hit, Panel, Tab, WIDTH};
use chupnhanh::render;
use chupnhanh::settings::{Command, DEFAULT_MAGENTA, Settings, Theme};
use chupnhanh::toast::{OUTER_HEIGHT, OUTER_WIDTH, ToastHit, ToastKind, ToastModel};
use chupnhanh::update::{ReleaseInfo, UpdateState};
use tiny_skia::{Pixmap, PixmapPaint, Transform};

const DEMO_ACCENT: (u8, u8, u8) = (4, 120, 87); // #047857

fn demo_settings(theme: Theme) -> Settings {
    let mut s = Settings {
        theme,
        accent: DEMO_ACCENT,
        common_color: DEMO_ACCENT,
        ..Settings::default()
    };
    s.palette[0] = DEMO_ACCENT;
    for t in &mut s.tools {
        if t.color == DEFAULT_MAGENTA {
            t.color = DEMO_ACCENT;
        }
    }
    s
}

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
    let dim = render::dimmed(&bg, 60);
    let mut frame = bg.clone();
    render::frame(&mut frame, &e, &bg, &dim, fonts);
    save_bgra_png(&mut frame, &format!("{prefix}.window_hover.png"));
}

fn render_magnifier(prefix: &str, fonts: &Fonts) {
    let bg = make_bg(Theme::Light, fonts);
    let mut e = Editor::with_settings(960.0, 540.0, Vec::new(), Settings { theme: Theme::Dark, ..Settings::default() });
    e.mouse_move_with(Point { x: 295.0, y: 256.0 }, false, true, Some(fonts));
    let _ = e.set_ctrl(true);
    let dim = render::dimmed(&bg, 60);
    let mut frame = bg.clone();
    render::frame(&mut frame, &e, &bg, &dim, fonts);
    save_bgra_png(&mut frame, &format!("{prefix}.magnifier.png"));
}

fn render_overlay(prefix: &str, suffix: &str, theme: Theme, fonts: &Fonts) {
    let bg = make_bg(theme, fonts);
    let p = |x, y| Point { x, y };
    let settings = demo_settings(theme);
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

    // Mũi tên kèm chữ (style 4).
    e.command(Command::Tool(Tool::Arrow));
    drag(&mut e, p(535.0, 305.0), p(465.0, 265.0));
    for c in "Chú thích".chars() {
        e.character(c);
    }
    e.commit_text();

    // Khung chữ nhật kèm chữ (style 3).
    e.command(Command::Tool(Tool::Rectangle));
    e.command(Command::Tool(Tool::Rectangle));
    e.command(Command::Tool(Tool::Rectangle));
    e.command(Command::Tool(Tool::Rectangle));
    drag(&mut e, p(560.0, 200.0), p(695.0, 232.0));
    for c in "Quan trọng".chars() {
        e.character(c);
    }
    e.commit_text();

    e.tool = Tool::Number;
    e.mouse_down(p(637.0, 239.0));
    e.tool = Tool::Pixelate;
    drag(&mut e, p(380.0, 285.0), p(520.0, 345.0));
    e.tool = Tool::Marker;
    drag(&mut e, p(180.0, 373.0), p(330.0, 373.0));

    // Chữ tương phản thấp trên nền để thấy viền chữ thông minh (smart halo).
    e.tool = Tool::Text;
    let low_contrast = if theme == Theme::Dark { (42, 46, 56) } else { (252, 252, 255) };
    e.mouse_down(p(642.0, 347.0));
    for c in "Viền chữ thông minh".chars() {
        e.character(c);
    }
    e.commit_text();
    if let Some(a) = e.annotations.last_mut() {
        a.look.color = low_contrast;
    }

    // Chọn công cụ Di chuyển & bấm chọn khung chữ nhật xoay để thấy khung chọn + nút xoay.
    e.command(Command::Tool(Tool::Move));
    e.mouse_down(p(695.0, 256.0));
    e.mouse_up();
    let copy = e.toolbar().unwrap().buttons.iter().find(|(b, _)| *b == Button::Copy).unwrap().1;
    e.mouse_move(p(copy.left + 5.0, copy.top + 5.0), false);
    let dim = render::dimmed(&bg, 60);
    let mut frame = bg.clone();
    render::frame(&mut frame, &e, &bg, &dim, fonts);
    save_bgra_png(&mut frame, &format!("{prefix}.{suffix}.png"));
}

fn render_tabs(prefix: &str, suffix: &str, theme: Theme, fonts: &Fonts) {
    let settings = Settings {
        save_folder: "C:\\Users\\Ban\\Pictures\\Chup".into(),
        remember_selection: true,
        ask_save_location: false,
        ..demo_settings(theme)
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

    // Tab Công cụ chế độ dùng chung màu/độ dày (kèm bản dark teal để so sánh trực tiếp).
    panel.tab = Tab::Tools;
    panel.message.clear();
    let shared_settings = Settings {
        separate_tool_colors: false,
        accent: DEMO_ACCENT,
        ..settings.clone()
    };
    let mut shared_img = Pixmap::new(WIDTH as u32, HEIGHT as u32).unwrap();
    panel.render(&mut shared_img, &shared_settings, fonts, 1.0);
    save_bgra_png(&mut shared_img, &format!("{prefix}.{suffix}.tab0.shared.png"));

    // Thư viện ảnh & video: 2 thư mục tháng với định dạng tên img_/video_.
    let folder = std::env::temp_dir().join("chupnhanh-preview");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("2027-01")).unwrap();
    std::fs::create_dir_all(folder.join("2026-12")).unwrap();
    for i in 0..4u8 {
        let mut shot = Pixmap::new(640, if i % 2 == 0 { 640 } else { 360 }).unwrap();
        shot.fill(tiny_skia::Color::from_rgba8(40 + i * 35, 110, 220 - i * 25, 255));
        shot.save_png(folder.join(format!("2027-01/img_20270102_13545{i}.png"))).unwrap();
    }
    std::fs::write(folder.join("2027-01/video_20270102_135500.mp4"), vec![0u8; 420_000]).unwrap();
    for i in 0..2u8 {
        let mut shot = Pixmap::new(640, 360).unwrap();
        shot.fill(tiny_skia::Color::from_rgba8(180 - i * 40, 80 + i * 40, 140, 255));
        shot.save_png(folder.join(format!("2026-12/img_20261228_09300{i}.png"))).unwrap();
    }
    let mut library = Settings { save_folder: folder.to_string_lossy().into_owned(), ..settings.clone() };
    panel.tab = Tab::Library;
    panel.refresh_library(&library.save_folder);
    let mut folders_img = Pixmap::new(WIDTH as u32, HEIGHT as u32).unwrap();
    let shown = Settings { save_folder: "C:\\Users\\Ban\\Pictures\\Chup".into(), ..library.clone() };
    panel.render(&mut folders_img, &shown, fonts, 1.0);
    save_bgra_png(&mut folders_img, &format!("{prefix}.{suffix}.tab4.folders.png"));

    // Mở vào thư mục tháng đầu tiên (2027-01) để kiểm tra danh sách tệp kèm dung lượng.
    panel.click(Some(Hit::LibraryFolder(0)), &mut library);
    let mut files_img = Pixmap::new(WIDTH as u32, HEIGHT as u32).unwrap();
    panel.render(&mut files_img, &shown, fonts, 1.0);
    save_bgra_png(&mut files_img, &format!("{prefix}.{suffix}.tab4.files.png"));
    panel.click(Some(Hit::LibraryBack), &mut library);

    panel.tab = Tab::General;
    panel.message.clear();
    panel.update = UpdateState::Available(ReleaseInfo {
        version: "0.10.0".into(),
        tag: "v0.10.0".into(),
        download_url: "https://github.com/khoadev99/ChupNhanh/releases/download/v0.10.0/ChupNhanh.exe".into(),
        html_url: "https://github.com/khoadev99/ChupNhanh/releases/tag/v0.10.0".into(),
    });
    let mut image = Pixmap::new(WIDTH as u32, HEIGHT as u32).unwrap();
    panel.render(&mut image, &settings, fonts, 1.0);
    save_bgra_png(&mut image, &format!("{prefix}.{suffix}.tab3.available.png"));
}

fn render_toasts(prefix: &str, fonts: &Fonts) {
    let mut thumb = Pixmap::new(320, 180).unwrap();
    thumb.fill(paint::color(236, 240, 248, 255));
    paint::fill_area(&mut thumb, Area { left: 0.0, top: 0.0, right: 320.0, bottom: 28.0 }, paint::color(38, 44, 58, 255));
    paint::fill_area(&mut thumb, Area { left: 16.0, top: 44.0, right: 220.0, bottom: 64.0 }, paint::color(4, 120, 87, 220));
    for i in 0..4 {
        let y = 78.0 + i as f32 * 22.0;
        paint::fill_area(&mut thumb, Area { left: 16.0, top: y, right: 290.0 - (i % 2) as f32 * 60.0, bottom: y + 10.0 }, paint::color(140, 152, 178, 255));
    }

    let cases = [
        (
            "toast.image.dark",
            true,
            DEMO_ACCENT,
            ToastKind::ImageCopied { width: 1280, height: 720, saved_path: None, size: None },
            Some(ToastHit::Primary),
            (32, 36, 48),
        ),
        (
            "toast.image.light",
            false,
            DEMO_ACCENT,
            ToastKind::ImageSaved {
                width: 1280,
                height: 720,
                path: PathBuf::from("img_20270102_135453.png"),
                size: 245_760,
            },
            None,
            (214, 220, 232),
        ),
        (
            "toast.video.dark",
            true,
            (13, 148, 136),
            ToastKind::VideoSaved {
                width: 1920,
                height: 1080,
                duration_ms: 83_000,
                path: PathBuf::from("video_20270102_140112.mp4"),
                size: 4_820_000,
            },
            Some(ToastHit::Secondary),
            (26, 32, 42),
        ),
    ];

    for (name, dark, accent, kind, hover, backdrop) in cases {
        let model = ToastModel {
            kind,
            thumb: Some(thumb.clone()),
            dark,
            accent,
            hover,
        };
        let mut toast = Pixmap::new(OUTER_WIDTH as u32, OUTER_HEIGHT as u32).unwrap();
        model.render(&mut toast, fonts, 1.0);
        let mut sheet = Pixmap::new(OUTER_WIDTH as u32, OUTER_HEIGHT as u32).unwrap();
        sheet.fill(paint::color(backdrop.0, backdrop.1, backdrop.2, 255));
        sheet.draw_pixmap(0, 0, toast.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        save_bgra_png(&mut sheet, &format!("{prefix}.{name}.png"));
    }
}

fn main() {
    let prefix = std::env::args().nth(1).unwrap();
    let fonts = Fonts { regular: font("DejaVuSans.ttf"), bold: font("DejaVuSans-Bold.ttf"), text: None };
    render_window_hover(&prefix, &fonts);
    render_magnifier(&prefix, &fonts);
    render_overlay(&prefix, "light", Theme::Light, &fonts);
    render_overlay(&prefix, "dark", Theme::Dark, &fonts);
    render_tabs(&prefix, "light", Theme::Light, &fonts);
    render_tabs(&prefix, "dark", Theme::Dark, &fonts);
    render_toasts(&prefix, &fonts);
}
