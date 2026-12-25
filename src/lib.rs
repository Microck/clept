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

/// Prefetches read-only system font files mapped into this process into the Windows standby
/// page cache in 4 MiB chunks at below-normal priority (zero private working-set cost).
///
/// Rune maps system fallback fonts lazily with `MapViewOfFile`. On cold OS disks, first-use
/// random 4 KiB page faults into `glyf`/`COLR`/`GSUB` tables can stall the UI thread for
/// seconds; sequential standby prefetching warms those mapped files off-thread after
/// `Tx::prepare_text` discovers them.
#[cfg(windows)]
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

        // Rune maps synchronous fallbacks during `prepare_text` and async fallbacks (CJK weights,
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
