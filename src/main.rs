//! The tray program: it watches the clipboard, answers the hotkey, and starts the window.
//!
//! `clept` runs it, or shows the window when it already runs. The history lives in the user's
//! local data folder, or in `CLEPT_DIR` when that is set.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
mod tray;
#[cfg(windows)]
mod win;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use mac as system;
#[cfg(windows)]
use win as system;

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn main() {
    system::run();
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn main() {
    eprintln!("Clept only runs on Windows, macOS and Linux.");
    std::process::exit(1);
}
