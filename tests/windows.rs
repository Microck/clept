//! Copies things, looks at what Clept kept, picks one in the real window, and looks at the clipboard.
//!
//! These replace what is on the clipboard and press keys, and their copies can push yours out of
//! Windows' own history (Win+V), which holds 25. So `cargo test` leaves them out. On a computer that
//! nobody uses, such as a virtual one with a desktop:
//!
//!     cargo build --release -p clept-window
//!     cargo test --release --test windows -- --ignored
//!
//! To run the built test on another computer, name the program in CLEPT_EXE.

#![cfg(windows)]

use std::os::windows::io::AsRawHandle;
use std::process::{Child, Command};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use clept::settings::{Hotkey, Program, Settings};
use clept::store::{Clip, Index, Kind, Store};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::System::StationsAndDesktops::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::DROPFILES;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{BOOL, w};

const CF_TEXT16: u32 = 13;
const CF_FILES: u32 = 15;
const CF_BITMAP: u32 = 2;
const CF_DIB: u32 = 8;

/// Only one Clept runs at a time, and there is only one clipboard.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

struct Running {
    _turn: MutexGuard<'static, ()>,
    clept: Child,
    owner: HWND,
    dir: std::path::PathBuf,
}

impl Drop for Running {
    fn drop(&mut self) {
        // The window ends by itself when the tray's end of the pipe closes.
        self.clept.kill().ok();
        self.clept.wait().ok();
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

fn clept() -> Command {
    Command::new(std::env::var_os("CLEPT_EXE").unwrap_or(env!("CARGO_BIN_EXE_clept").into()))
}

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn bytes16(text: &str) -> Vec<u8> {
    utf16(text).into_iter().flat_map(u16::to_le_bytes).collect()
}

fn format(name: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(utf16(name).as_ptr()) }
}

fn until<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        // The windows of these tests only answer when their thread handles its messages.
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            unsafe { TranslateMessage(&message) };
            unsafe { DispatchMessageW(&message) };
        }
        if let Some(found) = ready() {
            return found;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait(ms: u64) {
    let start = Instant::now();
    until("time to pass", || (start.elapsed() > Duration::from_millis(ms)).then_some(()));
}

fn clipboard<T>(owner: HWND, run: impl FnOnce() -> T) -> T {
    until("the clipboard", || (unsafe { OpenClipboard(owner) } != 0).then_some(()));
    let result = run();
    unsafe { CloseClipboard() };
    result
}

fn read(owner: HWND, format: u32) -> Option<Vec<u8>> {
    clipboard(owner, || unsafe {
        let memory = GetClipboardData(format);
        if memory.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(GlobalLock(memory) as *const u8, GlobalSize(memory)).to_vec();
        GlobalUnlock(memory);
        Some(bytes)
    })
}

impl Running {
    /// Without settings it is the first run.
    fn start(settings: Option<Settings>) -> Running {
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("clept test {}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(settings) = settings {
            settings.save(&dir.join("settings.txt")).unwrap();
        }
        let clept = clept().env("CLEPT_DIR", &dir).spawn().unwrap();
        let owner = unsafe {
            CreateWindowExW(0, w!("STATIC"), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), null_mut(), null())
        };
        until("the tray", || (!unsafe { FindWindowW(w!("CleptTray"), null()) }.is_null()).then_some(()));
        until("the clipboard's thread", || {
            (!unsafe { FindWindowExW(HWND_MESSAGE, null_mut(), w!("CleptClipboard"), null()) }.is_null()).then_some(())
        });
        // The listener is added right after the window is made.
        std::thread::sleep(Duration::from_millis(200));
        Running { _turn: turn, clept, owner, dir }
    }

    fn copy(&self, formats: &[(u32, Vec<u8>)]) {
        clipboard(self.owner, || unsafe {
            EmptyClipboard();
            for (format, bytes) in formats {
                let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), GlobalLock(memory).cast(), bytes.len());
                GlobalUnlock(memory);
                assert!(!SetClipboardData(*format, memory).is_null());
            }
        });
    }

    fn history(&self) -> (Store, Index) {
        let store = Store::open(&self.dir.join("history"), &clept::key::load().unwrap().unwrap()).unwrap();
        let index = Index::from_bytes(store.list().unwrap());
        (store, index)
    }

    /// Every kept clip, newest first.
    fn kept(&self) -> Vec<Clip> {
        let (store, index) = self.history();
        index.search("").into_iter().map(|at| store.read(index.row(at).hash).unwrap()).collect()
    }

    /// How many clips there are, which can be asked while Clept deletes one.
    fn count(&self) -> usize {
        self.history().1.search("").len()
    }

    fn newest(&self, count: usize) -> Clip {
        until(&format!("clip number {count}"), || {
            let kept = self.kept();
            assert!(kept.len() <= count, "kept something it should not: {:?}", kept[0]);
            (kept.len() == count).then(|| kept[0].clone())
        })
    }

    /// The newest of four once it is of this kind. A picked clip is on the clipboard a moment before
    /// it moves up in the history, as the user is waiting for the first and not for the second.
    fn moved_up(&self, kind: Kind) -> Clip {
        until("the picked clip to move up", || Some(self.newest(4)).filter(|clip| clip.kind == kind))
    }

    /// Asks for the window as a second start does, and presses keys in it.
    fn press(&self, keys: &[u16]) {
        assert!(clept().status().unwrap().success());
        press_in_window(keys);
    }
}

