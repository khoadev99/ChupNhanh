//! Lớp Windows: biểu tượng khay, phím tắt, điều phối module chụp/ghim/cuộn/quay, cài đặt, clipboard async, tự cập nhật.

mod capture;
mod pin;
mod recorder;
mod scroll_win;
mod toast_win;

use std::cell::{Cell, OnceCell, RefCell};
use std::io::Write;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

use ab_glyph::FontVec;
use chupnhanh::editor::{Area, Monitor, Point};
use chupnhanh::library::{self, MediaKind};
use chupnhanh::paint::{Fonts, circle, color, color_rgb, fill, fill_area};
use chupnhanh::panel::{self, CaptureSupport, ColorTarget, Panel, Request, Slot, Tab};
use chupnhanh::render;
use chupnhanh::settings::*;
use chupnhanh::settings::VK_ESCAPE;
use chupnhanh::update::{self, CURRENT_VERSION, ReleaseInfo, UpdateState};
use tiny_skia::Pixmap;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Ole::OleInitialize;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Tiêu đề cửa sổ ẩn mang số phiên bản để bản mới nhận ra bản cũ đang chạy.
const APP_TITLE: &str = concat!("Chụp Nhanh ", env!("CARGO_PKG_VERSION"));
const MAIN_CLASS: &str = "ChupNhanhMain";
const SETTINGS_CLASS: &str = "ChupNhanhSettings";
pub(crate) const MESSAGE_CAPTURE: u32 = WM_APP + 1;
const MESSAGE_TRAY: u32 = WM_APP + 2;
const MESSAGE_SETTINGS: u32 = WM_APP + 3;
const MESSAGE_RECORD_HOTKEY: u32 = WM_APP + 4;
const MESSAGE_UPDATE: u32 = WM_APP + 5;
pub(crate) const MESSAGE_CLIPBOARD_READY: u32 = WM_APP + 6;
const MESSAGE_MOUSE_LEFT: u32 = 0x02A3;
const PBT_APMSUSPEND_CODE: usize = 0x0004;
/// Phím ảo chưa gán để báo Windows rằng Win/Alt đã nằm trong tổ hợp, tránh bật Start Menu.
const MASK_KEY: u16 = 0xE8;
const COMMAND_CAPTURE: usize = 1;
/// Không đổi số này: bản mới dùng nó để bảo bản cũ thoát.
const COMMAND_EXIT: usize = 2;
const COMMAND_DELAYED: usize = 3;
const COMMAND_SETTINGS: usize = 4;
const COMMAND_CLOSE_PINS: usize = 5;
const TIMER_CAPTURE: usize = 1;
const HOTKEY_PAUSE_ID: i32 = 10;
const CLIPBOARD_DIB: u32 = 8;
const CLIPBOARD_UNICODE_TEXT: u32 = 13;
const AUTOSTART_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const AUTOSTART_NAME: &str = "ChupNhanh";
const PERSONALIZE_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

struct SettingsWindow {
    window: HWND,
    panel: Panel,
    frame: Pixmap,
    scale: f32,
    icon: HICON,
}

pub(crate) struct App {
    pub(crate) main: HWND,
    pub(crate) fonts: RefCell<Fonts>,
    loaded_text_font: Cell<Option<usize>>,
    pub(crate) one_shot: bool,
    taskbar_created: u32,
    tray_icon: Cell<HICON>,
}

struct UpdateShared {
    state: UpdateState,
    available: Option<ReleaseInfo>,
    busy: bool,
    restart_exe: Option<PathBuf>,
    open_url: Option<String>,
}

struct ClipboardJob {
    seq: u64,
    image: Pixmap,
}

struct ClipboardChannel {
    queue: Mutex<Option<ClipboardJob>>,
    cv: Condvar,
    last_result: Mutex<(u64, bool)>,
    main_addr: AtomicU64,
}

static UPDATE: OnceLock<Mutex<UpdateShared>> = OnceLock::new();
static CLIPBOARD_GEN: AtomicU64 = AtomicU64::new(0);
static CLIPBOARD_CHAN: OnceLock<ClipboardChannel> = OnceLock::new();

fn update_shared() -> &'static Mutex<UpdateShared> {
    UPDATE.get_or_init(|| {
        Mutex::new(UpdateShared {
            state: UpdateState::Idle,
            available: None,
            busy: false,
            restart_exe: None,
            open_url: None,
        })
    })
}

fn clipboard_channel() -> &'static ClipboardChannel {
    CLIPBOARD_CHAN.get_or_init(|| {
        let chan = ClipboardChannel {
            queue: Mutex::new(None),
            cv: Condvar::new(),
            last_result: Mutex::new((0, true)),
            main_addr: AtomicU64::new(0),
        };
        std::thread::spawn(clipboard_worker_loop);
        chan
    })
}

fn clipboard_worker_loop() {
    let chan = clipboard_channel();
    loop {
        let mut job = {
            let Ok(mut guard) = chan.queue.lock() else { return };
            while guard.is_none() {
                guard = match chan.cv.wait(guard) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            guard.take().unwrap()
        };

        // Gom các thao tác sửa liên tiếp trong 100ms để không nghẽn luồng giao diện và clipboard.
        loop {
            let Ok(guard) = chan.queue.lock() else { return };
            let (mut next, timeout) = match chan.cv.wait_timeout(guard, std::time::Duration::from_millis(100)) {
                Ok(res) => res,
                Err(_) => return,
            };
            if let Some(newer) = next.take() {
                job = newer;
                continue;
            }
            if timeout.timed_out() {
                break;
            }
        }

        if CLIPBOARD_GEN.load(Ordering::Acquire) != job.seq {
            continue;
        }
        let owner = chan.main_addr.load(Ordering::Acquire) as usize as HWND;
        let ok = unsafe { copy_to_clipboard_with_retries(owner, &job.image, 3, 15) };
        if let Ok(mut res) = chan.last_result.lock() {
            *res = (job.seq, ok);
        }
        if !owner.is_null() {
            unsafe { PostMessageW(owner, MESSAGE_CLIPBOARD_READY, 0, 0) };
        }
    }
}

pub(crate) fn schedule_auto_copy(owner: HWND, image: Pixmap) {
    let seq = CLIPBOARD_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    let chan = clipboard_channel();
    chan.main_addr.store(owner as usize as u64, Ordering::Release);
    if let Ok(mut q) = chan.queue.lock() {
        *q = Some(ClipboardJob { seq, image });
        chan.cv.notify_one();
    }
}

pub(crate) fn cancel_pending_auto_copy() {
    CLIPBOARD_GEN.fetch_add(1, Ordering::AcqRel);
    if let Some(chan) = CLIPBOARD_CHAN.get()
        && let Ok(mut q) = chan.queue.lock()
    {
        *q = None;
    }
}

/// Trả về `true` nếu tác vụ `auto_copy` mới nhất đã ghi clipboard thành công.
pub(crate) fn auto_copy_done() -> bool {
    let seq = CLIPBOARD_GEN.load(Ordering::Acquire);
    if seq == 0 {
        return false;
    }
    CLIPBOARD_CHAN
        .get()
        .and_then(|c| c.last_result.lock().ok().map(|r| *r == (seq, true)))
        .unwrap_or(false)
}

thread_local! {
    static PREFERENCES: RefCell<Option<SettingsWindow>> = const { RefCell::new(None) };
    pub(crate) static SETTINGS: RefCell<Settings> = RefCell::new(Settings::default());
    static HOTKEYS_ON: Cell<bool> = const { Cell::new(false) };
    static PAUSE_HOTKEY_ON: Cell<bool> = const { Cell::new(false) };
    static APP: OnceCell<App> = const { OnceCell::new() };
    static KEYBOARD_HOOK: Cell<HHOOK> = const { Cell::new(null_mut()) };
    static HOOK_HOTKEYS: Cell<[Hotkey; 2]> = const { Cell::new([Hotkey::NONE; 2]) };
    static HOOK_RECORD_WINDOW: Cell<HWND> = const { Cell::new(null_mut()) };
    /// (vk, modifiers) của phím vừa nuốt để chặn lặp phím và nuốt luôn KEYUP tương ứng.
    static HOOK_SWALLOWED: Cell<(u16, u8)> = const { Cell::new((0, 0)) };
    pub(crate) static LAST_SELECTION: Cell<Option<Area>> = const { Cell::new(None) };
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub(crate) fn from_wide(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

pub(crate) fn with_app<R>(f: impl FnOnce(&App) -> R) -> Option<R> {
    APP.with(|a| a.get().map(f))
}

/// Không được giữ mượn này khi gọi API có thể bơm thông điệp ngược vào cửa sổ.
fn with_preferences<R>(f: impl FnOnce(&mut SettingsWindow) -> R) -> Option<R> {
    PREFERENCES.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
}

pub(crate) fn settings() -> Settings {
    SETTINGS.with(|s| s.borrow().clone())
}

pub(crate) fn message_box(owner: HWND, text: &str) {
    unsafe {
        MessageBoxW(owner, wide(text).as_ptr(), wide("Chụp Nhanh").as_ptr(), MB_OK | MB_ICONWARNING | MB_TOPMOST);
    }
}

pub(crate) fn redraw(window: HWND) {
    unsafe { InvalidateRect(window, null(), 0) };
}

pub(crate) fn point_from(lparam: LPARAM) -> Point {
    Point { x: (lparam & 0xFFFF) as u16 as i16 as f32, y: ((lparam >> 16) & 0xFFFF) as u16 as i16 as f32 }
}

pub(crate) fn pressed(key: u16) -> bool {
    unsafe { GetKeyState(key as i32) < 0 }
}

/// Tổ hợp phím đang bấm. Bộ gõ kiểu IME báo VK_PROCESSKEY, khi đó suy lại từ mã quét.
pub(crate) fn current_hotkey(wparam: WPARAM, lparam: LPARAM) -> Hotkey {
    let mut key = wparam as u16;
    if key == VK_PROCESSKEY {
        let scan = ((lparam >> 16) & 0xFF) as u32;
        key = unsafe { MapVirtualKeyW(scan, MAPVK_VSC_TO_VK) } as u16;
    }
    let modifiers = [
        (pressed(VK_CONTROL), CONTROL),
        (pressed(VK_SHIFT), SHIFT),
        (pressed(VK_MENU), ALT),
        (pressed(VK_LWIN) || pressed(VK_RWIN), WINDOWS),
    ]
    .into_iter()
    .filter(|(down, _)| *down)
    .fold(0, |all, (_, bit)| all | bit);
    Hotkey::new(modifiers, key)
}

pub(crate) fn bitmap_info(width: i32, height: i32) -> BITMAPINFO {
    let mut info: BITMAPINFO = unsafe { zeroed() };
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info
}

pub(crate) unsafe fn blit(dc: HDC, frame: &Pixmap) {
    let (width, height) = (frame.width() as i32, frame.height() as i32);
    let info = bitmap_info(width, -height);
    unsafe {
        SetDIBitsToDevice(
            dc,
            0,
            0,
            width as u32,
            height as u32,
            0,
            0,
            0,
            height as u32,
            frame.data().as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
        );
    }
}

pub(crate) unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _: HDC,
    rect: *mut RECT,
    list: LPARAM,
) -> windows_sys::core::BOOL {
    unsafe {
        let list = &mut *(list as *mut Vec<Monitor>);
        let (mut x, mut y) = (96u32, 96u32);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        let r = *rect;
        list.push(Monitor {
            area: Area { left: r.left as f32, top: r.top as f32, right: r.right as f32, bottom: r.bottom as f32 },
            scale: x as f32 / 96.0,
        });
        1
    }
}

fn load_font(names: &[&str]) -> Option<FontVec> {
    let windows = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    names.iter().find_map(|name| {
        let data = std::fs::read(format!("{windows}\\Fonts\\{name}")).ok()?;
        FontVec::try_from_vec(data).ok()
    })
}

/// Chỉ đọc file font từ đĩa khi người dùng đổi font trong Cài đặt.
pub(crate) fn ensure_text_font(font: usize) {
    with_app(|a| {
        if a.loaded_text_font.get() != Some(font) {
            a.fonts.borrow_mut().text = load_font(&[FONTS[font].1]);
            a.loaded_text_font.set(Some(font));
        }
    });
}

pub(crate) fn load_fonts_copy(text_font_idx: usize) -> Option<Fonts> {
    let regular = load_font(&["segoeui.ttf", "arial.ttf", "tahoma.ttf"])?;
    let bold = load_font(&["segoeuib.ttf", "arialbd.ttf", "tahomabd.ttf", "segoeui.ttf", "arial.ttf"])?;
    let text = FONTS.get(text_font_idx).and_then(|f| load_font(&[f.1]));
    Some(Fonts { regular, bold, text })
}

// ---------- Cấu hình ----------

pub(crate) fn is_portable_mode() -> bool {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        return dir.join("settings.txt").exists() || dir.join("portable.txt").exists();
    }
    false
}

/// Chế độ portable: nếu cạnh file exe có `settings.txt` hoặc `portable.txt` thì dùng luôn file tại chỗ.
pub(crate) fn settings_path() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let local = dir.join("settings.txt");
        if local.exists() || dir.join("portable.txt").exists() {
            return Some(local);
        }
    }
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("ChupNhanh").join("settings.txt"))
}

