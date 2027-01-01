//! The keys that open the list. Carbon hands them out, needs no permission for it, and Clept never sees
//! any other key.

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU16, Ordering::Relaxed};

use clept::settings::{Hotkey, HotkeyKey};
use objc2_core_foundation::{CFData, CFString};
use objc2_foundation::NSString;

use super::open_list;
use crate::tray;

// objc2 has no bindings for this part of Carbon, which is as old as Mac OS X and has no successor.
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: &'static CFString;
    static kTISNotifySelectedKeyboardInputSourceChanged: &'static CFString;
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void, handler: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32, count: usize,
        kinds: *const [u32; 2], data: *mut c_void, out: *mut *mut c_void,
    ) -> i32;
    /// The id is a struct of two numbers, which are passed as one.
    fn RegisterEventHotKey(key: u32, held: u32, id: u64, target: *mut c_void, options: u32, out: *mut *mut c_void) -> i32;
    fn UnregisterEventHotKey(hotkey: *mut c_void) -> i32;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut c_void;
    fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> *mut c_void;
    pub fn TISGetInputSourceProperty(source: *mut c_void, name: &CFString) -> *const c_void;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const u8, key: u16, action: u16, held: u32, keyboard: u32, options: u32, dead: *mut u32, most: usize,
        length: *mut usize, out: *mut u16,
    ) -> i32;
    fn CFRelease(what: *const c_void);
}

const CMD: u32 = 1 << 8;
const SHIFT: u32 = 1 << 9;
const OPTION: u32 = 1 << 11;
const CONTROL: u32 = 1 << 12;
/// Fails when another program has the keys, instead of giving them to both.
const EXCLUSIVE: u32 = 1;
/// "keyb" and a hotkey that was pressed.
const PRESSED: [u32; 2] = [u32::from_be_bytes(*b"keyb"), 5];

/// The numbers of F1 to F20. No keyboard for a Mac has more.
const F_KEYS: [u16; 20] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80, 90];

thread_local! {
    static TAKEN: Cell<*mut c_void> = const { Cell::new(null_mut()) };
}

/// The key that types V while Cmd is held, for the thread that pastes.
pub static PASTE_KEY: AtomicU16 = AtomicU16::new(9);

/// To call once, on the main thread like all here.
pub fn listen() {
    extern "C" fn pressed(_next: *mut c_void, _event: *mut c_void, _data: *mut c_void) -> i32 {
        open_list();
        0
    }
    unsafe { InstallEventHandler(GetApplicationEventTarget(), pressed, 1, &PRESSED, null_mut(), null_mut()) };
}

/// Takes the hotkey and lets go of the one before. False when another program has it.
pub fn set(hotkey: Hotkey) -> bool {
    release();
    PASTE_KEY.store(key_code('V', &[CMD, 0]).unwrap_or(9), Relaxed);
    let Hotkey { ctrl, alt, shift, win, key } = hotkey;
    let held = [(ctrl, CONTROL), (alt, OPTION), (shift, SHIFT), (win, CMD)];
    let held = held.iter().filter(|(on, _)| *on).fold(0, |all, (_, one)| all | one);
    let key = match key {
        // French keyboards type digits only with Shift, and Russian ones Latin letters only with Cmd.
        HotkeyKey::Char(char) => key_code(char, &[0, CMD, SHIFT]),
        HotkeyKey::F(number) => usize::from(number).checked_sub(1).and_then(|at| F_KEYS.get(at)).copied(),
    };
    let Some(key) = key else { return false };
    let mut taken = null_mut();
    let status = unsafe { RegisterEventHotKey(key as u32, held, 1, GetApplicationEventTarget(), EXCLUSIVE, &mut taken) };
    if status == 0 && !taken.is_null() {
        TAKEN.set(taken);
        true
    } else {
        false
    }
}

pub fn release() {
    let taken = TAKEN.replace(null_mut());
    if !taken.is_null() {
        unsafe { UnregisterEventHotKey(taken) };
    }
}

/// The hotkey is a letter for the user, but a place on the keyboard for macOS.
pub fn layout_changed() {
    // While the user records a new one, there is none to take again.
    if !TAKEN.get().is_null() {
        tray::set_hotkey();
    }
}

pub fn layout_notification() -> &'static NSString {
    unsafe { kTISNotifySelectedKeyboardInputSourceChanged }.as_ref()
}

/// Maps a macOS virtual key code to a [`HotkeyKey`] using the active keyboard layout (or ASCII
/// fallback), matching [`set`].
pub(crate) fn key_for_code(code: u16) -> Option<HotkeyKey> {
    if let Some(index) = F_KEYS.iter().position(|&f| f == code) {
        return Some(HotkeyKey::F((index + 1) as u8));
    }
    let sources = unsafe { [TISCopyCurrentKeyboardLayoutInputSource(), TISCopyCurrentASCIICapableKeyboardLayoutInputSource()] };
    let ch = sources.iter().filter(|source| !source.is_null()).find_map(|&source| {
        let layout = unsafe { TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData).cast::<CFData>().as_ref() }?;
        typed(layout, code, 0).filter(|c| c.is_ascii_graphic())
    });
    sources.iter().filter(|source| !source.is_null()).for_each(|&source| unsafe { CFRelease(source) });
    ch.map(|c| HotkeyKey::Char(c.to_ascii_uppercase()))
}

/// The key that types a letter or a digit on the user's keyboard layout, with the first of `held` that
/// works, or else on a layout with Latin letters.
fn key_code(char: char, held: &[u32]) -> Option<u16> {
    let sources = unsafe { [TISCopyCurrentKeyboardLayoutInputSource(), TISCopyCurrentASCIICapableKeyboardLayoutInputSource()] };
    let key = sources.iter().filter(|source| !source.is_null()).find_map(|&source| {
        let layout = unsafe { TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData).cast::<CFData>().as_ref() }?;
        held.iter().find_map(|&held| (0..128).find(|&key| typed(layout, key, held).is_some_and(|typed| typed.eq_ignore_ascii_case(&char))))
    });
    sources.iter().filter(|source| !source.is_null()).for_each(|&source| unsafe { CFRelease(source) });
    key
}

fn typed(layout: &CFData, key: u16, held: u32) -> Option<char> {
    /// What the key shows, and not what it does after an accent.
    const DISPLAY: u16 = 3;
    const NO_ACCENTS: u32 = 1;
    let (mut dead, mut length, mut out) = (0, 0, [0u16; 4]);
    let status = unsafe {
        UCKeyTranslate(layout.byte_ptr(), key, DISPLAY, held >> 8, LMGetKbdType() as u32, NO_ACCENTS, &mut dead, out.len(), &mut length, out.as_mut_ptr())
    };
    (status == 0 && length == 1).then(|| char::from_u32(out[0] as u32))?
}
