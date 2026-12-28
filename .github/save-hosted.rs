use clept::files::Secret;
use clept::store::{Clip, Index, Kind, Limits, Store};
use std::io::Read;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap();
    assert_eq!(
        std::env::var("RUNNER_ENVIRONMENT").as_deref(),
        Ok("github-hosted")
    );
    assert!(
        path == "memory"
            || std::path::Path::new(&path).starts_with(std::env::var_os("RUNNER_TEMP").unwrap())
    );
    let action = args.next().unwrap();
    let size = args.next().unwrap().parse::<usize>().unwrap();
    let extra = args.next().unwrap().parse::<usize>().unwrap();
    let n = args.next().unwrap().parse::<usize>().unwrap();
    let mut secret = Secret([0; 32]);
    std::io::stdin().read_exact(&mut secret.0).unwrap();
    let store = if path == "memory" {
        Store::memory()
    } else {
        Store::open(std::path::Path::new(&path), &secret).unwrap()
    };
    let image = size >= 20000;
    let build = || {
        let bytes: Vec<_> = (0..size)
            .map(|p| (((p * 71 + p / 813) % 92) + 33) as u8)
            .collect();
        let text = if image {
            String::new()
        } else {
            String::from_utf8(bytes[..size.min(Clip::TEXT_MAX)].to_owned()).unwrap()
        };
        let mut formats = vec![((if image { "png" } else { "text" }).into(), bytes)];
        if extra != 0 {
            formats.push(("html".into(), vec![123; extra]));
        }
        Clip {
            kind: if image { Kind::Image } else { Kind::Text },
            size: if image { (1920, 1080) } else { (0, 0) },
            text,
            formats,
        }
    };
    let mut times = vec![];
    if action == "write" {
        for i in 0..n {
            let item = build();
            let start = Instant::now();
            let time = (1 << 48) + i as u64;
            store
                .save(
                    &item,
                    time,
                    Limits {
                        items: 10,
                        bytes: 100_000_000,
                        age_ms: 1_000_000,
                    },
                )
                .unwrap();
            drop(item);
            times.push(start.elapsed().as_nanos());
        }
        #[cfg(windows)]
        let peak = unsafe {
            use windows_sys::Win32::System::{
                ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
                Threading::GetCurrentProcess,
            };
            let mut stats = PROCESS_MEMORY_COUNTERS::default();
            let size = std::mem::size_of_val(&stats) as u32;
            assert_ne!(
                K32GetProcessMemoryInfo(GetCurrentProcess(), &mut stats, size),
                0
            );
            stats.PeakWorkingSetSize / 1024
        };
        #[cfg(target_os = "macos")]
        let peak = unsafe {
            let mut stats: libc::rusage = std::mem::zeroed();
            assert_eq!(libc::getrusage(libc::RUSAGE_SELF, &mut stats), 0);
            stats.ru_maxrss / 1024
        };
        times.sort();
        println!("{peak} {} {}", times[n / 2], times[(95 * n) / 100]);
    }
    let index = Index::from_bytes(store.list().unwrap());
    assert_eq!(index.matches().len(), 1);
    let row = index.row(16);
    assert_eq!(row.time, (1 << 48) + n as u64 - 1);
    assert_eq!(store.read(row.hash).unwrap(), build());
}
