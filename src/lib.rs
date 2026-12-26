//! What the tray process and the window process share.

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

/// What Linux desktops know Clept by: its desktop file, its windows, and its name on the bus.
#[cfg(target_os = "linux")]
pub const ID: &str = "io.github.microck.clept";
#[cfg(windows)]
pub fn selection_probe(event: &str, row: usize) {
    use std::io::Write;
    use std::sync::LazyLock;
    use std::time::{SystemTime, UNIX_EPOCH};
    static PROBE: LazyLock<Option<std::fs::File>> = LazyLock::new(|| {
        let directory = std::path::PathBuf::from(std::env::var_os("CLEPT_PROBE")?);
        std::fs::File::create(directory.join(format!("order-{}.txt", std::process::id()))).ok()
    });
    if let Some(mut out) = PROBE.as_ref() {
        let when = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_micros();
        let _ = writeln!(out, "{when} {event} {row}");
    }
}