fn load_settings() {
    if let Some(text) = settings_path().and_then(|p| std::fs::read_to_string(p).ok()) {
        let (parsed, migrated) = Settings::parse_with_migration(&text);
        if let Some([left, top, right, bottom]) = parsed.last_selection {
            LAST_SELECTION.set(Some(Area { left, top, right, bottom }));
        }
        SETTINGS.with(|s| *s.borrow_mut() = parsed);
        if migrated {
            let _ = save_settings();
        }
    }
}

pub(crate) fn save_settings() -> Result<(), String> {
    let path = settings_path().ok_or("Không tìm thấy thư mục AppData")?;
    let map_write_err = |e: std::io::Error| {
        if is_portable_mode()
            && matches!(e.kind(), std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem)
        {
            format!(
                "Thư mục Portable đang chỉ đọc (không ghi được {}). Hãy chuyển app sang thư mục có quyền ghi.",
                path.display()
            )
        } else {
            e.to_string()
        }
    };
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(map_write_err)?;
    }
    // Ghi ra file tạm rồi đổi tên, để mất điện giữa chừng không làm hỏng cấu hình.
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, settings().serialize()).map_err(map_write_err)?;
    std::fs::rename(&temporary, &path).map_err(map_write_err)
}

// ---------- Phím tắt toàn hệ thống ----------

fn system_modifiers(modifiers: u8) -> HOT_KEY_MODIFIERS {
    [(CONTROL, MOD_CONTROL), (SHIFT, MOD_SHIFT), (ALT, MOD_ALT), (WINDOWS, MOD_WIN)]
        .into_iter()
        .filter(|(bit, _)| modifiers & bit != 0)
        .fold(MOD_NOREPEAT, |all, (_, flag)| all | flag)
}

fn register(id: i32, hotkey: Hotkey) -> bool {
    let Some(main) = with_app(|a| a.main) else { return false };
    unsafe { RegisterHotKey(main, id, system_modifiers(hotkey.modifiers), hotkey.key as u32) != 0 }
}

fn unregister(id: i32) {
    if let Some(main) = with_app(|a| a.main) {
        unsafe { UnregisterHotKey(main, id) };
    }
}

pub(crate) fn register_pause_hotkey(on: bool) {
    if on {
        if !PAUSE_HOTKEY_ON.get() {
            let ok = register(HOTKEY_PAUSE_ID, Hotkey::new(ALT, 'P' as u16));
            PAUSE_HOTKEY_ON.set(ok);
        }
    } else if PAUSE_HOTKEY_ON.get() {
        unregister(HOTKEY_PAUSE_ID);
        PAUSE_HOTKEY_ON.set(false);
    }
}

fn is_free(hotkey: Hotkey) -> bool {
    let free = register(99, hotkey);
    unregister(99);
    free
}

fn capture_support(hotkey: Hotkey) -> CaptureSupport {
    if is_free(hotkey) { CaptureSupport::Direct } else { CaptureSupport::HookFallback }
}

fn async_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn hook_modifiers(flags: KBDLLHOOKSTRUCT_FLAGS) -> u8 {
    let ctrl = async_down(VK_LCONTROL) || async_down(VK_RCONTROL);
    let shift = async_down(VK_LSHIFT) || async_down(VK_RSHIFT);
    let alt = (flags & LLKHF_ALTDOWN) != 0 || async_down(VK_LMENU) || async_down(VK_RMENU);
    let win = async_down(VK_LWIN) || async_down(VK_RWIN);
    [(ctrl, CONTROL), (shift, SHIFT), (alt, ALT), (win, WINDOWS)]
        .into_iter()
        .filter(|(down, _)| *down)
        .fold(0, |all, (_, bit)| all | bit)
}

/// Gửi phím ảo chưa gán (0xE8) để Windows biết Win/Alt đã nằm trong tổ hợp phím, tránh bật Start Menu.
unsafe fn suppress_menu_key() {
    let make = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: MASK_KEY,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [make(0), make(KEYEVENTF_KEYUP)];
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
}