/// Sends keys to the window alone, so it need not be in front. The last one has to close it.
fn press_in_window(keys: &[u16]) {
    let window = until("the window", history_window);
    // Time for the list to be read again and drawn.
    wait(300);
    for &key in keys {
        // One press, and the key's place on the keyboard, as real presses have.
        let about = 1 | (unsafe { MapVirtualKeyW(key as u32, MAPVK_VK_TO_VSC) } as LPARAM) << 16;
        let moves = [VK_DOWN, VK_NEXT, VK_DELETE].contains(&key) as LPARAM;
        let about = about | moves << 24;
        unsafe {
            PostMessageW(window, WM_KEYDOWN, key as WPARAM, about);
            PostMessageW(window, WM_KEYUP, key as WPARAM, about | 0xC000_0000);
        }
    }
    until("the window to hide", || history_window().is_none().then_some(()));
}

/// Presses or lets go of keys as a keyboard does.
fn keyboard(keys: &[u16], up: bool) {
    for &key in keys {
        let scan = unsafe { MapVirtualKeyW(key as u32, MAPVK_VK_TO_VSC) } as u16;
        let moves = if [VK_DOWN, VK_DELETE, VK_LWIN].contains(&key) { KEYEVENTF_EXTENDEDKEY } else { 0 };
        let flags = moves | if up { KEYEVENTF_KEYUP } else { 0 };
        let ki = KEYBDINPUT { wVk: key, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 };
        let input = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } };
        assert_eq!(unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) }, 1);
    }
}

fn chord(keys: &[u16]) {
    keyboard(keys, false);
    keyboard(&keys.iter().rev().copied().collect::<Vec<_>>(), true);
}

/// Win+V, and waits until the list has the keyboard.
fn hotkey() {
    open_with(&[VK_LWIN, b'V' as u16]);
}

fn open_with(keys: &[u16]) {
    focus_list(keys);
    wait(200);
}

fn focus_list(keys: &[u16]) {
    chord(keys);
    until("the list in front", || (history_window()? == unsafe { GetForegroundWindow() }).then_some(()));
}

fn settings_window() -> Option<HWND> {
    Some(unsafe { FindWindowW(null(), w!("Clept settings")) }).filter(|hwnd| !hwnd.is_null())
}

/// From the list.
fn open_settings() {
    chord(&[VK_CONTROL, VK_OEM_COMMA]);
    until("the settings in front", || (settings_window()? == unsafe { GetForegroundWindow() }).then_some(()));
    wait(300);
    assert_eq!(history_window(), None);
}

fn close_list() {
    chord(&[VK_ESCAPE]);
    until("the list to close", || history_window().is_none().then_some(()));
}

fn close_settings() {
    chord(&[VK_ESCAPE]);
    until("the settings to close", || settings_window().is_none().then_some(()));
}

