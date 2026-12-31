//! The clipboard's thread: saves what other programs copy, puts picked clips back and pastes them.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use clept::store::Clip;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

use super::formats::{Clipboard, Copied, for_windows, is_private, read};
use super::{CAME_FROM, messages, program_of, send_keys, window};
use crate::tray::{PAUSED, Picked, SKIP_NEXT, restore, save, settings, wants_from, within};

/// Clips were picked: a boxed Picked.
const PUT_BACK: u32 = WM_APP + 1;
/// The timer that says when to look at a new copy.
const LOOK: usize = 1;
/// How long after the copy that is. Many programs open the clipboard again right after copying, .NET
/// ones among them, and their copy fails if this program has it open just then. Reading straight away
/// does that to them; waiting also turns their two changes into one.
const SETTLE_MS: u32 = 30;
/// Another program has the clipboard open, so try again this much later.
const RETRY_MS: u32 = 25;
/// Half a second in all.
const RETRIES: u32 = 20;
/// How long the window the user came from may take to be in front again.
const FRONT: Duration = Duration::from_millis(500);
/// How long the user may hold on to Enter and the keys pressed with it.
const RELEASE: Duration = Duration::from_secs(1);
/// This thread's window. Another thread may only post to it.
static WINDOW: OnceLock<isize> = OnceLock::new();

thread_local! {
    static TRIES_LEFT: Cell<u32> = const { Cell::new(0) };
    /// The file of the program that made the last copy.
    static SOURCE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Asks this thread to put clips on the clipboard, one after the other, and to paste them.
pub fn put_back(picked: Picked) {
    if let Some(&hwnd) = WINDOW.get() {
        let picked = Box::into_raw(Box::new(picked));
        unsafe { PostMessageW(hwnd as HWND, PUT_BACK, 0, picked as LPARAM) };
    }
}

pub fn run() {
    unsafe {
        let hwnd = window(w!("CleptClipboard"), procedure, HWND_MESSAGE);
        WINDOW.set(hwnd as isize).ok();
        AddClipboardFormatListener(hwnd);
    }
    messages();
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wide: WPARAM, long: LPARAM) -> LRESULT {
    match message {
        WM_CLIPBOARDUPDATE => {
            TRIES_LEFT.set(RETRIES);
            // Now, as the program may be gone by the time its copy is read. Some copy without a
            // window of their own, and then the one in front is the best guess.
            let owner = unsafe { GetClipboardOwner() };
            SOURCE.set(program_of(if owner.is_null() { unsafe { GetForegroundWindow() } } else { owner }));
            // Starts over when it is already set.
            unsafe { SetTimer(hwnd, LOOK, SETTLE_MS, None) };
        }
        WM_TIMER if wide == LOOK => capture(hwnd),
        PUT_BACK => {
            let picked = *unsafe { Box::from_raw(long as *mut Picked) };
            restore(picked, |clip, plain| put(hwnd, clip, plain), |_, into| paste(into));
        }
        _ => return unsafe { DefWindowProcW(hwnd, message, wide, long) },
    }
    0
}

fn capture(hwnd: HWND) {
    unsafe { KillTimer(hwnd, LOOK) };
    // What restore() put there is already in the history.
    if PAUSED.load(Relaxed) || unsafe { GetClipboardOwner() } == hwnd {
        return;
    }
    if !wants_from(SOURCE.take()) {
        return;
    }
    let Some(clipboard) = Clipboard::open(hwnd) else {
        if TRIES_LEFT.replace(TRIES_LEFT.get().saturating_sub(1)) > 0 {
            unsafe { SetTimer(hwnd, LOOK, RETRY_MS, None) };
        }
        return;
    };
    if settings().skip_private && is_private(&clipboard) {
        return;
    }
    let copied = read(&clipboard);
    // Packing a picture and writing to disk take a while, and others may want the clipboard.
    drop(clipboard);
    let Some(clip) = copied.and_then(Copied::into_clip) else {
        return;
    };
    if SKIP_NEXT.swap(false, Relaxed) {
        return;
    }
    save(clip);
}

fn put(hwnd: HWND, clip: Clip, plain: bool) -> Result<(), &'static str> {
    const NOT_PUT: &str = "Clept could not put this item on the clipboard.";
    // Made before the clipboard is open, as unpacking a picture takes a while. And when there is no memory for it,
    // what the user copied last has to stay there.
    let formats = for_windows(&clip, plain).map_err(|_| NOT_PUT)?;
    // Big for a picture, and not needed while this waits for the clipboard.
    drop(clip);
    // Others hold it for a few milliseconds at most, and the user is waiting for this one.
    let clipboard = (0..RETRIES)
        .find_map(|_| {
            Clipboard::open(hwnd).or_else(|| {
                std::thread::sleep(Duration::from_millis(RETRY_MS as u64));
                None
            })
        })
        .ok_or("Another program is using the clipboard. Try again.")?;
    if clipboard.replace(formats) { Ok(()) } else { Err(NOT_PUT) }
}

/// Presses Ctrl+V in the window the user came from. Not when another window is in front, which would
/// get the item instead, not when the list has opened over another window or from the menu since, and not
/// while a key is held that would make it another key press.
fn paste(into: i32) -> bool {
    let came_from = CAME_FROM.load(Relaxed) as HWND;
    let in_front = || !came_from.is_null() && unsafe { GetForegroundWindow() } == came_from;
    let held = |key: &u16| unsafe { GetAsyncKeyState(*key as i32) } < 0;
    let released = || ![VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_RETURN].iter().any(held);
    if came_from as i32 != into || !(within(FRONT, in_front) && within(RELEASE, released) && in_front()) {
        return false;
    }
    let v = b'V' as u16;
    send_keys(&[(VK_CONTROL, true), (v, true), (v, false), (VK_CONTROL, false)])
}
