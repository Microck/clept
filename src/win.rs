//! Clept on Windows: the tray icon, the hotkey and the menu. What it shares with other systems is in
//! src/tray.rs, which calls the public functions here.

pub mod caret;
pub mod clipboard;
mod formats;
mod hotkey;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering::Relaxed};

use clept::picker::{Page, Spot, ToTray, win_fast_show};
use clept::settings::{Hotkey, Program};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{BOOL, PCWSTR, w};

use crate::tray::{self, PAUSED, SKIP_NEXT, settings};

const CLASS: PCWSTR = w!("CleptTray");
/// Something the mouse did on the tray icon.
const TRAY: u32 = WM_APP + 1;
/// A second `clept` asks the running one for the window.
const SHOW: u32 = WM_APP + 2;
/// The window sent something that this thread has to do: a boxed ToTray.
const FROM_WINDOW: u32 = WM_APP + 3;

/// The tray's own window. Another thread may only post to it.
static WINDOW: OnceLock<isize> = OnceLock::new();
/// The window that was in front when the user pressed the hotkey, or 0.
static CAME_FROM: AtomicIsize = AtomicIsize::new(0);
/// Explorer's message after it starts again, when every icon has to be added again.
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
/// Registered message for zero-pipe direct reveal of the retained picker window.
static FAST_SHOW_MSG: OnceLock<u32> = OnceLock::new();
/// Cached picker connection ID and HWND so warm reveals skip EnumWindows.
static PICKER_CONN: AtomicU64 = AtomicU64::new(0);
static PICKER_HWND: AtomicIsize = AtomicIsize::new(0);

fn text16(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// What the user calls it.
pub const COMPUTER: &str = "PC";

/// On top, as Windows may not let it have the keyboard, and it would open behind the list. Handles
/// messages while it is open, so no lock may be held.
pub fn alert(text: &str) {
    let style = MB_OK | MB_ICONWARNING | MB_SETFOREGROUND | MB_TOPMOST;
    unsafe { MessageBoxW(null_mut(), text16(text).as_ptr(), w!("Clept"), style) };
}

/// As with alert(), no lock may be held.
pub fn ask(text: &str) -> bool {
    let style = MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONWARNING | MB_SETFOREGROUND | MB_TOPMOST;
    unsafe { MessageBoxW(null_mut(), text16(text).as_ptr(), w!("Clept"), style) == IDOK }
}

pub fn run() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
    // Held until the process ends.
    unsafe { CreateMutexW(null(), 0, w!("Local\\Clept")) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return show_running();
    }
    // Windows does not copy the user's local data to other PCs.
    let Some(first_run) = tray::start(std::env::var_os("LOCALAPPDATA").map(PathBuf::from)) else { return };
    std::thread::spawn(clipboard::run);
    TASKBAR_CREATED.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    let hwnd = unsafe { window(CLASS, tray_proc, null_mut()) };
    WINDOW.get_or_init(|| hwnd as isize);
    caret::ask_browsers_early();
    if !tray::load() {
        return;
    }
    icon(hwnd, NIM_ADD);
    if tray::hotkey_works() && first_run {
        open_list(null_mut());
    }
    messages();
    icon(hwnd, NIM_DELETE);
}

fn show_running() {
    unsafe {
        let hwnd = FindWindowW(CLASS, null());
        if hwnd.is_null() {
            return;
        }
        let mut process = 0;
        GetWindowThreadProcessId(hwnd, &mut process);
        if process != 0 {
            AllowSetForegroundWindow(process);
        }
        PostMessageW(hwnd, SHOW, 0, 0);
    }
}

/// A window that is never shown. With HWND_MESSAGE as its parent it hears no broadcasts either.
unsafe fn window(class: PCWSTR, procedure: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT, parent: HWND) -> HWND {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: instance, lpszClassName: class, ..Default::default() };
        RegisterClassW(&class);
        CreateWindowExW(0, class.lpszClassName, w!("Clept"), 0, 0, 0, 0, 0, parent, null_mut(), instance, null())
    }
}

fn messages() {
    let mut message = MSG::default();
    unsafe {
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }
}