/// Brings a window to the front via AttachThreadInput + SetForegroundWindow, with a center click
/// fallback when another window holds focus. Never sends Alt, which opens the system menu on
/// WS_OVERLAPPEDWINDOW and blocks DispatchMessageW in a modal loop.
fn to_front(window: HWND) {
    let press = |flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, ..Default::default() } },
    };
    let click = [press(MOUSEEVENTF_LEFTDOWN), press(MOUSEEVENTF_LEFTUP)];
    let mut last_try: Option<Instant> = None;
    let start = Instant::now();
    loop {
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            unsafe { TranslateMessage(&message) };
            unsafe { DispatchMessageW(&message) };
        }
        if unsafe { GetForegroundWindow() } == window {
            return;
        }
        if last_try.is_none_or(|at| at.elapsed() >= Duration::from_millis(250)) {
            unsafe {
                let my_tid = GetCurrentThreadId();
                let fg = GetForegroundWindow();
                let fg_tid = if fg.is_null() { 0 } else { GetWindowThreadProcessId(fg, null_mut()) };
                let win_tid = GetWindowThreadProcessId(window, null_mut());
                let attached_fg = fg_tid != 0 && fg_tid != my_tid && AttachThreadInput(my_tid, fg_tid, 1) != 0;
                let attached_win =
                    win_tid != 0 && win_tid != my_tid && win_tid != fg_tid && AttachThreadInput(my_tid, win_tid, 1) != 0;
                ShowWindow(window, SW_SHOW);
                SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                SetWindowPos(window, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                BringWindowToTop(window);
                SetForegroundWindow(window);
                if attached_win {
                    AttachThreadInput(my_tid, win_tid, 0);
                }
                if attached_fg {
                    AttachThreadInput(my_tid, fg_tid, 0);
                }
                if GetForegroundWindow() != window {
                    let at = place(window);
                    SetCursorPos((at.left + at.right) / 2, (at.top + at.bottom) / 2);
                    SendInput(2, click.as_ptr(), size_of::<INPUT>() as i32);
                }
            }
            last_try = Some(Instant::now());
        }
        if start.elapsed() >= Duration::from_secs(15) {
            let fg = unsafe { GetForegroundWindow() };
            let mut class = [0u16; 64];
            let clen = unsafe { GetClassNameW(fg, class.as_mut_ptr(), class.len() as i32) } as usize;
            let mut title = [0u16; 64];
            let tlen = unsafe { InternalGetWindowText(fg, title.as_mut_ptr(), title.len() as i32) } as usize;
            panic!(
                "waited too long for the window in front (wanted={window:?}, foreground={fg:?} class={:?} title={:?})",
                String::from_utf16_lossy(&class[..clen]),
                String::from_utf16_lossy(&title[..tlen]),
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn place(window: HWND) -> RECT {
    let mut at = RECT::default();
    unsafe { GetWindowRect(window, &mut at) };
    at
}

/// Another program's text field.
struct Field(HWND);

impl Field {
    fn new(left: i32) -> Field {
        let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE | (ES_MULTILINE | ES_AUTOVSCROLL) as u32;
        Field(unsafe {
            CreateWindowExW(0, w!("EDIT"), w!(""), style, left, 50, 400, 300, null_mut(), null_mut(), null_mut(), null())
        })
    }

    fn to_front(&self) {
        to_front(self.0);
    }

    fn text(&self) -> String {
        let mut text = vec![0u16; 1000];
        let length = unsafe { GetWindowTextW(self.0, text.as_mut_ptr(), text.len() as i32) };
        String::from_utf16_lossy(&text[..length as usize])
    }

    /// Waits for this text, sees that nothing follows it, and empties the field.
    #[track_caller]
    fn expect(&self, text: &str) {
        let start = Instant::now();
        while self.text() != text {
            assert!(start.elapsed() < Duration::from_secs(15), "the field has {:?} and not {text:?}", self.text());
            wait(5);
        }
        wait(300);
        assert_eq!(self.text(), text);
        unsafe { SetWindowTextW(self.0, w!("")) };
    }
}

impl Drop for Field {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

fn history_window() -> Option<HWND> {
    unsafe extern "system" fn look(hwnd: HWND, found: LPARAM) -> BOOL {
        let mut title = [0u16; 8];
        // GetWindowTextW would wait for a window of this program that hangs.
        unsafe { InternalGetWindowText(hwnd, title.as_mut_ptr(), title.len() as i32) };
        if unsafe { IsWindowVisible(hwnd) } != 0 && title.starts_with(&utf16("Clept")) {
            unsafe { *(found as *mut HWND) = hwnd };
        }
        1
    }
    let mut found: HWND = null_mut();
    unsafe { EnumDesktopWindows(GetThreadDesktop(GetCurrentThreadId()), Some(look), &raw mut found as LPARAM) };
    (!found.is_null()).then_some(found)
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn the_shortcut_reopens_after_the_hidden_window_exits() {
    let run = Running::start(Some(Settings { paste: false, at_cursor: false, size: (512, 360), ..Settings::default() }));
    run.copy(&[(CF_TEXT16, bytes16("first"))]);
    run.newest(1);
    hotkey();
    let window = history_window().unwrap();
    let before = place(window);
    close_list();
    wait(3_000);
    until("the idle window to exit", || (unsafe { IsWindow(window) } == 0).then_some(()));

    run.copy(&[(CF_TEXT16, bytes16("second"))]);
    run.newest(2);
    // The first key can arrive as soon as the relaunched picker takes focus.
    focus_list(&[VK_LWIN, b'V' as u16]);
    chord(&[VK_DOWN]);
    let after = place(history_window().unwrap());
    assert_eq!((after.left, after.top, after.right, after.bottom), (before.left, before.top, before.right, before.bottom));
    chord(&[VK_RETURN]);
    until("the earlier clip", || (read(run.owner, CF_TEXT16)? == bytes16("first")).then_some(()));
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn copies_are_kept_and_put_back() {
    let run = Running::start(None);
    until("the window on the first run", history_window);
    press_in_window(&[VK_ESCAPE]);
    let text = format!("Mañana, {}", "👩‍👩‍👧");
    let html = b"Version:0.9\r\nStartHTML:0\r\n<b>hi</b>".to_vec();

    // Text, with its formatting.
    run.copy(&[(CF_TEXT16, bytes16(&text)), (format("HTML Format"), html.clone())]);
    let kept = run.newest(1);
    assert_eq!(kept.kind, Kind::Text);
    assert_eq!(kept.text, text);
    assert_eq!(kept.formats[0], ("text".to_owned(), text.clone().into_bytes()));
    assert_eq!(kept.formats[1].0, "HTML Format");
    assert!(kept.formats[1].1.starts_with(&html));

    // Passwords, by each of the three markers.
    for marker in ["ExcludeClipboardContentFromMonitorProcessing", "Clipboard Viewer Ignore", "CanIncludeInClipboardHistory"] {
        run.copy(&[(CF_TEXT16, bytes16("hunter2")), (format(marker), vec![0; 4])]);
        std::thread::sleep(Duration::from_millis(100));
    }

    // Files.
    let head = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, fWide: 1, ..Default::default() };
    let mut files = unsafe { std::slice::from_raw_parts((&raw const head).cast::<u8>(), size_of::<DROPFILES>()) }.to_vec();
    files.extend(bytes16("C:\\Users\\Público\\a b.txt"));
    files.extend(bytes16("D:\\folder"));
    files.extend([0; 2]);
    run.copy(&[(CF_FILES, files.clone())]);
    let kept = run.newest(2);
    assert_eq!((kept.kind, kept.size), (Kind::Files, (2, 0)));
    assert!(kept.text.starts_with("a b.txt, folder / C:"), "{}", kept.text);
    assert_eq!(kept.formats, [("files".to_owned(), "C:\\Users\\Público\\a b.txt\nD:\\folder".to_owned().into_bytes())]);

    // A picture two pixels wide: red, then blue.
    let head = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: 2,
        biHeight: 1,
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    let mut picture = unsafe { std::slice::from_raw_parts((&raw const head).cast::<u8>(), size_of::<BITMAPINFOHEADER>()) }.to_vec();
    picture.extend([0, 0, 255, 0, 255, 0, 0, 0]);
    run.copy(&[(CF_DIB, picture)]);
    let kept = run.newest(3);
    assert_eq!((kept.kind, kept.size), (Kind::Image, (2, 1)));

    // Pick the picture, one below the text just copied.
    run.copy(&[(CF_TEXT16, bytes16("something else"))]);
    run.newest(4);
    run.press(&[VK_DOWN, VK_RETURN]);
    let png = until("the picture", || read(run.owner, format("PNG")));
    assert!(png.starts_with(b"\x89PNG"));
    let dib = read(run.owner, CF_DIB).unwrap();
    assert_eq!(dib[size_of::<BITMAPINFOHEADER>()..][..8], [0, 0, 255, 255, 255, 0, 0, 255]);
    assert!(clipboard(run.owner, || !unsafe { GetClipboardData(CF_BITMAP) }.is_null()));

    // Picking moved it to the top, so the files are third now and the text is last.
    run.moved_up(Kind::Image);
    run.press(&[VK_DOWN, VK_DOWN, VK_RETURN]);
    let put = until("the files", || read(run.owner, CF_FILES));
    assert!(put.starts_with(&files), "{put:?}");

    // The text comes back with its formatting, and nothing is kept twice.
    run.press(&[VK_NEXT, VK_RETURN]);
    assert_eq!(until("the text", || read(run.owner, CF_TEXT16)), bytes16(&text));
    assert!(read(run.owner, format("HTML Format")).unwrap().starts_with(&html));
    assert_eq!(run.moved_up(Kind::Text).formats.len(), 2);

    // Delete it. The first Escape answers the question with no, and the second closes the list.
    run.press(&[VK_DELETE, VK_ESCAPE, VK_ESCAPE]);
    wait(300);
    assert_eq!(run.newest(4).kind, Kind::Text);
    run.press(&[VK_DELETE, VK_RETURN, VK_ESCAPE]);
    assert_eq!(run.newest(3).kind, Kind::Files);
}

/// How much memory Clept's tray may have. Above it Windows says no by itself, as on a PC that has none left.
struct MemoryLimit(HANDLE);

impl MemoryLimit {
    fn new(run: &Running) -> MemoryLimit {
        unsafe {
            let job = CreateJobObjectW(null(), null());
            assert!(!job.is_null());
            assert_ne!(AssignProcessToJobObject(job, run.clept.as_raw_handle()), 0);
            MemoryLimit(job)
        }
    }

    /// In bytes, or None for no limit.
    fn set(&self, bytes: Option<usize>) {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        if let Some(bytes) = bytes {
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY;
            limits.ProcessMemoryLimit = bytes;
        }
        let size = size_of_val(&limits) as u32;
        let kind = JobObjectExtendedLimitInformation;
        assert_ne!(unsafe { SetInformationJobObject(self.0, kind, (&raw const limits).cast(), size) }, 0);
    }
}

impl Drop for MemoryLimit {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// A warning of Clept, whatever it says.
fn warning() -> Option<HWND> {
    // The class of every message box.
    Some(unsafe { FindWindowW(w!("#32770"), w!("Clept")) }).filter(|window| !window.is_null())
}

fn says(window: HWND, what: &str) -> bool {
    let mut part = null_mut();
    loop {
        // The icon and the text.
        part = unsafe { FindWindowExW(window, part, w!("Static"), null()) };
        if part.is_null() {
            return false;
        }
        let mut text = [0u16; 200];
        // Unlike GetWindowTextW this also asks another program.
        unsafe { SendMessageW(part, WM_GETTEXT, text.len(), text.as_mut_ptr() as LPARAM) };
        if text.starts_with(&utf16(what)) {
            return true;
        }
    }
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn an_item_without_memory_leaves_the_clipboard_as_it_was() {
    let mut run = Running::start(Some(Settings::default()));
    // 100 million pixels in one color, the most that Clept keeps. The file is small, and only the bitmap is big:
    // 200 MB as gray and alpha, which then grow to 400 MB.
    let mut picture = Vec::new();
    let mut encoder = png::Encoder::new(&mut picture, 10_000, 10_000);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::One);
    encoder.write_header().unwrap().write_image_data(&vec![0; 1_250 * 10_000]).unwrap();
    run.copy(&[(format("PNG"), picture)]);
    assert_eq!(run.newest(1).kind, Kind::Image);
    run.copy(&[(CF_TEXT16, bytes16("before"))]);
    assert_eq!(run.newest(2).kind, Kind::Text);
    let field = Field::new(50);
    let limit = MemoryLimit::new(&run);

    // Too little for the first block, and then enough for that one but not for its growth.
    for most in [150_000_000, 300_000_000] {
        field.to_front();
        hotkey();
        // The picture, and after it the text, which may not be pasted either.
        for key in [VK_DOWN, VK_TAB, VK_UP, VK_TAB] {
            chord(&[key]);
        }
        // For the small picture in the list.
        wait(1_000);
        let changes = unsafe { GetClipboardSequenceNumber() };
        limit.set(Some(most));
        chord(&[VK_RETURN]);
        let window = until("the warning", || {
            warning().filter(|&window| says(window, "Clept could not put this item on the clipboard."))
        });
        limit.set(None);
        unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
        until("the warning to close", || (unsafe { IsWindow(window) } == 0).then_some(()));
        // Longer than the pause between two items.
        wait(1_500);
        assert!(warning().is_none(), "it says so once");
        assert_eq!(unsafe { GetClipboardSequenceNumber() }, changes, "nothing touched the clipboard");
        assert_eq!(read(run.owner, CF_TEXT16).unwrap(), bytes16("before"));
        assert_eq!(field.text(), "");
        assert_eq!(run.newest(2).kind, Kind::Text, "nothing moved up");
        assert!(run.clept.try_wait().unwrap().is_none(), "Clept still runs");
    }

    // So it was the limit: without one the same picture goes on the clipboard.
    field.to_front();
    hotkey();
    chord(&[VK_DOWN]);
    chord(&[VK_RETURN]);
    until("the bitmap", || {
        let size = clipboard(run.owner, || unsafe { GlobalSize(GetClipboardData(CF_DIB)) });
        (size >= size_of::<BITMAPINFOHEADER>() + 400_000_000).then_some(())
    });
    until("the picture to move up", || (run.newest(2).kind == Kind::Image).then_some(()));
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn a_picked_item_is_pasted() {
    let run = Running::start(Some(Settings::default()));
    let html = (format("HTML Format"), b"<b>one</b>".to_vec());
    for (count, text) in ["three", "two", "one"].into_iter().enumerate() {
        run.copy(&[(CF_TEXT16, bytes16(text)), html.clone()]);
        run.newest(count + 1);
    }
    let field = Field::new(50);
    field.to_front();

    // The second shortcut can arrive before the display draws the Down arrow.
    // Repeat across frame boundaries. Every paste must go to the original field.
    for _ in 0..24 {
        hotkey();
        chord(&[VK_DOWN]);
        hotkey();
        chord(&[VK_RETURN]);
        field.expect("one");
    }

    // Several, in the order they were marked: one is on top, then two and three.
    hotkey();
    chord(&[VK_DOWN]);
    chord(&[VK_TAB]);
    chord(&[VK_UP]);
    chord(&[VK_UP]);
    chord(&[VK_TAB]);
    chord(&[VK_RETURN]);
    field.expect("two\r\none");
    // Both moved up, and what was pasted together is not kept as one.
    let kept = until("both to move up", || Some(run.newest(3)).filter(|clip| clip.text == "one").map(|_| run.kept()));
    assert_eq!(kept.iter().map(|clip| clip.text.as_str()).collect::<Vec<_>>(), ["one", "two", "three"]);

    // It waits until Shift is up, or this would be another key press.
    hotkey();
    keyboard(&[VK_SHIFT], false);
    chord(&[VK_RETURN]);
    wait(400);
    assert_eq!(field.text(), "");
    keyboard(&[VK_SHIFT], true);
    field.expect("one");
    assert_eq!(read(run.owner, format("HTML Format")), None);

    // The window the user came from is gone, so the item is only on the clipboard.
    let other = Field::new(500);
    field.to_front();
    hotkey();
    unsafe { ShowWindow(field.0, SW_HIDE) };
    chord(&[VK_DOWN]);
    chord(&[VK_RETURN]);
    until("the item on the clipboard", || (read(run.owner, CF_TEXT16)? == bytes16("two")).then_some(()));
    wait(1000);
    assert_eq!((field.text(), other.text()), (String::new(), String::new()));

    // Turned off in the settings, as the user does it.
    other.to_front();
    hotkey();
    open_settings();
    // The first press goes to the hotkey, and the others to what is below it.
    chord(&[VK_DOWN]);
    chord(&[VK_DOWN]);
    chord(&[VK_DOWN]);
    chord(&[VK_RETURN]);
    let file = run.dir.join("settings.txt");
    until("the setting to be saved", || (!Settings::load(&file).unwrap().unwrap().paste).then_some(()));
    close_settings();
    other.to_front();
    hotkey();
    chord(&[VK_DOWN]);
    chord(&[VK_DOWN]);
    chord(&[VK_RETURN]);
    until("the item on the clipboard", || (read(run.owner, CF_TEXT16)? == bytes16("three")).then_some(()));
    wait(1000);
    assert_eq!(other.text(), "");
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn delete_is_for_selected_search_text_first() {
    let run = Running::start(Some(Settings { ask_delete: false, ..Settings::default() }));
    for (count, text) in ["one", "two"].into_iter().enumerate() {
        run.copy(&[(CF_TEXT16, bytes16(text))]);
        run.newest(count + 1);
    }
    let field = Field::new(50);
    for keys in [&[VK_DELETE][..], &[VK_SHIFT, VK_BACK]] {
        field.to_front();
        hotkey();
        chord(&[b'O' as u16]);
        chord(&[b'N' as u16]);
        chord(&[VK_CONTROL, b'A' as u16]);
        chord(keys);
        wait(500);
        assert_eq!(run.count(), 2, "{keys:?} deleted a clip");
        // The search is empty, or "two" would not be in the list.
        chord(&[VK_RETURN]);
        field.expect("two");
    }
    // With nothing selected they delete the clip, and the search stays.
    for (left, keys) in [(1, &[VK_DELETE][..]), (0, &[VK_SHIFT, VK_BACK][..])] {
        field.to_front();
        hotkey();
        chord(&[b'O' as u16]);
        chord(keys);
        until("the clip to go", || (run.count() == left).then_some(()));
        close_list();
    }
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn the_list_opens_where_the_user_types() {
    // So every place here is in pixels, as it is in Clept.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let near = |list: i32, spot: i32| assert!((0..=10).contains(&(list - spot)), "the list at {list}, and the text at {spot}");
    let open = || {
        hotkey();
        let list = place(history_window().unwrap());
        close_list();
        list
    };
    let run = Running::start(Some(Settings::default()));
    let field = Field::new(50);
    field.to_front();
    chord(&[b'A' as u16]);
    wait(300);
    // Asks as another program could not: this thread owns the text cursor.
    let caret = || {
        let mut from = POINT::default();
        unsafe { GetCaretPos(&mut from) };
        unsafe { ClientToScreen(field.0, &mut from) };
        from
    };
    let (text, list) = (caret(), open());
    assert_eq!(list.left, text.x);
    assert!((15..=60).contains(&(list.top - text.y)), "the list at {}, and the text at {}", list.top, text.y);

    // Too low for the list, so it opens above.
    let mut work = RECT::default();
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut work).cast(), 0);
        SetWindowPos(field.0, null_mut(), work.right - 200, work.bottom - 300, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
        SetCursorPos(10, 10);
    }
    wait(300);
    let (text, list) = (caret(), open());
    near(text.y, list.bottom);
    assert_eq!(list.right, work.right);
    drop(field);

    // A window without a text cursor, and then the same one while its program hangs.
    let (say, said) = std::sync::mpsc::channel();
    let (hang, hangs) = std::sync::mpsc::channel::<()>();
    let other = std::thread::spawn(move || unsafe {
        // SS_NOTIFY lets it take the click that brings it to the front.
        let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE | 0x100;
        let window = CreateWindowExW(0, w!("STATIC"), w!(""), style, 700, 50, 400, 300, null_mut(), null_mut(), null_mut(), null());
        say.send(window as isize).unwrap();
        until("the word to hang", || hangs.try_recv().ok());
        std::thread::sleep(Duration::from_secs(4));
        DestroyWindow(window);
    });
    let window = said.recv().unwrap() as HWND;
    to_front(window);
    unsafe { SetCursorPos(300, 200) };
    let list = open();
    assert_eq!(list.left, 300);
    near(list.top, 200);
    to_front(window);
    hang.send(()).unwrap();
    wait(300);
    unsafe { SetCursorPos(310, 210) };
    let start = Instant::now();
    let list = open();
    assert!(start.elapsed() < Duration::from_secs(2), "the hanging program held up the list for {:?}", start.elapsed());
    assert_eq!(list.left, 310);
    near(list.top, 210);
    other.join().unwrap();
    drop(run);

    // Turned off, the text cursor counts for nothing.
    let _run = Running::start(Some(Settings { at_cursor: false, ..Settings::default() }));
    let field = Field::new(50);
    field.to_front();
    hotkey();
    let window = history_window().unwrap();
    let list = place(window);
    close_list();
    assert!((list.left + list.right - work.left - work.right).abs() <= 2, "not in the middle: {} to {}", list.left, list.right);
    // A window manager can move the hidden list without changing the saved size.
    let rect = |r: RECT| (r.left, r.top, r.right, r.bottom);
    assert_eq!(rect(open()), rect(list));
    assert_ne!(unsafe { SetWindowPos(window, null_mut(), 10, 10, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) }, 0);
    assert_ne!(rect(place(window)), rect(list));
    assert_eq!(rect(open()), rect(list));
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn a_history_in_memory_leaves_no_file() {
    let run = Running::start(Some(Settings { memory_only: true, skip_private: false, ..Settings::default() }));
    // Private ones are kept too, as the user chose that.
    run.copy(&[(CF_TEXT16, bytes16("hunter2")), (format("Clipboard Viewer Ignore"), vec![0; 4])]);
    wait(200);
    run.copy(&[(CF_TEXT16, bytes16("something else"))]);
    wait(200);
    run.press(&[VK_DOWN, VK_RETURN]);
    until("the item on the clipboard", || (read(run.owner, CF_TEXT16)? == bytes16("hunter2")).then_some(()));
    assert!(!run.dir.join("history").exists());
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn copies_from_an_ignored_program_are_not_kept() {
    let me = std::env::current_exe().unwrap().file_stem().unwrap().to_string_lossy().to_uppercase();
    // The name the user reads has no say in it.
    let ignored = vec![Program { file: me, name: "Another name".into() }];
    let mut settings = Settings { ignore_programs: true, ignored, ..Settings::default() };
    let run = Running::start(Some(settings.clone()));
    run.copy(&[(CF_TEXT16, bytes16("not this"))]);
    wait(300);
    assert!(run.kept().is_empty());
    drop(run);

    // The names stay in the settings when none is to be ignored.
    settings.ignore_programs = false;
    let run = Running::start(Some(settings));
    run.copy(&[(CF_TEXT16, bytes16("but this"))]);
    run.newest(1);
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn win_v_can_be_the_hotkey_or_not() {
    let alt_v = Settings { hotkey: Hotkey::parse("Alt+V").unwrap(), ..Settings::default() };
    let run = Running::start(Some(alt_v));
    run.copy(&[(CF_TEXT16, bytes16("first"))]);
    run.newest(1);
    let field = Field::new(50);
    field.to_front();
    open_with(&[VK_MENU, b'V' as u16]);
    let style = |window| unsafe { GetWindowLongW(window, GWL_EXSTYLE) as u32 };
    assert_eq!(style(history_window().unwrap()) & (WS_EX_TOOLWINDOW | WS_EX_APPWINDOW), WS_EX_TOOLWINDOW);
    assert_ne!(style(history_window().unwrap()) & WS_EX_LAYERED, 0);

    // The settings hear Win+V, though Windows keeps it from every window.
    open_settings();
    assert_eq!(style(settings_window().unwrap()) & WS_EX_TOOLWINDOW, 0);
    chord(&[VK_DOWN]);
    chord(&[VK_RETURN]);
    // The tray lets go of the old hotkey right before it takes Win+V.
    until("the old hotkey to be free", || (unsafe { RegisterHotKey(null_mut(), 1, MOD_ALT, b'V' as u32) } != 0).then_some(()));
    unsafe { UnregisterHotKey(null_mut(), 1) };
    wait(100);
    chord(&[VK_LWIN, b'V' as u16]);
    let file = run.dir.join("settings.txt");
    until("the hotkey to be saved", || (Settings::load(&file).unwrap().unwrap().hotkey == Hotkey::WIN_V).then_some(()));
    wait(500);
    assert_eq!(settings_window(), Some(unsafe { GetForegroundWindow() }));
    close_settings();

    // The Windows key alone would have opened the Start menu, and V alone would be in the field.
    field.to_front();
    hotkey();
    wait(500);
    assert_eq!(history_window(), Some(unsafe { GetForegroundWindow() }));
    chord(&[b'F' as u16]);
    chord(&[VK_RETURN]);
    field.expect("first");
    // Held down it is one press, and V is a letter again afterwards.
    keyboard(&[VK_LWIN], false);
    (0..5).for_each(|_| keyboard(&[b'V' as u16], false));
    keyboard(&[b'V' as u16, VK_LWIN], true);
    until("the list", history_window);
    wait(300);
    close_list();
    field.to_front();
    chord(&[b'V' as u16]);
    field.expect("v");
}