unsafe extern "system" fn keyboard_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && lparam != 0 {
            let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
            // Bỏ qua sự kiện do SendInput bơm vào (bao gồm MASK_KEY).
            if (kb.flags & LLKHF_INJECTED) == 0 {
                let vk = kb.vkCode as u16;
                let msg = wparam as u32;
                if msg == WM_KEYUP || msg == WM_SYSKEYUP {
                    if HOOK_SWALLOWED.get().0 == vk && vk != 0 {
                        HOOK_SWALLOWED.set((0, 0));
                        return 1;
                    }
                } else if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && !is_modifier_key(vk) {
                    let mods = hook_modifiers(kb.flags);
                    let (sw_vk, sw_mods) = HOOK_SWALLOWED.get();
                    if sw_vk == vk {
                        if mods == sw_mods {
                            return 1;
                        }
                        HOOK_SWALLOWED.set((0, 0));
                    }
                    let pressed_hotkey = Hotkey::new(mods, vk);
                    let record_win = HOOK_RECORD_WINDOW.get();
                    if !record_win.is_null() {
                        if !pressed_hotkey.is_system_locked() {
                            HOOK_SWALLOWED.set((vk, mods));
                            if mods & (WINDOWS | ALT) != 0 {
                                suppress_menu_key();
                            }
                            PostMessageW(record_win, MESSAGE_RECORD_HOTKEY, mods as WPARAM, vk as LPARAM);
                            return 1;
                        }
                    } else if HOOK_HOTKEYS.get().contains(&pressed_hotkey) {
                        HOOK_SWALLOWED.set((vk, mods));
                        if mods & (WINDOWS | ALT) != 0 {
                            suppress_menu_key();
                        }
                        if let Some(main) = with_app(|a| a.main) {
                            PostMessageW(main, MESSAGE_CAPTURE, 0, 0);
                        }
                        return 1;
                    }
                }
            }
        }
        CallNextHookEx(null_mut(), code, wparam, lparam)
    }
}

fn uninstall_keyboard_hook() {
    HOOK_SWALLOWED.set((0, 0));
    let hook = KEYBOARD_HOOK.replace(null_mut());
    if !hook.is_null() {
        unsafe { UnhookWindowsHookEx(hook) };
    }
}

fn refresh_keyboard_hook() -> bool {
    let needs = !HOOK_RECORD_WINDOW.get().is_null() || HOOK_HOTKEYS.get().iter().any(|h| h.is_set());
    if needs {
        if KEYBOARD_HOOK.get().is_null() {
            let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), GetModuleHandleW(null()), 0) };
            KEYBOARD_HOOK.set(hook);
        }
        !KEYBOARD_HOOK.get().is_null()
    } else {
        uninstall_keyboard_hook();
        false
    }
}

/// Bật hoặc tắt phím chụp (tự fallback sang hook WH_KEYBOARD_LL cho phím bị Windows giữ).
/// Trả về nhãn các phím hoạt động.
fn set_hotkeys(on: bool) -> Vec<String> {
    let mut working = Vec::new();
    if with_app(|a| a.one_shot) == Some(true) {
        return working;
    }
    if !on {
        if HOTKEYS_ON.get() {
            HOTKEYS_ON.set(false);
            unregister(1);
            unregister(2);
        }
        HOOK_HOTKEYS.set([Hotkey::NONE; 2]);
        refresh_keyboard_hook();
        return working;
    }
    if HOTKEYS_ON.get() {
        return working;
    }
    HOTKEYS_ON.set(true);
    let mut fallback = [Hotkey::NONE; 2];
    let mut labels = [None, None];
    for (i, hotkey) in settings().capture_hotkeys.into_iter().enumerate() {
        let id = i as i32 + 1;
        if !hotkey.is_set() {
            continue;
        }
        if register(id, hotkey) {
            labels[i] = Some(hotkey.label());
        } else if !hotkey.is_system_locked() {
            fallback[i] = hotkey;
        }
    }
    HOOK_HOTKEYS.set(fallback);
    if fallback.iter().any(|h| h.is_set()) {
        if refresh_keyboard_hook() {
            for (i, h) in fallback.into_iter().enumerate() {
                if h.is_set() {
                    labels[i] = Some(format!("{} (ưu tiên)", h.label()));
                }
            }
        } else {
            HOOK_HOTKEYS.set([Hotkey::NONE; 2]);
        }
    } else {
        refresh_keyboard_hook();
    }
    for label in labels.into_iter().flatten() {
        working.push(label);
    }
    working
}

// ---------- Khởi động ----------