/// Number 2 in assets.rc, in the size the tray has. Windows keeps it, so asking again costs nothing.
fn tray_icon() -> HICON {
    unsafe {
        // Of the scaling now: only the monitor knows a new one when WM_DISPLAYCHANGE comes. The taskbar
        // follows later, and GetSystemMetrics keeps the scaling of when the user signed in.
        let (mut dpi, mut same) = (0, 0);
        GetDpiForMonitor(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
        let size = GetSystemMetricsForDpi(SM_CXSMICON, dpi);
        LoadImageW(GetModuleHandleW(null()), 2usize as PCWSTR, IMAGE_ICON, size, size, LR_SHARED)
    }
}

fn icon(hwnd: HWND, what: NOTIFY_ICON_MESSAGE) {
    let mut icon = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY,
        hIcon: tray_icon(),
        ..Default::default()
    };
    let tip = text16("Clept");
    icon.szTip[..tip.len()].copy_from_slice(&tip);
    unsafe { Shell_NotifyIconW(what, &icon) };
}

unsafe extern "system" fn tray_proc(hwnd: HWND, message: u32, wide: WPARAM, long: LPARAM) -> LRESULT {
    match (message, long as u32) {
        (WM_HOTKEY, _) if tray::records_hotkey() => {}
        (WM_HOTKEY, _) => open_list(unsafe { GetForegroundWindow() }),
        // Then nobody can say where the user was, so a picked item is only put on the clipboard.
        (SHOW, _) | (TRAY, WM_LBUTTONUP) => open_list(null_mut()),
        (TRAY, WM_RBUTTONUP) => menu(hwnd),
        (FROM_WINDOW, _) => tray::answer(wide as u64, *unsafe { Box::from_raw(long as *mut ToTray) }),
        // The scaling may have changed. Windows says that itself only to windows the user can see.
        (WM_DISPLAYCHANGE, _) => icon(hwnd, NIM_MODIFY),
        (other, _) if Some(&other) == TASKBAR_CREATED.get() => icon(hwnd, NIM_ADD),
        _ => return unsafe { DefWindowProcW(hwnd, message, wide, long) },
    }
    0
}

// ---- for tray.rs -----------------------------------------------------------------

/// `front` is the window the user types in, or null when nobody knows.
fn open_list(front: HWND) {
    // It can answer while the list is on its way to the window, so the user hardly waits for it.
    let caret = (!front.is_null() && tray::at_cursor()).then(|| caret::ask(front));
    tray::show(|picker| {
        // A second hotkey in the picker still belongs to the original window.
        let mut process = 0;
        if !front.is_null() {
            unsafe { GetWindowThreadProcessId(front, &mut process) };
        }
        if process != picker {
            CAME_FROM.store(front as isize, Relaxed);
        }
        // Of an HWND only 32 bits count, in 64-bit programs too.
        Page::List { spot: Some(caret.map_or_else(caret::pointer, caret::Asked::spot)), into: CAME_FROM.load(Relaxed) as i32 }
    });
}

/// Brings a message from the window to this thread, which hands it to tray::answer().
pub fn pass_on(connection: u64, message: ToTray) {
    let message = Box::into_raw(Box::new(message));
    if unsafe { PostMessageW(tray_window(), FROM_WINDOW, connection as WPARAM, message as LPARAM) } == 0 {
        drop(unsafe { Box::from_raw(message) });
    }
}

fn tray_window() -> HWND {
    *WINDOW.get().expect("run makes it before the window's process") as HWND
}

/// False when another program has it.
pub fn take_hotkey(hotkey: Hotkey) -> bool {
    hotkey::set(tray_window(), hotkey)
}

/// The window hears every hotkey but Win+V, so that one is taken while the user records a new one.
pub fn record_hotkey() {
    hotkey::set(tray_window(), Hotkey::WIN_V);
}

/// Windows lets only the program that got the key press hand over the keyboard. Over the Start menu it
/// refuses even that, so there the window opens without the keyboard.
pub fn hand_over_keyboard(process: u32) {
    unsafe { AllowSetForegroundWindow(process) };
}

