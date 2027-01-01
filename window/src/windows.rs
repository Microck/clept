//! Presentation and memory use of the Windows list.

use std::mem::size_of_val;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use clept::picker::{Spot, win_fast_show};
use clept::store::Index;
use rune::text::fonts::{fallback::is_pictographic, system_fonts::{blobs, windows_fast_path}};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint};
use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows_sys::Win32::UI::Controls::SetWindowTheme;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, GWL_EXSTYLE, GWLP_WNDPROC, GetWindowLongPtrW, GetWindowRect, HWND_TOPMOST,
    IsIconic, IsWindowVisible, LWA_ALPHA, RegisterWindowMessageW, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOREDRAW,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_SETTINGCHANGE, WM_THEMECHANGED, WNDPROC, WS_EX_LAYERED,
};
use windows_sys::w;

static EMOJI: OnceLock<Option<rune::text::FontBlob>> = OnceLock::new();
static EMOJI_REGISTERED: AtomicBool = AtomicBool::new(false);
static PICKER_HWND: AtomicIsize = AtomicIsize::new(0);
static LAYERED: AtomicBool = AtomicBool::new(false);
static FAST_SHOW_MSG: AtomicU32 = AtomicU32::new(0);
static PREV_WNDPROC: AtomicIsize = AtomicIsize::new(0);
static FAST_REVEAL_READY: AtomicBool = AtomicBool::new(false);
static FAST_REVEAL_STATE: Mutex<Option<FastRevealState>> = Mutex::new(None);
static FAST_REVEALED: Mutex<Option<(i32, i32, Option<Spot>)>> = Mutex::new(None);

#[derive(Clone, Copy)]
pub struct FastRevealState {
    pub rect: [i32; 4],
    pub work: super::Area,
    pub scale: f64,
    pub at_cursor: bool,
    pub settings_size: (u16, u16),
    pub valid_until_ms: u64,
}

/// Keeps Windows' scheduler timer at 1 ms while the picker process is alive so DWM's wake-up
/// timer does not round up to a 15.6 ms system tick. The picker exits after 15 s idle, so idle
/// power and CPU stay untouched.
pub struct TimerResolution(bool);

pub fn high_res_timer() -> TimerResolution {
    TimerResolution(unsafe { timeBeginPeriod(1) } == 0)
}

impl Drop for TimerResolution {
    fn drop(&mut self) {
        if self.0 {
            unsafe { timeEndPeriod(1) };
        }
    }
}

/// Maps the first page's fallback font files into Rune's process-wide blob cache on the pipe
/// reader thread while Rune creates the native window on the main thread.
pub fn preload_first_page(index: &Index, height: f32) {
    let (mut emoji, mut kana, mut han, mut hangul) = (false, false, false, false);
    for (at, _) in super::first_page(index, height) {
        let preview = index.row(at).preview;
        if preview.is_ascii() {
            continue;
        }
        for ch in preview.chars() {
            emoji |= is_pictographic(ch);
            match ch {
                '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' => kana = true,
                '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' => han = true,
                '\u{AC00}'..='\u{D7AF}' => hangul = true,
                _ => {}
            }
        }
    }
    let dir = windows_fast_path::fonts_dir();
    if emoji {
        let _ = EMOJI.get_or_init(|| blobs::load_blob(&dir.join("seguiemj.ttf")));
    }
    let load_first = |files: &[&str]| {
        for file in files {
            if blobs::load_blob(&dir.join(file)).is_some() {
                break;
            }
        }
    };
    if kana {
        load_first(&["YuGothR.ttc", "YuGothM.ttc", "meiryo.ttc"]);
    } else if han {
        load_first(&["msyh.ttc", "msyh.ttf"]);
    }
    if hangul {
        load_first(&["malgun.ttf"]);
    }
}

