#![cfg_attr(windows, windows_subsystem = "windows")]

mod config;
#[cfg(windows)]
mod controller;
#[cfg(windows)]
mod ingame;
#[cfg(windows)]
mod overlay;

#[cfg(windows)]
fn main() {
    let result = if std::env::args().any(|arg| arg == "--overlay") {
        overlay::run()
    } else {
        controller::run()
    };
    if let Err(error) = result {
        use std::os::windows::ffi::OsStrExt;
        let message: Vec<u16> = std::ffi::OsStr::new(&error)
            .encode_wide()
            .chain(Some(0))
            .collect();
        let title: Vec<u16> = "Aurora Crosshair".encode_utf16().chain(Some(0)).collect();
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, flags: u32) -> i32;
        }
        unsafe {
            MessageBoxW(0, message.as_ptr(), title.as_ptr(), 0x10);
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Aurora Crosshair requires Windows 10 or 11.");
}