fn find_picker_hwnd(process: u32) -> HWND {
    struct Search {
        process: u32,
        found: HWND,
    }
    unsafe extern "system" fn check(hwnd: HWND, state: LPARAM) -> BOOL {
        let search = unsafe { &mut *(state as *mut Search) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid != search.process {
            return 1;
        }
        let mut class = [0u16; 32];
        let len = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
        if len > 0 && class[..len as usize] == (*b"RuneWindow").map(u16::from) {
            search.found = hwnd;
            return 0;
        }
        1
    }
    let mut search = Search { process, found: null_mut() };
    unsafe { EnumWindows(Some(check), (&raw mut search) as LPARAM) };
    search.found
}

/// Posts a direct reveal message to the running picker's main thread so a clean retained surface
/// appears without waiting for the pipe reader thread or event-loop channel hop.
pub fn fast_show_picker(connection: u64, process: u32, spot: Option<Spot>) {
    let Some((wp, lp)) = win_fast_show::pack(spot) else { return };
    let msg = *FAST_SHOW_MSG.get_or_init(|| unsafe { RegisterWindowMessageW(text16(win_fast_show::MESSAGE_NAME).as_ptr()) });
    if msg == 0 {
        return;
    }
    let mut hwnd = if PICKER_CONN.load(Relaxed) == connection {
        PICKER_HWND.load(Relaxed) as HWND
    } else {
        null_mut()
    };
    if hwnd.is_null() || unsafe { IsWindow(hwnd) } == 0 {
        hwnd = find_picker_hwnd(process);
        if hwnd.is_null() {
            return;
        }
        PICKER_HWND.store(hwnd as isize, Relaxed);
        PICKER_CONN.store(connection, Relaxed);
    }
    unsafe { PostMessageW(hwnd, msg, wp, lp) };
}

pub fn open_file(file: &Path) {
    let file = text16(&file.to_string_lossy());
    unsafe { ShellExecuteW(null_mut(), w!("open"), file.as_ptr(), null(), null(), SW_SHOWNORMAL) };
}

/// Presses keys, or lets go of those with false. In one call, so nothing the user presses comes in
/// between.
fn send_keys(keys: &[(u16, bool)]) -> bool {
    let press = |&(key, down): &(u16, bool)| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                // Remote desktops and virtual machines read the key's place and not its name.
                wScan: unsafe { MapVirtualKeyW(key as u32, MAPVK_VK_TO_VSC) } as u16,
                dwFlags: if down { 0 } else { KEYEVENTF_KEYUP },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let keys: Vec<INPUT> = keys.iter().map(press).collect();
    unsafe { SendInput(keys.len() as u32, keys.as_ptr(), size_of::<INPUT>() as i32) == keys.len() as u32 }
}

// ---- other programs --------------------------------------------------------------

/// The file of a window's program.
fn program_of(hwnd: HWND) -> Option<PathBuf> {
    if hwnd.is_null() {
        return None;
    }
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    let found = unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(hwnd, &mut process);
        if process == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
        if handle.is_null() {
            return None;
        }
        let found = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut length);
        CloseHandle(handle);
        found
    };
    (found != 0).then(|| String::from_utf16_lossy(&path[..length as usize]).into())
}

/// Without .exe. This is how the settings know a program.
pub fn file_name(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

pub fn program(path: &Path) -> Program {
    let file = file_name(path);
    Program { name: description(path).unwrap_or_else(|| file.clone()), file }
}

/// The name a program's makers gave it, on one line, or None when they gave none.
fn description(path: &Path) -> Option<String> {
    let path = text16(&path.to_string_lossy());
    unsafe {
        let length = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
        let mut info = vec![0u8; length as usize];
        if length == 0 || GetFileVersionInfoW(path.as_ptr(), 0, length, info.as_mut_ptr().cast()) == 0 {
            return None;
        }
        // What it finds lies in `info`.
        let find = |what: &str| {
            let (mut at, mut length) = (null_mut(), 0);
            let found = VerQueryValueW(info.as_ptr().cast(), text16(what).as_ptr(), &mut at, &mut length) != 0;
            (found && !at.is_null() && length > 0).then_some((at as *const u16, length as usize))
        };
        // The texts are there once for each language, and Windows has already picked the user's file.
        let (language, length) = find(r"\VarFileInfo\Translation")?;
        if length < 4 {
            return None;
        }
        let (language, code_page) = (std::ptr::read_unaligned(language), std::ptr::read_unaligned(language.add(1)));
        let (name, length) = find(&format!(r"\StringFileInfo\{language:04x}{code_page:04x}\FileDescription"))?;
        let units: Vec<u16> = (0..length).map(|at| std::ptr::read_unaligned(name.add(at))).collect();
        let name = String::from_utf16_lossy(&units);
        let words: Vec<&str> = name.trim_end_matches('\0').split_whitespace().collect();
        (!words.is_empty()).then(|| words.join(" "))
    }
}

/// Programs with a window the user can see.
pub fn open_programs() -> BTreeSet<PathBuf> {
    unsafe extern "system" fn look(hwnd: HWND, found: LPARAM) -> BOOL {
        // Windows calls a program's window visible while the program sleeps, but cloaks it.
        let mut cloaked = 0u32;
        unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4) };
        let seen = unsafe { IsWindowVisible(hwnd) != 0 && GetWindowTextLengthW(hwnd) > 0 } && cloaked == 0;
        if seen && let Some(path) = program_of(hwnd).filter(|path| !file_name(path).starts_with("clept")) {
            unsafe { &mut *(found as *mut BTreeSet<PathBuf>) }.insert(path);
        }
        1
    }
    let mut found = BTreeSet::new();
    unsafe { EnumWindows(Some(look), &raw mut found as LPARAM) };
    found
}

