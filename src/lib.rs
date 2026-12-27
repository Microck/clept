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

// Unranked timing probe. Remove immediately after dispatching the isolated desktop diagnostic.
#[cfg(windows)]
pub fn stamp(point: &str) {
    use std::{io::Write, sync::LazyLock, time::{SystemTime, UNIX_EPOCH}};
    static LOG: LazyLock<Option<std::fs::File>> = LazyLock::new(|| {
        let path = std::path::PathBuf::from(std::env::var_os("CLEPT_TRACE_ROOT")?);
        std::fs::File::create(path.join(format!("latency-{}.log", std::process::id()))).ok()
    });
    let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_micros();
    if let Some(mut out) = LOG.as_ref() {
        let _ = writeln!(out, "stamp {} {t} {point}", std::process::id());
    }
}

/// What Linux desktops know Clept by: its desktop file, its windows, and its name on the bus.
#[cfg(target_os = "linux")]
pub const ID: &str = "io.github.microck.clept";
