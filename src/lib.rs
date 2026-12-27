//! What the tray process and the window process share.

#[cfg(target_os = "macos")]
extern crate self as clept;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(target_os = "macos")]
use mac as system;
#[cfg(target_os = "macos")]
mod tray;

pub mod files;
#[cfg(windows)]
pub mod key;
#[cfg(target_os = "macos")]
#[path = "mac/key.rs"]
pub mod key;
#[cfg(target_os = "linux")]
#[path = "linux/key.rs"]
pub mod key;
#[cfg(target_os = "macos")]
pub mod palette;
pub mod picker;
pub mod preview;
pub mod settings;
pub mod store;

#[cfg(unix)]
pub fn stamp(point: &str) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros();
    eprintln!("stamp {} {} {}", std::process::id(), now, point);
}

/// What Linux desktops know Clept by: its desktop file, its windows, and its name on the bus.
#[cfg(target_os = "linux")]
pub const ID: &str = "io.github.microck.clept";
