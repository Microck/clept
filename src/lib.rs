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

// Temporary allocation and presentation probe for the isolated Windows job. Remove after profiling.
#[cfg(windows)]
pub mod trace {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use std::sync::LazyLock;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Count;
    #[global_allocator]
    static ALLOCATOR: Count = Count;
    static SIZES: [AtomicUsize; 33] = [const { AtomicUsize::new(0) }; 33];

    fn bucket(size: usize) -> &'static AtomicUsize {
        &SIZES[size.ilog2().min(32) as usize]
    }

    unsafe impl GlobalAlloc for Count {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let at = unsafe { System.alloc(layout) };
            if !at.is_null() { bucket(layout.size()).fetch_add(layout.size(), Relaxed); }
            at
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let at = unsafe { System.alloc_zeroed(layout) };
            if !at.is_null() { bucket(layout.size()).fetch_add(layout.size(), Relaxed); }
            at
        }
        unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
            bucket(layout.size()).fetch_sub(layout.size(), Relaxed);
            unsafe { System.dealloc(at, layout) }
        }
        unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            let p = unsafe { System.realloc(at, layout, size) };
            if !p.is_null() {
                bucket(layout.size()).fetch_sub(layout.size(), Relaxed);
                bucket(size).fetch_add(size, Relaxed);
            }
            p
        }
    }

    pub fn tick(what: &str) {
        static OUT: LazyLock<Option<std::fs::File>> = LazyLock::new(|| {
            let path = std::path::PathBuf::from(std::env::var_os("CLEPT_PROBE")?);
            std::fs::File::create(path.join(format!("cpu-{}.txt", std::process::id()))).ok()
        });
        if let Some(mut out) = OUT.as_ref() {
            let when = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_micros();
            let counts = SIZES.each_ref().map(|n| n.load(Relaxed));
            let _ = writeln!(out, "{} {} {} {:?}", when, what, counts.iter().sum::<usize>() / 1024, counts.map(|n|n/1024));
        }
    }
}
