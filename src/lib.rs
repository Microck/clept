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

// GHA launch investigation only. Drop with the phase trace before measuring.
#[cfg(target_os = "macos")]
pub mod launch {
    use objc2::rc::Retained;
    use objc2::runtime::{NSObjectProtocol, ProtocolObject};
    use objc2_foundation::{NSProcessInfo, NSActivityOptions, NSThread, ns_string};
    thread_local! {
        static OPENING: std::cell::Cell<Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>> = const { std::cell::Cell::new(None) };
    }
    pub fn begin() {
        let token = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep, ns_string!("Opening clipboard history"),
        );
        OPENING.set(Some(token));
        eprintln!("qos {}", NSThread::currentThread().qualityOfService().0);
    }
    pub fn end() {
        if let Some(token) = OPENING.take() {
            unsafe { NSProcessInfo::processInfo().endActivity(&token) };
        }
    }
}
