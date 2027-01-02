//! Tự động cập nhật qua WinHTTP (GitHub Releases) và thay thế file `.exe` cũ/mới an toàn.

use std::io::Write;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};

use chupnhanh::update::{self, CURRENT_VERSION, ReleaseInfo, UpdateState};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{
    APP_TITLE, COMMAND_EXIT, MAIN_CLASS, MESSAGE_CAPTURE, MESSAGE_SETTINGS, MESSAGE_UPDATE, from_wide,
    message_box, redraw, settings, wide, with_app, with_preferences,
};

struct UpdateShared {
    state: UpdateState,
    available: Option<ReleaseInfo>,
    busy: bool,
    restart_exe: Option<PathBuf>,
    open_url: Option<String>,
}

static UPDATE: OnceLock<Mutex<UpdateShared>> = OnceLock::new();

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

pub(super) fn current_state() -> UpdateState {
    update_shared().lock().map(|s| s.state.clone()).unwrap_or(UpdateState::Idle)
}

fn exe_with_suffix(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Xoá file `.old` còn lại sau khi vừa tự cập nhật.
pub(super) fn cleanup_old_exe() {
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
pub(super) unsafe fn replace_old_version(capture: bool, updated: bool) -> bool {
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

pub(super) fn start_update_check() {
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

pub(super) fn start_update_install() {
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

pub(super) fn handle_update_message(main: HWND) {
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