/// Rune normally discovers the Windows emoji face after the first frame. If the
/// first page needs it, map the same system file before laying out those rows.
pub fn prepare_emoji(history: &super::History, tx: &mut rune::Tx) {
    if EMOJI_REGISTERED.load(Ordering::Relaxed) {
        return;
    }
    let font = if let Some(loaded) = EMOJI.get() {
        loaded.as_ref()
    } else {
        let mut page = super::first_page(&history.index, history.size.get().1);
        let needs_emoji = page.any(|(at, _)| {
            let preview = history.index.row(at).preview;
            !preview.is_ascii() && preview.chars().any(is_pictographic)
        });
        if !needs_emoji {
            return;
        }
        EMOJI
            .get_or_init(|| blobs::load_blob(&windows_fast_path::fonts_dir().join("seguiemj.ttf")))
            .as_ref()
    };
    EMOJI_REGISTERED.store(true, Ordering::Relaxed);
    if let Some(font) = font
        && let Some(family) = tx.add_static_font(font.as_ref()).first()
    {
        tx.set_emoji_family(Some(family));
    }
}

/// Rune keeps the list concealed until it has painted it. Let that first frame appear at once.
pub fn prepare_picker(window: &rune::WindowHandle) {
    let _ = window.with_raw_handle(|handle| {
        if let rune::raw_window_handle::RawWindowHandle::Win32(raw) = handle.as_raw() {
            let hwnd = raw.hwnd.get() as HWND;
            PICKER_HWND.store(raw.hwnd.get(), Ordering::Relaxed);
            let disabled = 1i32;
            unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                    (&raw const disabled).cast(),
                    size_of_val(&disabled) as u32,
                );
                // A change of style makes the theme measure the text of a title bar, which the list never
                // shows, and load the fonts for it. No theme has these names, so nothing is measured.
                SetWindowTheme(hwnd, w!(" "), w!(" "));
                // Give the CPU painter a retained GDI surface. The list is opaque.
                let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_LAYERED as isize);
                if SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) == 0 {
                    // A layered window with no alpha set would stay invisible.
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
                    LAYERED.store(false, Ordering::Relaxed);
                } else {
                    LAYERED.store(true, Ordering::Relaxed);
                }
                if PREV_WNDPROC.load(Ordering::Relaxed) == 0 {
                    let msg = RegisterWindowMessageW(w!("CleptFastShow"));
                    if msg != 0 {
                        FAST_SHOW_MSG.store(msg, Ordering::Relaxed);
                        let prev = SetWindowLongPtrW(
                            hwnd,
                            GWLP_WNDPROC,
                            fast_show_wnd_proc as *const () as isize,
                        );
                        PREV_WNDPROC.store(prev, Ordering::Release);
                    }
                }
            }
        }
    });
}

unsafe extern "system" fn fast_show_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let fast_msg = FAST_SHOW_MSG.load(Ordering::Relaxed);
    if fast_msg != 0 && msg == fast_msg {
        handle_fast_show(hwnd, wparam, lparam);
        return 0;
    }
    if matches!(msg, WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DPICHANGED | WM_DISPLAYCHANGE) {
        disarm_fast_reveal();
    }
    let prev = PREV_WNDPROC.load(Ordering::Acquire);
    if prev == 0 {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let prev_fn: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
        unsafe { std::mem::transmute(prev as usize) };
    unsafe { CallWindowProcW(WNDPROC::Some(prev_fn), hwnd, msg, wparam, lparam) }
}

fn handle_fast_show(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    if !FAST_REVEAL_READY.load(Ordering::Acquire) || !LAYERED.load(Ordering::Relaxed) {
        return;
    }
    if unsafe { IsWindowVisible(hwnd) != 0 || IsIconic(hwnd) != 0 } {
        return;
    }
    let state = {
        let mut guard = FAST_REVEAL_STATE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(state) = *guard else { return };
        if super::now_ms() >= state.valid_until_ms {
            *guard = None;
            FAST_REVEAL_READY.store(false, Ordering::Release);
            return;
        }
        state
    };
    let spot = win_fast_show::unpack(wparam, lparam);
    let spot_for_place = spot.filter(|_| state.at_cursor);
    let (work, scale) = if let Some(s) = spot_for_place {
        let ((left, top), (w, h)) = state.work;
        let mid_y = (s.top + s.bottom) / 2;
        if s.x >= left
            && s.x < left.saturating_add(i32::try_from(w).unwrap_or(i32::MAX))
            && mid_y >= top
            && mid_y < top.saturating_add(i32::try_from(h).unwrap_or(i32::MAX))
        {
            (state.work, state.scale)
        } else {
            let Some(found) = display_for_spot(Some(s)) else { return };
            if (found.1 as f32).to_bits() != (state.scale as f32).to_bits() {
                return;
            }
            found
        }
    } else {
        (state.work, state.scale)
    };
    let rect = super::place(spot_for_place, state.settings_size, work, scale);
    if rect[2] != state.rect[2] || rect[3] != state.rect[3] {
        return;
    }
    let mut current = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut current) } == 0 {
        return;
    }
    if current.right - current.left != rect[2] || current.bottom - current.top != rect[3] {
        return;
    }
    let moved = current.left != rect[0] || current.top != rect[1];
    let mut flags = SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOREDRAW | SWP_NOACTIVATE;
    if !moved {
        flags |= SWP_NOMOVE;
    }
    FAST_REVEAL_READY.store(false, Ordering::Release);
    *FAST_REVEAL_STATE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    unsafe {
        SetWindowPos(hwnd, HWND_TOPMOST, rect[0], rect[1], 0, 0, flags);
    }
    *FAST_REVEALED.lock().unwrap_or_else(|e| e.into_inner()) = Some((rect[0], rect[1], spot));
}

