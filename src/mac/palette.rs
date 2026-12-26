//! Clept's input method (palette/), which knows the text cursor: where it is on disk, and whether macOS
//! runs it. The user has to allow it once, in a question that macOS asks.
//!
//! Only for the main thread. Without its bundle Clept has no input method, and all of this does nothing.

use std::cell::Cell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::process::Command;

use clept::palette::PALETTE;
use clept::picker::ToTray;
use objc2_app_kit::NSRunningApplication;
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFRetained, CFString, CFType, CFURL};
use objc2_foundation::NSString;

use super::hotkey::TISGetInputSourceProperty;
use super::{contents, question};
use crate::tray::{self, settings};

// See hotkey.rs.
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyInputSourceID: &'static CFString;
    static kTISPropertyInputSourceIsEnabled: &'static CFString;
    static kTISPropertyInputSourceIsSelected: &'static CFString;
    static kTISPropertyInputSourceType: &'static CFString;
    static kTISTypeKeyboardLayout: &'static CFString;
    fn TISCreateInputSourceList(wanted: &CFDictionary<CFString, CFString>, also_off: u8) -> *mut CFArray<CFType>;
    fn TISCopyCurrentKeyboardInputSource() -> *mut CFType;
    fn TISRegisterInputSource(bundle: &CFURL) -> i32;
    fn TISEnableInputSource(source: &CFType) -> i32;
    fn TISSelectInputSource(source: &CFType) -> i32;
    fn TISDeselectInputSource(source: &CFType) -> i32;
}

thread_local! {
    /// The user wants it, but macOS says that it is not allowed.
    static WAITS: Cell<bool> = const { Cell::new(false) };
}

/// The first argument of the process that run() starts. The second is one of the others.
pub const ARGUMENT: &str = "input-method";
const ON: &str = "on";
const OFF: &str = "off";
/// On, and macOS asks the user when it has to.
const ASK: &str = "ask";

const NAME: &str = "Clept Text Cursor.app";

/// The one that came with this version of Clept.
fn delivered() -> Option<PathBuf> {
    contents().map(|contents| contents.join("Helpers").join(NAME))
}

/// Copies it to where macOS looks for input methods, unless it is there already.
fn install() -> Option<()> {
    let from = delivered()?;
    let folder = std::env::home_dir()?.join("Library/Input Methods");
    let to = folder.join(NAME);
    let same = |file: &str| match (std::fs::read(from.join(file)), std::fs::read(to.join(file))) {
        (Ok(delivered), Ok(installed)) => delivered == installed,
        _ => false,
    };
    if same("Contents/MacOS/clept-palette") && same("Contents/Info.plist") {
        return Some(());
    }
    std::fs::create_dir_all(&folder).ok()?;
    if to.exists() {
        std::fs::remove_dir_all(&to).ok()?;
    }
    // Keeps what the signature needs.
    Command::new("/usr/bin/ditto").args([&from, &to]).status().ok().filter(|status| status.success())?;
    // macOS starts the new one when the user goes to another program.
    for old in NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(PALETTE)) {
        old.forceTerminate();
    }
    let bundle = CFURL::from_directory_path(&to)?;
    (unsafe { TISRegisterInputSource(&bundle) } == 0).then_some(())
}

fn source() -> Option<CFRetained<CFType>> {
    let wanted = CFDictionary::from_slices(&[unsafe { kTISPropertyInputSourceID }], &[&*CFString::from_static_str(PALETTE)]);
    let found = std::ptr::NonNull::new(unsafe { TISCreateInputSourceList(&wanted, 1) })?;
    unsafe { CFRetained::from_raw(found) }.get(0)
}

fn is(source: &CFType, what: &CFString) -> bool {
    let answer = unsafe { TISGetInputSourceProperty(std::ptr::from_ref(source).cast_mut().cast::<c_void>(), what).cast::<CFBoolean>().as_ref() };
    answer.is_some_and(CFBoolean::as_bool)
}

/// What the process that run() starts does. Answers whether macOS now runs the input method, or no longer
/// does when that is wanted.
pub fn work(what: &str) -> bool {
    if what != OFF && install().is_none() {
        return false;
    }
    let Some(source) = source() else { return what == OFF };
    let is_now = |what| is(&source, what);
    let (enabled, selected) = unsafe { (is_now(kTISPropertyInputSourceIsEnabled), is_now(kTISPropertyInputSourceIsSelected)) };
    if what == OFF {
        return !selected || unsafe { TISDeselectInputSource(&source) } == 0;
    }
    if what == ASK && !enabled {
        unsafe { TISEnableInputSource(&source) };
    }
    selected || enabled && unsafe { TISSelectInputSource(&source) } == 0
}

/// macOS keeps telling a process what was true when it first asked, also after the user has allowed the
/// input method, and selects nothing for it then. So each time a new process of Clept does the work.
fn run(what: &str) -> bool {
    let clept = std::env::current_exe().map(|clept| Command::new(clept).args([ARGUMENT, what]).status());
    let done = matches!(clept, Ok(Ok(status)) if status.success());
    WAITS.set(what != OFF && !done);
    done
}

/// Has macOS run it, or stop it. When the user has not allowed it yet, nothing happens.
pub fn turn(on: bool) {
    if delivered().is_some() {
        run(if on { ON } else { OFF });
    }
}

/// The same as turn(true), and has macOS ask the user when it has to.
pub fn enable() {
    if delivered().is_some() {
        run(ASK);
    }
}

/// The user may just have allowed it, which macOS tells nobody. So this is for when another program comes
/// to the front: the question is in System Settings, and the user comes back from there.
pub fn look() {
    if WAITS.get() {
        run(ON);
    }
}

/// Tells a new user why macOS will ask, and names the hotkey. False when there was no need to.
pub fn offer() -> bool {
    if delivered().is_none() || run(ON) {
        return false;
    }
    let text = format!(
        "Press {} to open Clept\n\n\
         The list can open where you type. macOS tells only input methods where that is, so Clept has one, and macOS \
         asks you to allow it. It reads no keys.\n\n\
         Without it, the list opens at the mouse pointer.",
        settings().hotkey.shown()
    );
    if question(&text, &["Continue", "Not Now"]) {
        enable();
    } else {
        tray::answer(ToTray::Settings(clept::settings::Settings { at_cursor: false, ..settings() }));
    }
    true
}

/// Whether the user types with a keyboard layout, and not with an input method that makes words of the keys.
pub fn keys_type_at_once() -> bool {
    let Some(current) = std::ptr::NonNull::new(unsafe { TISCopyCurrentKeyboardInputSource() }) else { return false };
    let current = unsafe { CFRetained::from_raw(current) };
    let kind = unsafe { TISGetInputSourceProperty(CFRetained::as_ptr(&current).as_ptr().cast(), kTISPropertyInputSourceType).cast::<CFString>().as_ref() };
    kind == Some(unsafe { kTISTypeKeyboardLayout })
}