pub fn run() {
    std::panic::set_hook(Box::new(|info| message_box(null_mut(), &format!("Ứng dụng gặp lỗi: {info}"))));
    let arguments: Vec<String> = std::env::args().collect();
    let one_shot = arguments.iter().any(|a| a == "--capture");
    let show_settings = arguments.iter().any(|a| a == "--settings");
    let updated = arguments.iter().any(|a| a == "--updated");
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        OleInitialize(null());

        // Chỉ chạy một bản. Mở lại (hoặc bấm biểu tượng trên taskbar) sẽ mở bảng Cài đặt.
        CreateMutexW(null(), 0, wide("Local\\ChupNhanhMutex").as_ptr());
        let mut replaced_old = false;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if !replace_old_version(one_shot, updated) {
                return;
            }
            replaced_old = true;
        }
        cleanup_old_exe();
        if updated || replaced_old {
            sync_autostart_path();
        }

        let regular = load_font(&["segoeui.ttf", "arial.ttf", "tahoma.ttf"]);
        let bold = load_font(&["segoeuib.ttf", "arialbd.ttf", "tahomabd.ttf", "segoeui.ttf", "arial.ttf"]);
        let (Some(regular), Some(bold)) = (regular, bold) else {
            message_box(null_mut(), "Không đọc được font trong C:\\Windows\\Fonts.");
            return;
        };
        load_settings();

        let instance = GetModuleHandleW(null());
        register_window_class(instance, MAIN_CLASS, 0, main_procedure, null_mut(), null_mut());
        capture::register_class(instance);
        pin::register_class(instance);
        scroll_win::register_class(instance);
        recorder::register_class(instance);
        toast_win::register_class(instance);
        let arrow = LoadCursorW(null_mut(), IDC_ARROW);
        register_window_class(instance, SETTINGS_CLASS, 0, settings_procedure, arrow, make_icon(settings().accent));
        let main = CreateWindowExW(
            0,
            wide(MAIN_CLASS).as_ptr(),
            wide(APP_TITLE).as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if main.is_null() {
            message_box(null_mut(), "Không tạo được cửa sổ.");
            return;
        }

        let app = App {
            main,
            fonts: RefCell::new(Fonts { regular, bold, text: None }),
            loaded_text_font: Cell::new(None),
            one_shot,
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            tray_icon: Cell::new(null_mut()),
        };
        APP.with(|a| {
            let _ = a.set(app);
        });

        if one_shot {
            PostMessageW(main, MESSAGE_CAPTURE, 0, 0);
        } else {
            let working = set_hotkeys(true);
            add_tray_icon(Some(working.join(" hoặc ")));
            if show_settings {
                PostMessageW(main, MESSAGE_SETTINGS, 0, 0);
            }
        }

        let mut message: MSG = zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn exe_with_suffix(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Xoá file `.old` còn lại sau khi vừa tự cập nhật.
fn cleanup_old_exe() {
    let Ok(exe) = std::env::current_exe() else { return };
    let old = exe_with_suffix(&exe, ".old");
    if !old.exists() {
        return;
    }
    std::thread::spawn(move || {
        for _ in 0..20 {
            if std::fs::remove_file(&old).is_ok() || !old.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    });
}

/// Đã có bản đang chạy. Cùng phiên bản: nhờ nó làm việc rồi thoát (false).
/// Khác phiên bản: bảo nó thoát để bản này thay (true).
unsafe fn replace_old_version(capture: bool, updated: bool) -> bool {
    unsafe {
        let class = wide(MAIN_CLASS);
        let other = FindWindowW(class.as_ptr(), null());
        if other.is_null() {
            if updated {
                std::thread::sleep(std::time::Duration::from_millis(150));
                return true;
            }
            return false;
        }
        let mut title = [0u16; 64];
        GetWindowTextW(other, title.as_mut_ptr(), title.len() as i32);
        if from_wide(&title) == APP_TITLE {
            AllowSetForegroundWindow(ASFW_ANY);
            let message = if capture { MESSAGE_CAPTURE } else { MESSAGE_SETTINGS };
            PostMessageW(other, message, 0, 0);
            return false;
        }
        PostMessageW(other, WM_COMMAND, COMMAND_EXIT, 0);
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if FindWindowW(class.as_ptr(), null()).is_null() {
                return true;
            }
        }
        message_box(null_mut(), "Bản cũ chưa thoát. Chuột phải biểu tượng ở khay, chọn Thoát, rồi mở lại.");
        false
    }
}

pub(crate) unsafe fn register_window_class(
    instance: HINSTANCE,
    name: &str,
    style: u32,
    procedure: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    cursor: HCURSOR,
    icon: HICON,
) {
    unsafe {
        let name = wide(name);
        let class = WNDCLASSW {
            style,
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: name.as_ptr(),
            hCursor: cursor,
            hIcon: icon,
            ..zeroed()
        };
        RegisterClassW(&class);
    }
}

// ---------- Giao diện sáng / tối của Windows ----------

pub(crate) fn system_dark_mode() -> bool {
    let mut value: u32 = 1;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(PERSONALIZE_KEY).as_ptr(),
            wide("AppsUseLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    status == ERROR_SUCCESS && value == 0
}

unsafe fn apply_window_theme(window: HWND, dark: bool, accent: Rgb) {
    let use_dark: i32 = if dark { 1 } else { 0 };
    unsafe {
        // 20: DWMWA_USE_IMMUTABLE_DARK_MODE (Windows 10 20H1+ / 11); 19: bản cũ hơn.
        let hr = DwmSetWindowAttribute(window, 20, (&use_dark as *const i32).cast(), size_of::<i32>() as u32);
        if hr != 0 {
            DwmSetWindowAttribute(window, 19, (&use_dark as *const i32).cast(), size_of::<i32>() as u32);
        }
        // 35: DWMWA_CAPTION_COLOR (Windows 11) — đồng bộ màu thanh tiêu đề với nền cửa sổ.
        let bg = panel::window_bg(dark, accent);
        let caption_color: u32 = bg.0 as u32 | (bg.1 as u32) << 8 | (bg.2 as u32) << 16;
        DwmSetWindowAttribute(window, 35, (&caption_color as *const u32).cast(), size_of::<u32>() as u32);
    }
}

// ---------- Biểu tượng khay ----------

pub(crate) unsafe fn make_icon(accent: Rgb) -> HICON {
    let mut p = Pixmap::new(32, 32).expect("icon");
    let squircle = render::rounded(Area { left: 1.0, top: 1.0, right: 31.0, bottom: 31.0 }, 8.0);
    fill(&mut p, squircle, color_rgb(accent, 255));
    let white = color(255, 255, 255, 255);
    for (x, y, dx, dy) in [(8.0, 8.0, 1.0, 1.0), (24.0, 8.0, -1.0, 1.0), (8.0, 24.0, 1.0, -1.0), (24.0, 24.0, -1.0, -1.0)] {
        fill_area(&mut p, Area::from_points(Point { x, y }, Point { x: x + 6.0 * dx, y: y + 2.2 * dy }), white);
        fill_area(&mut p, Area::from_points(Point { x, y }, Point { x: x + 2.2 * dx, y: y + 6.0 * dy }), white);
    }
    fill(&mut p, circle(Point { x: 16.0, y: 16.0 }, 2.2), white);
    let mask = [0u8; 128];
    unsafe { CreateIcon(GetModuleHandleW(null()), 32, 32, 1, 32, mask.as_ptr(), p.data().as_ptr()) }
}

fn update_tray_icon() {
    let accent = settings().accent;
    let new_tray = unsafe { make_icon(accent) };
    let old_tray = with_app(|a| {
        let mut data = unsafe { tray_data(a.main) };
        data.uFlags = NIF_ICON;
        data.hIcon = new_tray;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
        a.tray_icon.replace(new_tray)
    })
    .unwrap_or(null_mut());
    if !old_tray.is_null() {
        unsafe { DestroyIcon(old_tray) };
    }
    let window_and_old = with_preferences(|p| {
        let new_icon = unsafe { make_icon(accent) };
        let old = std::mem::replace(&mut p.icon, new_icon);
        (p.window, new_icon, old)
    });
    if let Some((window, new_icon, old_icon)) = window_and_old {
        unsafe {
            SendMessageW(window, WM_SETICON, ICON_SMALL as usize, new_icon as isize);
            SendMessageW(window, WM_SETICON, ICON_BIG as usize, new_icon as isize);
            if !old_icon.is_null() {
                DestroyIcon(old_icon);
            }
        }
    }
}

pub(crate) fn copy_into(target: &mut [u16], text: &str) {
    let mut units: Vec<u16> = text.encode_utf16().take(target.len() - 1).collect();
    units.push(0);
    target[..units.len()].copy_from_slice(&units);
}

unsafe fn tray_data(main: HWND) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = unsafe { zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = main;
    data.uID = 1;
    data
}

/// `hotkeys` có giá trị thì hiện thông báo "đang chạy".
fn add_tray_icon(hotkeys: Option<String>) {
    let Some(main) = with_app(|a| a.main) else { return };
    unsafe {
        let icon = make_icon(settings().accent);
        let mut data = tray_data(main);
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        data.uCallbackMessage = MESSAGE_TRAY;
        data.hIcon = icon;
        copy_into(&mut data.szTip, "Chụp Nhanh: bấm để mở cài đặt, chuột phải để chụp");
        if let Some(hotkeys) = hotkeys {
            data.uFlags |= NIF_INFO;
            let how = if hotkeys.is_empty() {
                "Bấm biểu tượng để mở cài đặt và đặt phím tắt chụp.".to_string()
            } else {
                format!("Bấm {hotkeys} để chụp · Bấm biểu tượng để mở cài đặt.")
            };
            copy_into(&mut data.szInfoTitle, "Chụp Nhanh đang chạy");
            copy_into(&mut data.szInfo, &how);
        }
        Shell_NotifyIconW(NIM_ADD, &data);
        let old = with_app(|a| a.tray_icon.replace(icon)).unwrap_or(null_mut());
        if !old.is_null() {
            DestroyIcon(old);
        }
    }
}

pub(crate) fn reveal_in_explorer(path: &Path) {
    let args = format!("/select,\"{}\"", path.display());
    unsafe {
        ShellExecuteW(null_mut(), wide("open").as_ptr(), wide("explorer.exe").as_ptr(), wide(&args).as_ptr(), null(), SW_SHOWNORMAL);
    }
}

unsafe fn show_tray_menu(main: HWND) {
    unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING, COMMAND_CAPTURE, wide("Chụp màn hình").as_ptr());
        AppendMenuW(menu, MF_STRING, COMMAND_DELAYED, wide("Chụp sau 3 giây").as_ptr());
        let pins = pin::count();
        if pins > 0 {
            AppendMenuW(menu, MF_STRING, COMMAND_CLOSE_PINS, wide(&format!("Đóng tất cả ảnh ghim ({pins})")).as_ptr());
        }
        AppendMenuW(menu, MF_STRING, COMMAND_SETTINGS, wide("Cài đặt…").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, COMMAND_EXIT, wide("Thoát").as_ptr());
        SetMenuDefaultItem(menu, COMMAND_SETTINGS as u32, 0);
        let mut at: POINT = zeroed();
        GetCursorPos(&mut at);
        SetForegroundWindow(main);
        TrackPopupMenu(menu, TPM_RIGHTBUTTON, at.x, at.y, 0, main, null());
        PostMessageW(main, WM_NULL, 0, 0);
        DestroyMenu(menu);
    }
}

fn route_capture_hotkey() {
    if scroll_win::is_active() {
        scroll_win::finish_and_copy();
    } else if recorder::is_active() {
        recorder::stop();
    } else {
        capture::start_capture();
    }
}

unsafe extern "system" fn main_procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_HOTKEY if wparam as i32 == HOTKEY_PAUSE_ID => recorder::toggle_pause(),
            WM_HOTKEY | MESSAGE_CAPTURE => route_capture_hotkey(),
            WM_POWERBROADCAST if wparam == PBT_APMSUSPEND_CODE => {
                if recorder::is_active() {
                    recorder::stop();
                }
            }
            MESSAGE_CLIPBOARD_READY => {
                let (seq, ok) = clipboard_channel()
                    .last_result
                    .lock()
                    .map(|r| *r)
                    .unwrap_or((0, true));
                if seq == CLIPBOARD_GEN.load(Ordering::Acquire) && !ok {
                    capture::on_clipboard_failed();
                }
            }
            MESSAGE_SETTINGS => open_settings(),
            MESSAGE_UPDATE => handle_update_message(window),
            WM_TIMER if wparam == TIMER_CAPTURE => {
                KillTimer(window, TIMER_CAPTURE);
                route_capture_hotkey();
            }
            MESSAGE_TRAY => match lparam as u32 {
                // Bấm chuột trái vào biểu tượng khay/taskbar để mở bảng cài đặt.
                WM_LBUTTONUP => {
                    if capture::is_active() {
                        capture::end_session();
                    }
                    open_settings();
                }
                WM_RBUTTONUP => show_tray_menu(window),
                _ => {}
            },
            WM_COMMAND => match wparam & 0xFFFF {
                COMMAND_CAPTURE => {
                    SetTimer(window, TIMER_CAPTURE, 250, None);
                }
                COMMAND_DELAYED => {
                    SetTimer(window, TIMER_CAPTURE, 3000, None);
                }
                COMMAND_CLOSE_PINS => pin::close_all(),
                COMMAND_SETTINGS => open_settings(),
                COMMAND_EXIT => {
                    HOOK_RECORD_WINDOW.set(null_mut());
                    register_pause_hotkey(false);
                    set_hotkeys(false);
                    uninstall_keyboard_hook();
                    scroll_win::cancel();
                    if recorder::is_active() {
                        recorder::stop();
                    }
                    toast_win::close();
                    pin::close_all();
                    capture::end_session();
                    if let Some(pref_win) = with_preferences(|p| p.window) {
                        DestroyWindow(pref_win);
                    }
                    let data = tray_data(window);
                    Shell_NotifyIconW(NIM_DELETE, &data);
                    let old = with_app(|a| a.tray_icon.replace(null_mut())).unwrap_or(null_mut());
                    if !old.is_null() {
                        DestroyIcon(old);
                    }
                    DestroyWindow(window);
                    PostQuitMessage(0);
                }
                _ => {}
            },
            _ => {
                if with_app(|a| a.taskbar_created == message && !a.one_shot) == Some(true) {
                    add_tray_icon(None);
                }
                return DefWindowProcW(window, message, wparam, lparam);
            }
        }
        0
    }
}