pub fn arm_fast_reveal(state: FastRevealState) {
    *FAST_REVEALED.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *FAST_REVEAL_STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(state);
    FAST_REVEAL_READY.store(true, Ordering::Release);
}

pub fn disarm_fast_reveal() {
    FAST_REVEAL_READY.store(false, Ordering::Release);
    *FAST_REVEAL_STATE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn take_fast_revealed() -> Option<(i32, i32, Option<Spot>)> {
    FAST_REVEALED.lock().unwrap_or_else(|e| e.into_inner()).take()
}

pub fn focus_picker() {
    let hwnd = PICKER_HWND.load(Ordering::Relaxed) as HWND;
    if !hwnd.is_null() {
        unsafe { SetForegroundWindow(hwnd) };
    }
}

pub fn promote_main_thread() {
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
}

pub fn display_for_rect(rect: [i32; 4]) -> Option<(super::Area, f64)> {
    display_for_point(POINT { x: rect[0] + rect[2] / 2, y: rect[1] + rect[3] / 2 })
}

pub fn is_layered() -> bool {
    LAYERED.load(Ordering::Relaxed) && PICKER_HWND.load(Ordering::Relaxed) != 0
}

pub fn is_window_visible() -> bool {
    let hwnd = PICKER_HWND.load(Ordering::Relaxed) as HWND;
    !hwnd.is_null() && unsafe { IsWindowVisible(hwnd) != 0 }
}

pub fn window_rect() -> Option<[i32; 4]> {
    let hwnd = PICKER_HWND.load(Ordering::Relaxed) as HWND;
    if hwnd.is_null() {
        return None;
    }
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return None;
    }
    Some([rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top])
}

/// Resolves the work area and DPI scale of the monitor containing `spot` (or the primary monitor)
/// directly without enumerating every display.
pub fn display_for_spot(spot: Option<Spot>) -> Option<(super::Area, f64)> {
    let pt = spot.map_or(POINT { x: 0, y: 0 }, |spot| POINT { x: spot.x, y: (spot.top + spot.bottom) / 2 });
    display_for_point(pt)
}

fn display_for_point(pt: POINT) -> Option<(super::Area, f64)> {
    let monitor = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY) };
    if monitor.is_null() {
        return None;
    }
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
    let scale = if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) } == 0 && dpi_x > 0 {
        f64::from(dpi_x) / 96.0
    } else {
        1.0
    };
    let work = info.rcWork;
    let width = u32::try_from(work.right.saturating_sub(work.left)).ok()?;
    let height = u32::try_from(work.bottom.saturating_sub(work.top)).ok()?;
    Some((((work.left, work.top), (width, height)), scale))
}

