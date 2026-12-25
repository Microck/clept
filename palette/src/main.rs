//! Clept's input method for macOS, a "palette": it works beside the user's keyboard layout and takes no
//! key. It says where the text cursor is and types a text, when Clept asks (src/palette.rs).
//!
//! macOS starts it, and only for the user who allowed it.

#[cfg(target_os = "macos")]
mod mac;

#[cfg(target_os = "macos")]
fn main() {
    mac::run();
}

/// The other systems have no use for it, but it is a part of the workspace there too.
#[cfg(not(target_os = "macos"))]
fn main() {}
