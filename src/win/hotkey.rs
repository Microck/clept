//! The keys that open the list. Windows hands most of them out to the first program that asks. It
//! keeps Win+V for its own clipboard history, so for that one alone Clept looks at the keys before
//! Windows does. It lets all others through and keeps no note of any.

use std::cell::Cell;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::channel;

use clept::settings::{Hotkey, HotkeyKey};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

use super::{messages, send_keys};

/// The number in WM_HOTKEY.
const ID: i32 = 1;
/// Windows has no name for this key and no keyboard has it.
const STAND_IN: u16 = 0xE8;

/// V is down, and nobody else has heard of it.
static TAKEN: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The thread that looks at the keys, while there is one.
    static WATCHER: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Takes the hotkey for a window of this thread and lets go of the one before. False when another
/// program has it.
pub fn set(hwnd: HWND, hotkey: Hotkey) -> bool {
    release(hwnd);
    let Hotkey { ctrl, alt, shift, win, key } = hotkey;
    let held = [(ctrl, MOD_CONTROL), (alt, MOD_ALT), (shift, MOD_SHIFT), (win, MOD_WIN)];
    let held = held.iter().filter(|(on, _)| *on).fold(MOD_NOREPEAT, |all, (_, one)| all | one);
    let key = match key {
        // Windows' own numbers for these keys are their ASCII codes.
        HotkeyKey::Char(char) => char as u32,
        HotkeyKey::F(number) if (1..=24).contains(&number) => VK_F1 as u32 + u32::from(number) - 1,
        HotkeyKey::F(_) => return false,
    };
    let registered = unsafe { RegisterHotKey(hwnd, ID, held, key) } != 0;
    if let Some(path) = std::env::var_os("CLEPT_REGISTRATION") {
        std::fs::write(path, if registered { "registered" } else { "reserved" }).unwrap();
    }
    if registered {
        return true;
    }
    if hotkey == Hotkey::WIN_V
        && windows_has_win_v()
        && unsafe { RegisterHotKey(hwnd, ID, held, STAND_IN as u32) } != 0
    {
        if watch() {
            return true;
        }
        unsafe { UnregisterHotKey(hwnd, ID) };
    }
    false
}

fn release(hwnd: HWND) {
    unsafe { UnregisterHotKey(hwnd, ID) };
    TAKEN.store(false, Relaxed);
    if let Some(thread) = WATCHER.take() {
        unsafe { PostThreadMessageW(thread, WM_QUIT, 0, 0) };
    }
}

/// Windows does not say who has a hotkey. But when the user has told it to leave Win+V alone, only
/// another program can have it.
fn windows_has_win_v() -> bool {
    let mut letters = vec![0u16; 64];
    let mut length = (letters.len() * 2) as u32;
    let query = |buf: &mut [u16], len: &mut u32| unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"),
            w!("DisabledHotkeys"),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            len,
        )
    };
    let mut found = query(&mut letters, &mut length);
    if found == ERROR_MORE_DATA {
        letters.resize((length as usize).div_ceil(2), 0);
        found = query(&mut letters, &mut length);
    }
    let used = (length as usize / 2).min(letters.len());
    found != ERROR_SUCCESS || !letters[..used].iter().any(|&letter| letter == b'V' as u16 || letter == b'v' as u16)
}

/// Every key press on the machine waits for this thread, so it does nothing else, and goes first.
/// Windows drops a watcher that is slow.
fn watch() -> bool {
    TAKEN.store(false, Relaxed);
    let (say, said) = channel();
    std::thread::spawn(move || unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        // Ensure the thread has a message queue before release() can post WM_QUIT to it.
        let mut msg = MSG::default();
        PeekMessageW(&mut msg, null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(look), GetModuleHandleW(null()), 0);
        say.send((!hook.is_null()).then(|| GetCurrentThreadId())).ok();
        if !hook.is_null() {
            messages();
            UnhookWindowsHookEx(hook);
        }
    });
    WATCHER.set(said.recv().ok().flatten());
    WATCHER.get().is_some()
}

/// Takes V when only the Windows key is held, and presses the stand-in in its place. That is a hotkey
/// like any other, so Windows gives Clept the keyboard for it, and does not take the Windows key for
/// one pressed alone, which would open the Start menu.
unsafe extern "system" fn look(code: i32, wide: WPARAM, long: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && long != 0 {
        let event = unsafe { &*(long as *const KBDLLHOOKSTRUCT) };
        if event.vkCode == b'V' as u32 {
            let down = event.flags & LLKHF_UP == 0;
            let held = |key: u16| unsafe { GetAsyncKeyState(key as i32) } < 0;
            if TAKEN.load(Relaxed) {
                // Held down it comes again and again, also after the Windows key was let go.
                TAKEN.store(down, Relaxed);
                return 1;
            }
            if down && (held(VK_LWIN) || held(VK_RWIN)) && ![VK_CONTROL, VK_MENU, VK_SHIFT].into_iter().any(held) {
                TAKEN.store(true, Relaxed);
                send_keys(&[(STAND_IN, true), (STAND_IN, false)]);
                return 1;
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wide, long) }
}
