//! Presentation and memory use of the Windows list.

use std::mem::size_of_val;
use std::sync::OnceLock;

use rune::text::fonts::{fallback::is_pictographic, system_fonts::{blobs, windows_fast_path}};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, LWA_ALPHA, SetLayeredWindowAttributes, SetWindowLongPtrW, WS_EX_LAYERED,
};

/// Rune normally discovers the Windows emoji face after the first frame. If the
/// first page needs it, map the same system file before laying out those rows.
pub fn prepare_emoji(history: &super::History, tx: &mut rune::Tx) {
    static EMOJI: OnceLock<Option<rune::text::FontBlob>> = OnceLock::new();
    if EMOJI.get().is_some() {
        return;
    }
    let mut page = super::first_page(&history.index, history.size.get().1);
    let needs_emoji = page.any(|(at, _)| {
        let preview = history.index.row(at).preview;
        !preview.is_ascii() && preview.chars().any(is_pictographic)
    });
    if needs_emoji
        && let Some(font) = EMOJI.get_or_init(|| blobs::load_blob(&windows_fast_path::fonts_dir().join("seguiemj.ttf")))
        && let Some(family) = tx.add_static_font(font.as_ref()).first()
    {
        tx.set_emoji_family(Some(family));
    }
}

/// Rune keeps the list concealed until it has painted it. Let that first frame appear at once.
pub fn prepare_picker(window: &rune::WindowHandle) {
    let _ = window.with_raw_handle(|handle| {
        if let rune::raw_window_handle::RawWindowHandle::Win32(raw) = handle.as_raw() {
            let hwnd = raw.hwnd.get() as _;
            // Unranked 2x2 experiment on one disposable desktop. Remove after dispatch.
            let mode = std::env::var("CLEPT_PRESENT_TRACE").unwrap_or_default();
            if mode == "direct" || mode == "both" {
                assert_ne!(unsafe { windows_sys::Win32::Graphics::Gdi::GdiSetBatchLimit(1) }, 0);
            }
            if mode == "client" || mode == "both" {
                use windows_sys::Win32::Graphics::Dwm::{DWMNCRP_DISABLED, DWMWA_NCRENDERING_POLICY};
                let policy = DWMNCRP_DISABLED;
                let hr = unsafe {
                    DwmSetWindowAttribute(hwnd, DWMWA_NCRENDERING_POLICY as u32, (&raw const policy).cast(), size_of_val(&policy) as u32)
                };
                assert_eq!(hr, 0);
            }
            let disabled = 1i32;
            unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                    (&raw const disabled).cast(),
                    size_of_val(&disabled) as u32,
                );
                // Give the CPU painter a retained GDI surface. The list is opaque.
                let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_LAYERED as isize);
                if SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) == 0 {
                    // A layered window with no alpha set would stay invisible.
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
                }
            }
        }
    });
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