// ---------- Tên file và lưu nhanh ----------

pub(crate) fn local_time() -> SYSTEMTIME {
    unsafe {
        let mut now = zeroed();
        GetLocalTime(&mut now);
        now
    }
}

fn file_name() -> String {
    let now = local_time();
    library::media_filename(MediaKind::Image, now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond)
}

/// Ghi vào thư mục con theo tháng trong thư mục lưu nhanh, không đè file trùng tên.
pub(crate) fn save_to_folder(folder: &str, image: &Pixmap) -> Result<PathBuf, String> {
    let bytes = encode_png(image)?;
    let now = local_time();
    let folder = PathBuf::from(folder).join(library::month_folder(now.wYear, now.wMonth));
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let name = library::media_filename(MediaKind::Image, now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond);
    let mut path = folder.join(&name);
    let mut number = 2;
    while path.exists() {
        path = folder.join(name.replace(".png", &format!("_{number}.png")));
        number += 1;
    }
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(path)
}

pub(crate) fn save_png_bytes(path: &Path, image: &Pixmap) -> Result<(), String> {
    let bytes = encode_png(image)?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

pub(crate) fn unique_video_path() -> Result<PathBuf, String> {
    let now = local_time();
    let month = library::month_folder(now.wYear, now.wMonth);
    let base = {
        let configured = settings().save_folder;
        if !configured.is_empty() {
            PathBuf::from(configured)
        } else if is_portable_mode() {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("Captures")))
                .unwrap_or_else(|| PathBuf::from("."))
        } else if let Some(profile) = std::env::var_os("USERPROFILE") {
            PathBuf::from(profile).join("Videos").join("ChupNhanh")
        } else {
            PathBuf::from(".")
        }
    };
    let folder = base.join(month);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let name = library::media_filename(MediaKind::Video, now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond);
    let mut path = folder.join(&name);
    let mut number = 2;
    while path.exists() {
        path = folder.join(name.replace(".mp4", &format!("_{number}.mp4")));
        number += 1;
    }
    Ok(path)
}

// ---------- Cửa sổ cài đặt ----------

const SETTINGS_STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;

unsafe fn settings_scale(dpi: u32, work: RECT) -> f32 {
    let mut frame = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { AdjustWindowRectExForDpi(&mut frame, SETTINGS_STYLE, 0, 0, dpi) };
    let room_w = (work.right - work.left - (frame.right - frame.left)) as f32;
    let room_h = (work.bottom - work.top - (frame.bottom - frame.top)) as f32;
    (dpi as f32 / 96.0).min(room_w / panel::WIDTH).min(room_h / panel::HEIGHT).max(0.5)
}

unsafe fn settings_size(dpi: u32, scale: f32) -> (i32, i32, i32, i32) {
    let width = (panel::WIDTH * scale).round() as i32;
    let height = (panel::HEIGHT * scale).round() as i32;
    let mut r = RECT { left: 0, top: 0, right: width, bottom: height };
    unsafe { AdjustWindowRectExForDpi(&mut r, SETTINGS_STYLE, 0, 0, dpi) };
    (width, height, r.right - r.left, r.bottom - r.top)
}

// ---------- Tự động cập nhật (WinHTTP) ----------

struct WinHttpHandle(*mut core::ffi::c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn open_winhttp_session() -> Result<WinHttpHandle, String> {
    let agent = wide(&format!("ChupNhanh/{CURRENT_VERSION}"));
    let mut handle = unsafe { WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0) };
    if handle.is_null() {
        handle = unsafe { WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, null(), null(), 0) };
    }
    if handle.is_null() {
        return Err("Không khởi tạo được kết nối WinHTTP.".into());
    }
    unsafe {
        WinHttpSetTimeouts(handle, 10_000, 10_000, 15_000, 30_000);
        let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
        WinHttpSetOption(handle, WINHTTP_OPTION_REDIRECT_POLICY, (&policy as *const u32).cast(), size_of::<u32>() as u32);
    }
    Ok(WinHttpHandle(handle))
}

fn winhttp_get(
    url: &str,
    accept_header: Option<&str>,
    max_bytes: u64,
    mut on_chunk: impl FnMut(&[u8], u64, Option<u64>) -> Result<(), String>,
) -> Result<u32, String> {
    let (host, port, path) = update::split_https_url(url).ok_or_else(|| "Đường dẫn cập nhật không hợp lệ.".to_string())?;
    let session = open_winhttp_session()?;
    let host_w = wide(&host);
    let connect = unsafe { WinHttpConnect(session.0, host_w.as_ptr(), port, 0) };
    if connect.is_null() {
        let err = unsafe { GetLastError() };
        return Err(format!("Không kết nối được GitHub (mã {err})."));
    }
    let connect = WinHttpHandle(connect);

    let verb = wide("GET");
    let path_w = wide(&path);
    let request = unsafe { WinHttpOpenRequest(connect.0, verb.as_ptr(), path_w.as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE) };
    if request.is_null() {
        let err = unsafe { GetLastError() };
        return Err(format!("Không tạo được yêu cầu HTTPS (mã {err})."));
    }
    let request = WinHttpHandle(request);

    let header_w = accept_header.map(|h| wide(&format!("Accept: {h}\r\n")));
    let (hdr_ptr, hdr_len) = match &header_w {
        Some(h) => (h.as_ptr(), (h.len() - 1) as u32),
        None => (null(), 0),
    };
    if unsafe { WinHttpSendRequest(request.0, hdr_ptr, hdr_len, null(), 0, 0, 0) } == 0 {
        let err = unsafe { GetLastError() };
        return Err(format!("Không gửi được yêu cầu (mã {err})."));
    }
    if unsafe { WinHttpReceiveResponse(request.0, null_mut()) } == 0 {
        let err = unsafe { GetLastError() };
        return Err(format!("Không nhận được phản hồi từ GitHub (mã {err})."));
    }

    let mut status: u32 = 0;
    let mut status_len = size_of::<u32>() as u32;
    if unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut status_len,
            null_mut(),
        )
    } == 0
    {
        let err = unsafe { GetLastError() };
        return Err(format!("Không đọc được mã trạng thái HTTP (mã {err})."));
    }
    if status != 200 {
        return Ok(status);
    }

    let mut content_len: u64 = 0;
    let mut cl_len = size_of::<u64>() as u32;
    let cl_ok = unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER64,
            null(),
            (&mut content_len as *mut u64).cast(),
            &mut cl_len,
            null_mut(),
        )
    };
    let total = (cl_ok != 0 && content_len > 0).then_some(content_len);

    let mut buf = vec![0u8; 65_536];
    let mut downloaded: u64 = 0;
    loop {
        let mut available: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(request.0, &mut available) } == 0 {
            let err = unsafe { GetLastError() };
            return Err(format!("Lỗi khi đọc dữ liệu tải về (mã {err})."));
        }
        if available == 0 {
            break;
        }
        let to_read = available.min(buf.len() as u32);
        let mut read: u32 = 0;
        if unsafe { WinHttpReadData(request.0, buf.as_mut_ptr().cast(), to_read, &mut read) } == 0 {
            let err = unsafe { GetLastError() };
            return Err(format!("Mất kết nối khi đang tải (mã {err})."));
        }
        if read == 0 {
            break;
        }
        downloaded = downloaded.saturating_add(read as u64);
        if downloaded > max_bytes {
            return Err("File tải về vượt quá giới hạn cho phép.".into());
        }
        on_chunk(&buf[..read as usize], downloaded, total)?;
    }
    Ok(200)
}

fn post_update(main_addr: usize) {
    unsafe { PostMessageW(main_addr as HWND, MESSAGE_UPDATE, 0, 0) };
}

fn set_update_state(state: UpdateState) {
    if let Ok(mut shared) = update_shared().lock() {
        shared.state = state;
    }
}

fn finish_update_error(msg: String, main_addr: usize) {
    if let Ok(mut shared) = update_shared().lock() {
        shared.state = UpdateState::Error(msg);
        shared.busy = false;
    }
    post_update(main_addr);
}

fn start_update_check() {
    let Some(main_addr) = with_app(|a| a.main as usize) else { return };
    {
        let Ok(mut shared) = update_shared().lock() else { return };
        if shared.busy {
            return;
        }
        shared.busy = true;
        shared.available = None;
        shared.state = UpdateState::Checking;
    }
    let repo = settings().update_repo;
    std::thread::spawn(move || {
        let Some(api_url) = update::latest_release_api_url(&repo) else {
            finish_update_error("Cấu hình update_repo không hợp lệ.".into(), main_addr);
            return;
        };
        let mut body = Vec::new();
        let status = match winhttp_get(&api_url, Some("application/vnd.github+json"), 1024 * 1024, |chunk, _, _| {
            body.extend_from_slice(chunk);
            Ok(())
        }) {
            Ok(code) => code,
            Err(e) => {
                finish_update_error(e, main_addr);
                return;
            }
        };
        match status {
            200 => {}
            404 => {
                finish_update_error("Chưa có bản phát hành nào trên GitHub.".into(), main_addr);
                return;
            }
            403 => {
                finish_update_error("GitHub tạm giới hạn yêu cầu, thử lại sau.".into(), main_addr);
                return;
            }
            code => {
                finish_update_error(format!("GitHub trả về mã lỗi HTTP {code}."), main_addr);
                return;
            }
        }
        let Ok(text) = String::from_utf8(body) else {
            finish_update_error("Dữ liệu phản hồi từ GitHub không hợp lệ.".into(), main_addr);
            return;
        };
        match update::parse_github_release(&text) {
            Some(mut info) => {
                if info.html_url.is_empty() {
                    info.html_url = update::release_page_url(&repo);
                }
                if let Ok(mut shared) = update_shared().lock() {
                    if update::is_newer(&info.version, CURRENT_VERSION) {
                        shared.available = Some(info.clone());
                        shared.state = UpdateState::Available(info);
                    } else {
                        shared.state = UpdateState::UpToDate;
                    }
                    shared.busy = false;
                }
                post_update(main_addr);
            }
            None => finish_update_error("Không tìm thấy file .exe trong bản phát hành mới.".into(), main_addr),
        }
    });
}