/// Hides the layered picker window directly so Windows keeps its painted redirection surface
/// and Rune keeps `Host::life` shown. Returns false when layered retention is unavailable.
pub fn hide_retained() -> bool {
    let hwnd = PICKER_HWND.load(Ordering::Relaxed) as HWND;
    if hwnd.is_null() || !LAYERED.load(Ordering::Relaxed) {
        return false;
    }
    if unsafe { IsWindowVisible(hwnd) != 0 } {
        unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
    true
}

pub fn promote_pipe_thread() {
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
}

/// Reveals the already-painted layered surface without cloaking or waiting for a redraw,
/// then focuses it.
pub fn show_retained(x: i32, y: i32, moved: bool) -> bool {
    let hwnd = PICKER_HWND.load(Ordering::Relaxed) as HWND;
    if hwnd.is_null() || !LAYERED.load(Ordering::Relaxed) {
        return false;
    }
    let mut flags = SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOREDRAW;
    if !moved {
        flags |= SWP_NOMOVE;
    }
    unsafe {
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, flags);
        SetForegroundWindow(hwnd);
    }
    true
}

/// Prefetches read-only system font files mapped into this process into the Windows standby
/// page cache in 4 MiB chunks at below-normal priority (zero private working-set cost).
///
/// Rune maps system fallback fonts lazily with `MapViewOfFile`. On cold OS disks, first-use
/// random 4 KiB page faults into `glyf`/`COLR`/`GSUB` tables can stall the UI thread for
/// seconds; sequential standby prefetching warms those mapped files off-thread after
/// measuring the first page discovers them.
pub fn prefetch_mapped_fonts() {
    use std::collections::HashSet;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::thread;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_MAPPED, MEMORY_BASIC_INFORMATION, PAGE_READONLY, PrefetchVirtualMemory,
        VirtualQuery, WIN32_MEMORY_RANGE_ENTRY,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn K32GetMappedFileNameW(
            hprocess: HANDLE,
            lpv: *const c_void,
            lpfilename: *mut u16,
            nsize: u32,
        ) -> u32;
    }

    const CHUNK_BYTES: usize = 4 * 1024 * 1024;

    let fonts_suffix = std::env::var("SystemRoot")
        .ok()
        .and_then(|root| root.split_once(':').map(|(_, rest)| rest.replace('/', "\\")))
        .filter(|rest| rest.starts_with('\\'))
        .map_or_else(
            || "\\windows\\fonts\\".to_owned(),
            |rest| format!("{}\\fonts\\", rest.trim_end_matches('\\').to_ascii_lowercase()),
        );

    let _ = thread::Builder::new().name("clept-font-prefetch".into()).spawn(move || {
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
        let process = unsafe { GetCurrentProcess() };
        let mut seen: HashSet<String> = HashSet::new();
        let mut name_buf = [0u16; 512];

        // Rune maps synchronous fallbacks during measurement and async fallbacks (CJK weights,
        // Segoe UI Emoji) shortly after. Re-scan briefly to catch late cold-disk mappings, then
        // exit so no idle thread stays alive.
        for delay_ms in [250u64, 750, 2000, 5000] {
            thread::sleep(Duration::from_millis(delay_ms));
            let mut addr = 0usize;
            let mut mbi = MEMORY_BASIC_INFORMATION::default();
            while unsafe {
                VirtualQuery(addr as *const c_void, &mut mbi, size_of::<MEMORY_BASIC_INFORMATION>())
            } != 0
            {
                let base = mbi.BaseAddress as usize;
                let size = mbi.RegionSize;
                let Some(next) = base.checked_add(size) else { break };
                if size == 0 || next <= addr {
                    break;
                }
                addr = next;

                if mbi.State != MEM_COMMIT || mbi.Type != MEM_MAPPED || mbi.Protect != PAGE_READONLY {
                    continue;
                }
                let len = unsafe {
                    K32GetMappedFileNameW(process, mbi.BaseAddress, name_buf.as_mut_ptr(), name_buf.len() as u32)
                } as usize;
                if len == 0 || len >= name_buf.len() {
                    continue;
                }
                let path = String::from_utf16_lossy(&name_buf[..len]).to_ascii_lowercase();
                if !path.contains(&fonts_suffix) || !seen.insert(path) {
                    continue;
                }

                let mut off = 0usize;
                while off < size {
                    if off > 0 {
                        thread::yield_now();
                    }
                    let take = (size - off).min(CHUNK_BYTES);
                    let entry = WIN32_MEMORY_RANGE_ENTRY {
                        VirtualAddress: (base + off) as *mut c_void,
                        NumberOfBytes: take,
                    };
                    unsafe {
                        let _ = PrefetchVirtualMemory(process, 1, &entry, 0);
                    }
                    off += take;
                }
            }
        }
    });
}
