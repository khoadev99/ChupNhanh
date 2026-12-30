#![windows_subsystem = "windows"]

#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    win::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Chụp Nhanh chỉ chạy trên Windows.");
}