fn start_update_install() {
    let Some(main_addr) = with_app(|a| a.main as usize) else { return };
    let info = {
        let Ok(mut shared) = update_shared().lock() else { return };
        if shared.busy {
            return;
        }
        let Some(info) = shared.available.clone() else {
            shared.state = UpdateState::Idle;
            return;
        };
        shared.busy = true;
        shared.state = UpdateState::Downloading { version: info.version.clone(), percent: 0 };
        info
    };
    std::thread::spawn(move || {
        if !update::validate_download_url(&info.download_url) {
            finish_update_error("Nguồn tải không hợp lệ, đã huỷ cập nhật.".into(), main_addr);
            return;
        }
        let Ok(current_exe) = std::env::current_exe() else {
            finish_update_error("Không xác định được đường dẫn file exe hiện tại.".into(), main_addr);
            return;
        };
        let new_exe = exe_with_suffix(&current_exe, ".new");
        let old_exe = exe_with_suffix(&current_exe, ".old");

        let mut file = match std::fs::File::create(&new_exe) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                if let Ok(mut shared) = update_shared().lock() {
                    shared.open_url = Some(info.html_url.clone());
                    shared.state = UpdateState::Error("Không có quyền ghi — đã mở trang tải.".into());
                    shared.busy = false;
                }
                post_update(main_addr);
                return;
            }
            Err(e) => {
                finish_update_error(format!("Không tạo được file tạm ({e})."), main_addr);
                return;
            }
        };

        let mut last_percent: u8 = 0;
        let version = info.version.clone();
        let download = winhttp_get(&info.download_url, None, update::MAX_DOWNLOAD_BYTES, |chunk, downloaded, total| {
            file.write_all(chunk).map_err(|e| format!("Lỗi ghi file tạm ({e})."))?;
            let next = match total {
                Some(total) if total > 0 => (downloaded.saturating_mul(100) / total).min(99) as u8,
                _ => (downloaded / (1024 * 64)).min(95) as u8,
            };
            if next != last_percent {
                last_percent = next;
                set_update_state(UpdateState::Downloading { version: version.clone(), percent: next });
                post_update(main_addr);
            }
            Ok(())
        });

        match download {
            Ok(200) => {}
            Ok(code) => {
                drop(file);
                let _ = std::fs::remove_file(&new_exe);
                finish_update_error(format!("Tải thất bại (HTTP {code})."), main_addr);
                return;
            }
            Err(e) => {
                drop(file);
                let _ = std::fs::remove_file(&new_exe);
                finish_update_error(e, main_addr);
                return;
            }
        }
        if let Err(e) = file.flush() {
            drop(file);
            let _ = std::fs::remove_file(&new_exe);
            finish_update_error(format!("Không ghi xong file tạm ({e})."), main_addr);
            return;
        }
        drop(file);

        let Ok(bytes) = std::fs::read(&new_exe) else {
            let _ = std::fs::remove_file(&new_exe);
            finish_update_error("Không đọc lại được file vừa tải.".into(), main_addr);
            return;
        };
        if !update::is_valid_pe(&bytes) {
            let _ = std::fs::remove_file(&new_exe);
            finish_update_error("File tải về không hợp lệ, đã huỷ cập nhật.".into(), main_addr);
            return;
        }
        drop(bytes);

        set_update_state(UpdateState::Installing { version: info.version.clone() });
        post_update(main_addr);

        let _ = std::fs::remove_file(&old_exe);
        if let Err(e) = std::fs::rename(&current_exe, &old_exe) {
            let _ = std::fs::remove_file(&new_exe);
            finish_update_error(format!("Không đổi tên được bản cũ ({e})."), main_addr);
            return;
        }
        if let Err(e) = std::fs::rename(&new_exe, &current_exe) {
            let _ = std::fs::rename(&old_exe, &current_exe);
            let _ = std::fs::remove_file(&new_exe);
            finish_update_error(format!("Không đặt được bản mới ({e})."), main_addr);
            return;
        }
        if let Ok(mut shared) = update_shared().lock() {
            shared.restart_exe = Some(current_exe);
            shared.busy = false;
        }
        post_update(main_addr);
    });
}

fn handle_update_message(main: HWND) {
    let (state, open_url, restart_exe) = {
        let Ok(mut shared) = update_shared().lock() else { return };
        (shared.state.clone(), shared.open_url.take(), shared.restart_exe.take())
    };
    if let Some(url) = open_url {
        unsafe {
            ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(&url).as_ptr(), null(), null(), SW_SHOWNORMAL);
        }
    }
    if let Some(win) = with_preferences(|p| {
        p.panel.update = state;
        p.window
    }) {
        redraw(win);
    }
    if let Some(exe) = restart_exe {
        match std::process::Command::new(&exe).args(["--settings", "--updated"]).spawn() {
            Ok(_) => unsafe {
                PostMessageW(main, WM_COMMAND, COMMAND_EXIT, 0);
            },
            Err(e) => {
                let err_state = UpdateState::Error(format!("Đã cập nhật, hãy mở lại ứng dụng ({e})."));
                set_update_state(err_state.clone());
                if let Some(win) = with_preferences(|p| {
                    p.panel.update = err_state;
                    p.window
                }) {
                    redraw(win);
                }
            }
        }
    }
}

fn open_settings() {
    if let Some(window) = with_preferences(|p| p.window) {
        unsafe {
            ShowWindow(window, SW_RESTORE);
            SetForegroundWindow(window);
        }
        return;
    }
    unsafe {
        let mut cursor: POINT = zeroed();
        GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut unused) = (96u32, 96u32);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused);

        let work = info.rcWork;
        let scale = settings_scale(dpi, work);
        let (width, height, outer_width, outer_height) = settings_size(dpi, scale);
        let x = (work.left + work.right - outer_width) / 2;
        let y = ((work.top + work.bottom - outer_height) / 2).max(work.top);
        let Some(frame) = Pixmap::new(width as u32, height as u32) else { return };
        let window = CreateWindowExW(
            0,
            wide(SETTINGS_CLASS).as_ptr(),
            wide("Cài đặt Chụp Nhanh").as_ptr(),
            SETTINGS_STYLE,
            x,
            y,
            outer_width,
            outer_height,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if window.is_null() {
            message_box(null_mut(), "Không mở được cửa sổ cài đặt.");
            return;
        }
        let sys_dark = system_dark_mode();
        let icon = make_icon(settings().accent);
        let mut panel = Panel::with_system_dark(autostart_enabled(), sys_dark);
        if let Ok(shared) = update_shared().lock() {
            panel.update = shared.state.clone();
        }
        let state = SettingsWindow {
            window,
            panel,
            frame,
            scale,
            icon,
        };
        PREFERENCES.with(|p| *p.borrow_mut() = Some(state));
        SendMessageW(window, WM_SETICON, ICON_SMALL as usize, icon as isize);
        SendMessageW(window, WM_SETICON, ICON_BIG as usize, icon as isize);
        apply_window_theme(window, settings().theme.is_dark(sys_dark), settings().accent);
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
    }
}

/// Đang ghi phím thì tạm gỡ phím tắt toàn hệ thống; riêng ghi phím chụp sẽ bật hook để bắt cả Win+Shift+S.
fn sync_hotkeys() {
    let state = with_preferences(|p| (p.window, p.panel.recording));
    match state {
        Some((window, Some(Slot::Capture(_)))) => {
            HOOK_RECORD_WINDOW.set(window);
            set_hotkeys(false);
        }
        Some((_, Some(_))) => {
            HOOK_RECORD_WINDOW.set(null_mut());
            set_hotkeys(false);
        }
        _ => {
            HOOK_RECORD_WINDOW.set(null_mut());
            set_hotkeys(true);
        }
    }
}

/// Đọc lại ảnh/video đã lưu khi đang ở tab "Lưu ảnh".
fn refresh_library() {
    let folder = settings().save_folder;
    with_preferences(|p| {
        if p.panel.tab == Tab::Library {
            p.panel.refresh_library(&folder);
        }
    });
}