// ---- the menu --------------------------------------------------------------------

fn menu(hwnd: HWND) {
    const OPEN: i32 = 1;
    const PAUSE: i32 = 2;
    const SKIP: i32 = 3;
    const CLEAR_RECENT: i32 = 4;
    const CLEAR: i32 = 5;
    const STARTUP: i32 = 6;
    const QUIT: i32 = 7;
    const SETTINGS: i32 = 8;
    let open = text16(&format!("&Open\t{}", settings().hotkey));
    let chosen = unsafe {
        let popup = CreatePopupMenu();
        let item = |id: i32, on: bool, label: PCWSTR| {
            AppendMenuW(popup, MF_STRING | if on { MF_CHECKED } else { MF_UNCHECKED }, id as usize, label);
        };
        // The letter after each & picks the item from the keyboard.
        item(OPEN, false, open.as_ptr());
        AppendMenuW(popup, MF_SEPARATOR, 0, null());
        item(PAUSE, PAUSED.load(Relaxed), w!("&Pause"));
        item(SKIP, SKIP_NEXT.load(Relaxed), w!("&Ignore next copy"));
        item(CLEAR_RECENT, false, w!("Clear &last 15 minutes..."));
        item(CLEAR, false, w!("&Clear history..."));
        AppendMenuW(popup, MF_SEPARATOR, 0, null());
        item(STARTUP, starts_with_windows(), w!("&Start with Windows"));
        item(SETTINGS, false, w!("S&ettings..."));
        item(QUIT, false, w!("&Quit"));
        SetMenuDefaultItem(popup, OPEN as u32, 0);
        let mut at = POINT::default();
        GetCursorPos(&mut at);
        // Without this the menu stays open when the user clicks elsewhere.
        SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(popup, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, at.x, at.y, 0, hwnd, null());
        DestroyMenu(popup);
        chosen
    };
    match chosen {
        OPEN => {
            CAME_FROM.store(0, Relaxed);
            open_list(null_mut());
        }
        SETTINGS => tray::show_settings(),
        PAUSE => drop(PAUSED.fetch_not(Relaxed)),
        SKIP => drop(SKIP_NEXT.fetch_not(Relaxed)),
        CLEAR_RECENT => tray::clear_recent(),
        CLEAR => tray::clear(),
        STARTUP => toggle_startup(),
        QUIT => unsafe { PostQuitMessage(0) },
        _ => {}
    }
}

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

fn startup_command() -> Vec<u16> {
    let program = std::env::current_exe().unwrap_or_default();
    text16(&format!("\"{}\"", program.display()))
}

/// Only when Windows would start this copy of the program.
fn starts_with_windows() -> bool {
    let expected = startup_command();
    let mut value = vec![0u16; expected.len()];
    let mut size = (value.len() * 2) as u32;
    let found = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Clept"), RRF_RT_REG_SZ, null_mut(), value.as_mut_ptr().cast(), &mut size)
    };
    found == 0 && value == expected
}

fn toggle_startup() {
    let command = startup_command();
    let result = unsafe {
        if starts_with_windows() {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Clept"))
        } else {
            let size = (command.len() * 2) as u32;
            RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Clept"), REG_SZ, command.as_ptr().cast(), size)
        }
    };
    if result != 0 {
        alert("Clept could not change whether it starts with Windows.");
    }
}
