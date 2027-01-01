//! The tray program: it watches the clipboard, answers the hotkey, and starts the window.
//!
//! `clept` runs it, or shows the window when it already runs. The history lives in the user's
//! local data folder, or in `CLEPT_DIR` when that is set.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(windows, target_os = "linux"))]
mod tray;
#[cfg(windows)]
mod win;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(windows)]
use win as system;

#[cfg(any(windows, target_os = "linux"))]
fn main() {
    system::run();
    tray::finish();
}

#[cfg(target_os = "macos")]
fn main() {
    if std::env::args().nth(1).as_deref() == Some(clept::picker::PICKER_ARGUMENT) {
        objc2::rc::autoreleasepool(|_| clept::mac::picker::run());
    } else {
        objc2::rc::autoreleasepool(|_| clept::mac::run());
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn main() {
    eprintln!("Unsupported platform.");
    std::process::exit(1);
}