/// Đọc lại và vẽ lại tab "Lưu ảnh" nếu cửa sổ cài đặt đang mở (khi vừa lưu ảnh/video mới).
pub(crate) fn refresh_library_if_open() {
    let folder = settings().save_folder;
    let redraw_win = with_preferences(|p| {
        if p.panel.tab == Tab::Library {
            p.panel.refresh_library(&folder);
            Some(p.window)
        } else {
            None
        }
    })
    .flatten();
    if let Some(win) = redraw_win {
        redraw(win);
    }
}

pub(crate) unsafe fn shell_open(owner: HWND, path: &str) {
    unsafe {
        let result = ShellExecuteW(owner, wide("open").as_ptr(), wide(path).as_ptr(), null(), null(), SW_SHOWNORMAL);
        if result as usize <= 32 {
            message_box(owner, &format!("Không mở được: {path}"));
        }
    }
}

/// Chuột phải lên ảnh thu nhỏ: chép ảnh gốc vào clipboard; với video MP4 thì mở thư mục chứa file.
fn settings_right_click_media(window: HWND, at: Point) {
    let item = with_preferences(|p| {
        let point = Point { x: at.x / p.scale, y: at.y / p.scale };
        SETTINGS.with(|s| p.panel.media_at(&s.borrow(), point))
    })
    .flatten();
    let Some((path, kind)) = item else { return };
    if kind == MediaKind::Video {
        reveal_in_explorer(&path);
        return;
    }
    let owner = with_app(|a| a.main).unwrap_or(window);
    let copied = library::load(&path).is_some_and(|image| unsafe { copy_to_clipboard(owner, &image) });
    let message = if copied { "Đã chép ảnh vào clipboard." } else { "Không chép được ảnh này." };
    with_preferences(|p| p.panel.message = message.into());
    redraw(window);
}

fn settings_changed(window: HWND) {
    if let Err(e) = save_settings() {
        with_preferences(|p| p.panel.message = format!("Không lưu được cấu hình: {e}"));
    }
    let sys_dark = system_dark_mode();
    let s = settings();
    let dark = s.theme.is_dark(sys_dark);
    with_preferences(|p| p.panel.system_dark = sys_dark);
    unsafe { apply_window_theme(window, dark, s.accent) };
    update_tray_icon();
    refresh_library();
    redraw(window);
}

fn settings_click(window: HWND, at: Point) {
    // Gỡ phím tắt cũ trước khi cấu hình đổi.
    HOOK_RECORD_WINDOW.set(null_mut());
    set_hotkeys(false);
    let request = with_preferences(|p| {
        SETTINGS.with(|s| {
            let mut s = s.borrow_mut();
            let point = Point { x: at.x / p.scale, y: at.y / p.scale };
            let hit = p.panel.hit_at(&s, point);
            p.panel.click(hit, &mut s)
        })
    });
    match request.unwrap_or(Request::None) {
        Request::None => {
            refresh_library();
            redraw(window);
        }
        Request::OpenFolder => {
            let s = settings();
            let target = with_preferences(|p| p.panel.active_library_folder(&s))
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| PathBuf::from(&s.save_folder));
            unsafe { shell_open(window, &target.to_string_lossy()) };
        }
        Request::OpenImage(path) => unsafe { shell_open(window, &path.to_string_lossy()) },
        Request::Changed => settings_changed(window),
        Request::PickColor(target) => {
            if let Some(c) = unsafe { choose_color(window, target) } {
                SETTINGS.with(|s| Panel::set_color(&mut s.borrow_mut(), target, c));
                settings_changed(window);
            }
        }
        Request::ChooseFolder => {
            if let Some(folder) = unsafe { choose_folder(window) } {
                SETTINGS.with(|s| s.borrow_mut().save_folder = folder);
                settings_changed(window);
            }
        }
        Request::ToggleAutostart => {
            let wanted = !autostart_enabled();
            let ok = unsafe { set_autostart(wanted) };
            with_preferences(|p| {
                p.panel.autostart = autostart_enabled();
                if !ok {
                    p.panel.message = "Windows không cho đổi mục khởi động.".into();
                }
            });
            redraw(window);
        }
        Request::CheckUpdate => {
            redraw(window);
            start_update_check();
        }
        Request::InstallUpdate => {
            redraw(window);
            start_update_install();
        }
        Request::CaptureNow => unsafe {
            DestroyWindow(window);
            if let Some(main) = with_app(|a| a.main) {
                SetTimer(main, TIMER_CAPTURE, 180, None);
            }
        },
        Request::Close => unsafe {
            DestroyWindow(window);
        },
    }
    sync_hotkeys();
}

fn settings_key(window: HWND, hotkey: Hotkey) -> bool {
    let recording = with_preferences(|p| p.panel.recording.is_some()) == Some(true);
    if !recording {
        if hotkey.key == VK_ESCAPE {
            unsafe { DestroyWindow(window) };
            return true;
        }
        return false;
    }
    let request = with_preferences(|p| SETTINGS.with(|s| p.panel.record(hotkey, &mut s.borrow_mut(), capture_support)));
    if request == Some(Request::Changed) {
        settings_changed(window);
    } else {
        redraw(window);
    }
    sync_hotkeys();
    true
}

unsafe extern "system" fn settings_procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                let mut paint_struct: PAINTSTRUCT = zeroed();
                let dc = BeginPaint(window, &mut paint_struct);
                ensure_text_font(settings().font);
                with_preferences(|p| {
                    with_app(|app| {
                        SETTINGS.with(|s| {
                            p.panel.render(&mut p.frame, &s.borrow(), &app.fonts.borrow(), p.scale);
                        });
                    });
                    blit(dc, &p.frame);
                });
                EndPaint(window, &paint_struct);
            }
            WM_ERASEBKGND => return 1,
            WM_MOUSEMOVE => {
                let at = point_from(lparam);
                let changed = with_preferences(|p| {
                    let point = Point { x: at.x / p.scale, y: at.y / p.scale };
                    if p.panel.dragging.is_some() {
                        return SETTINGS.with(|s| p.panel.drag_to(&mut s.borrow_mut(), point));
                    }
                    let hover = SETTINGS.with(|s| p.panel.hit_at(&s.borrow(), point));
                    std::mem::replace(&mut p.panel.hover, hover) != hover
                });
                if changed == Some(true) {
                    redraw(window);
                }
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: window,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut track);
            }
            MESSAGE_MOUSE_LEFT => {
                with_preferences(|p| {
                    p.panel.hover = None;
                    p.panel.pressed = None;
                });
                redraw(window);
            }
            MESSAGE_RECORD_HOTKEY => {
                settings_key(window, Hotkey::new(wparam as u8, lparam as u16));
            }
            WM_SETCURSOR if (lparam & 0xFFFF) as u32 == HTCLIENT => {
                let hand = with_preferences(|p| p.panel.hover.is_some()) == Some(true);
                SetCursor(LoadCursorW(null_mut(), if hand { IDC_HAND } else { IDC_ARROW }));
                return 1;
            }
            WM_LBUTTONDOWN => {
                let at = point_from(lparam);
                SetCapture(window);
                let changed = with_preferences(|p| {
                    let point = Point { x: at.x / p.scale, y: at.y / p.scale };
                    if SETTINGS.with(|s| p.panel.press(&mut s.borrow_mut(), point)) {
                        return true;
                    }
                    let hit = SETTINGS.with(|s| p.panel.hit_at(&s.borrow(), point));
                    std::mem::replace(&mut p.panel.pressed, hit) != hit
                });
                if changed == Some(true) {
                    redraw(window);
                }
            }
            WM_LBUTTONUP => {
                let dragged = with_preferences(|p| {
                    p.panel.pressed = None;
                    p.panel.release()
                });
                ReleaseCapture();
                if dragged == Some(true) {
                    settings_changed(window);
                } else {
                    settings_click(window, point_from(lparam));
                }
            }
            WM_RBUTTONUP => settings_right_click_media(window, point_from(lparam)),
            WM_ACTIVATE if (wparam & 0xFFFF) != 0 => {
                refresh_library();
                redraw(window);
                return DefWindowProcW(window, message, wparam, lparam);
            }
            WM_CAPTURECHANGED => {
                if with_preferences(|p| p.panel.release()) == Some(true) {
                    settings_changed(window);
                }
                let changed = with_preferences(|p| p.panel.pressed.take().is_some());
                if changed == Some(true) {
                    redraw(window);
                }
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) & 0xFFFF) as u16 as i16 as i32;
                let changed = with_preferences(|p| SETTINGS.with(|s| p.panel.wheel(&mut s.borrow_mut(), delta)));
                if changed == Some(true) {
                    settings_changed(window);
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if !settings_key(window, current_hotkey(wparam, lparam)) {
                    return DefWindowProcW(window, message, wparam, lparam);
                }
            }
            WM_KEYUP | WM_SYSKEYUP if wparam as u16 == VK_PRINT_SCREEN => {
                settings_key(window, current_hotkey(wparam, lparam));
            }
            WM_KILLFOCUS => {
                let was_recording = with_preferences(|p| p.panel.recording.take().is_some());
                if was_recording == Some(true) {
                    sync_hotkeys();
                    redraw(window);
                }
            }
            WM_SETTINGCHANGE => {
                let sys_dark = system_dark_mode();
                with_preferences(|p| p.panel.system_dark = sys_dark);
                let s = settings();
                apply_window_theme(window, s.theme.is_dark(sys_dark), s.accent);
                redraw(window);
            }
            WM_DPICHANGED => {
                let dpi = (wparam & 0xFFFF) as u32;
                let suggested = *(lparam as *const RECT);
                let mut info: MONITORINFO = zeroed();
                info.cbSize = size_of::<MONITORINFO>() as u32;
                GetMonitorInfoW(MonitorFromRect(&suggested, MONITOR_DEFAULTTONEAREST), &mut info);
                let scale = settings_scale(dpi, info.rcWork);
                let (width, height, outer_width, outer_height) = settings_size(dpi, scale);
                with_preferences(|p| {
                    if let Some(frame) = Pixmap::new(width as u32, height as u32) {
                        p.frame = frame;
                        p.scale = scale;
                    }
                });
                SetWindowPos(window, null_mut(), suggested.left, suggested.top, outer_width, outer_height, SWP_NOZORDER | SWP_NOACTIVATE);
                redraw(window);
            }
            WM_DESTROY => {
                let old = PREFERENCES.with(|p| p.borrow_mut().take());
                if let Some(old) = old
                    && !old.icon.is_null()
                {
                    DestroyIcon(old.icon);
                }
                sync_hotkeys();
            }
            _ => return DefWindowProcW(window, message, wparam, lparam),
        }
        0
    }
}

unsafe fn choose_color(owner: HWND, target: ColorTarget) -> Option<Rgb> {
    thread_local! {
        static CUSTOM: RefCell<[COLORREF; 16]> = const { RefCell::new([0x00FF_FFFF; 16]) };
    }
    let current = Panel::color_of(&settings(), target);
    let pack = |c: Rgb| c.0 as u32 | (c.1 as u32) << 8 | (c.2 as u32) << 16;
    CUSTOM.with(|custom| unsafe {
        let mut custom = custom.borrow_mut();
        let mut dialog: CHOOSECOLORW = zeroed();
        dialog.lStructSize = size_of::<CHOOSECOLORW>() as u32;
        dialog.hwndOwner = owner;
        dialog.rgbResult = pack(current);
        dialog.lpCustColors = custom.as_mut_ptr();
        dialog.Flags = CC_FULLOPEN | CC_RGBINIT;
        if ChooseColorW(&mut dialog) == 0 {
            return None;
        }
        let v = dialog.rgbResult;
        Some((v as u8, (v >> 8) as u8, (v >> 16) as u8))
    })
}

unsafe fn choose_folder(owner: HWND) -> Option<String> {
    unsafe {
        let title = wide("Chọn thư mục lưu nhanh");
        let mut info: BROWSEINFOW = zeroed();
        info.hwndOwner = owner;
        info.lpszTitle = title.as_ptr();
        info.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
        let item = SHBrowseForFolderW(&info);
        if item.is_null() {
            return None;
        }
        let mut path = [0u16; MAX_PATH as usize];
        let ok = SHGetPathFromIDListW(item, path.as_mut_ptr()) != 0;
        CoTaskMemFree(item.cast());
        ok.then(|| from_wide(&path))
    }
}

fn autostart_command() -> Option<String> {
    Some(format!("\"{}\"", std::env::current_exe().ok()?.display()))
}

fn autostart_raw_value() -> Option<String> {
    let mut value = [0u16; 1024];
    let mut size = size_of::<[u16; 1024]>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(AUTOSTART_KEY).as_ptr(),
            wide(AUTOSTART_NAME).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            value.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then(|| from_wide(&value))
}

/// Bật khi mục khởi động trỏ đúng vào file exe đang chạy.
fn autostart_enabled() -> bool {
    let Some(raw) = autostart_raw_value() else { return false };
    Some(raw) == autostart_command()
}

/// Khi cập nhật/thay bản cũ, đồng bộ lại đường dẫn Registry nếu mục khởi động đã được bật trước đó.
fn sync_autostart_path() {
    if let (Some(existing), Some(current)) = (autostart_raw_value(), autostart_command())
        && existing != current
    {
        unsafe {
            let _ = set_autostart(true);
        }
    }
}

unsafe fn set_autostart(on: bool) -> bool {
    let key = wide(AUTOSTART_KEY);
    let name = wide(AUTOSTART_NAME);
    unsafe {
        if !on {
            return RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) == ERROR_SUCCESS;
        }
        let Some(command) = autostart_command() else { return false };
        let data = wide(&command);
        let bytes = (data.len() * 2) as u32;
        RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, data.as_ptr().cast(), bytes)
            == ERROR_SUCCESS
    }
}

// ---------- Clipboard và lưu file ----------

pub(crate) fn encode_png(image: &Pixmap) -> Result<Vec<u8>, String> {
    encode_png_with(image, false)
}

fn encode_png_with(image: &Pixmap, fast: bool) -> Result<Vec<u8>, String> {
    let mut rgb = Vec::with_capacity(image.data().len() / 4 * 3);
    for px in image.data().chunks_exact(4) {
        rgb.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, image.width(), image.height());
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        if fast {
            encoder.set_compression(png::Compression::Fast);
        }
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgb).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

unsafe fn put_on_clipboard(format: u32, bytes: &[u8]) -> bool {
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if handle.is_null() {
            return false;
        }
        let target = GlobalLock(handle);
        if target.is_null() {
            GlobalFree(handle);
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), target.cast::<u8>(), bytes.len());
        GlobalUnlock(handle);
        if SetClipboardData(format, handle).is_null() {
            GlobalFree(handle);
            return false;
        }
        true
    }
}

unsafe fn open_clipboard_retries(owner: HWND, retries: usize, delay_ms: u64) -> bool {
    for _ in 0..retries {
        if unsafe { OpenClipboard(owner) } != 0 {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(delay_ms));
    }
    false
}

unsafe fn open_clipboard(owner: HWND) -> bool {
    unsafe { open_clipboard_retries(owner, 10, 30) }
}

/// Đặt cả CF_DIB (app cũ) và "PNG" (Chrome, Zalo, Office đời mới).
pub(crate) unsafe fn copy_to_clipboard(owner: HWND, image: &Pixmap) -> bool {
    cancel_pending_auto_copy();
    unsafe { copy_to_clipboard_with_retries(owner, image, 10, 30) }
}

pub(crate) unsafe fn copy_to_clipboard_with_retries(owner: HWND, image: &Pixmap, retries: usize, delay_ms: u64) -> bool {
    let (width, height) = (image.width() as i32, image.height() as i32);
    let header = bitmap_info(width, height).bmiHeader;
    let mut dib = unsafe {
        std::slice::from_raw_parts((&header as *const BITMAPINFOHEADER).cast::<u8>(), size_of::<BITMAPINFOHEADER>())
    }
    .to_vec();
    for row in image.data().chunks_exact(width as usize * 4).rev() {
        dib.extend_from_slice(row);
    }
    // Nén PNG trước khi mở khoá clipboard để thời gian giữ clipboard cực ngắn (< 1 ms).
    let png = encode_png_with(image, true).ok();
    unsafe {
        if !open_clipboard_retries(owner, retries, delay_ms) {
            return false;
        }
        EmptyClipboard();
        let ok = put_on_clipboard(CLIPBOARD_DIB, &dib);
        if let Some(png) = png {
            put_on_clipboard(RegisterClipboardFormatW(wide("PNG").as_ptr()), &png);
        }
        CloseClipboard();
        ok
    }
}

pub(crate) unsafe fn clipboard_text(owner: HWND) -> Option<String> {
    unsafe {
        if !open_clipboard(owner) {
            return None;
        }
        let handle = GetClipboardData(CLIPBOARD_UNICODE_TEXT);
        let mut text = None;
        if !handle.is_null() {
            let data = GlobalLock(handle) as *const u16;
            if !data.is_null() {
                let limit = GlobalSize(handle) / 2;
                let units = std::slice::from_raw_parts(data, limit);
                text = Some(from_wide(units));
                GlobalUnlock(handle);
            }
        }
        CloseClipboard();
        text
    }
}

pub(crate) unsafe fn ask_path(owner: HWND, initial_dir: Option<&str>) -> Option<PathBuf> {
    unsafe {
        let mut file = [0u16; 1024];
        copy_into(&mut file, &file_name());
        let filter = wide("Ảnh PNG (*.png)\0*.png\0");
        let extension = wide("png");
        let dir_w = initial_dir.filter(|d| !d.is_empty() && Path::new(d).is_dir()).map(wide);
        let mut dialog: OPENFILENAMEW = zeroed();
        dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = owner;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrFile = file.as_mut_ptr();
        dialog.nMaxFile = file.len() as u32;
        dialog.lpstrInitialDir = dir_w.as_ref().map_or(null(), |v| v.as_ptr());
        dialog.lpstrDefExt = extension.as_ptr();
        dialog.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
        if GetSaveFileNameW(&mut dialog) == 0 {
            return None;
        }
        Some(PathBuf::from(from_wide(&file)))
    }
}
