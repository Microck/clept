use clept::files::Secret;
use clept::store::{Clip, Index, Kind, Limits, ListCursor, Store};
use std::io::Read;
use std::time::Instant;
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
};

#[derive(Default)]
#[repr(C)]
struct Heap {
    blocks: u32,
    used: usize,
    high: usize,
    reserved: usize,
}
unsafe extern "C" {
    fn malloc_zone_statistics(zone: *mut std::ffi::c_void, stats: *mut Heap);
    fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
}
fn mark(stage: &str, started: Instant, size: usize) {
    let time = started.elapsed().as_micros();
    let mut heap = Heap::default();
    let mut info: libc::rusage_info_v0 = unsafe { std::mem::zeroed() };
    unsafe {
        malloc_zone_statistics(std::ptr::null_mut(), &mut heap);
        assert_eq!(
            libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V0, (&raw mut info).cast()),
            0
        );
    }
    println!(
        "{stage} {time} {size} {} {} {} {} {}",
        info.ri_phys_footprint, info.ri_resident_size, heap.used, heap.high, heap.reserved
    );
}
fn seed(dir: &Path, key: &Secret, count: usize, width: usize) {
    let scratch = dir.join("scratch");
    let item = Store::open(&scratch, key).unwrap();
    fs::create_dir(dir.join("clips")).unwrap();
    let limits = Limits {
        items: 1,
        bytes: 64 << 20,
        age_ms: 1u64 << 40,
    };
    for i in 1..count {
        let time = 1_000_000_000_u64 + i as u64;
        let name = format!("clips/{time:012x}.clip");
        let text = format!("Résumé {i:05} {}", "y".repeat(width));
        item.save(
            Clip {
                kind: Kind::Text,
                size: (0, 0),
                text: text.clone(),
                formats: vec![("text".into(), text.into_bytes())],
            },
            time,
            limits,
        )
        .unwrap();
        fs::rename(scratch.join(&name), dir.join(&name)).unwrap();
    }
    drop(item);
    fs::remove_dir_all(scratch).unwrap();
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, 640, 360);
        encoder.set_color(png::ColorType::Rgba);
        let pixels: Vec<u8> = (0..640 * 360)
            .flat_map(|i| [(i / 640) as u8, (i % 640) as u8, 178u8, 255u8])
            .collect();
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
    }
    let store = Store::open(dir, key).unwrap();
    store
        .save(
            Clip {
                kind: Kind::Image,
                size: (640, 360),
                text: String::new(),
                formats: vec![("png".into(), png)],
            },
            1_000_100_000,
            Limits {
                items: count as u64,
                ..limits
            },
        )
        .unwrap();
    let list = Index::from_bytes(store.list().unwrap());
    assert_eq!(list.matches().len(), count);
    let first = list.row(list.matches()[0]);
    assert_eq!(first.kind, Kind::Image);
    println!("{}", first.hash);
}
fn main() {
    assert_eq!(
        std::env::var("RUNNER_ENVIRONMENT").as_deref(),
        Ok("github-hosted")
    );
    let root = PathBuf::from(std::env::var_os("FIXTURE").unwrap());
    assert!(root.starts_with(std::env::var_os("RUNNER_TEMP").unwrap()));
    let mut key = Secret([0; 32]);
    std::io::stdin().read_exact(&mut key.0).unwrap();
    let mut args = std::env::args().skip(1);
    let count = args.next().unwrap().parse::<usize>().unwrap();
    let width = args.next().unwrap().parse::<usize>().unwrap();
    let dir = root.join(format!("{count}-{width}"));
    if !dir.exists() {
        seed(&dir, &key, count, width);
        return;
    }
    let hash = args.next().unwrap().parse::<u64>().unwrap();
    let mode = args.next().unwrap();
    let len = fs::metadata(dir.join("index")).unwrap().len() as usize;
    mark("start", Instant::now(), len);
    let start = Instant::now();
    let store = Store::open(&dir, &key).unwrap();
    mark("open", start, len);
    let list = || {
        let mut cursor = ListCursor::default();
        let start = Instant::now();
        let bytes = cursor.refresh(&store).unwrap().unwrap();
        let size = bytes.len();
        assert_eq!(size + 40, len);
        std::hint::black_box(&bytes);
        mark("loaded", start, size);
        drop(bytes);
        assert!(cursor.refresh(&store).unwrap().is_none());
        mark("released", start, size);
    };
    let previews = || {
        let start = Instant::now();
        for i in 0..21 {
            let image = store
                .with_image(hash, 1_000_100_000, false, |png| {
                    clept::preview::preview(png, (160, 56), || false).unwrap()
                })
                .unwrap();
            assert_eq!(image.size, (100, 56));
            std::hint::black_box(&image);
            if i == 0 {
                mark("preview", start, image.rgba.len());
            }
        }
        mark("repeated", start, 21);
    };
    match mode.as_str() {
        "same" => {
            list();
            previews();
        }
        "thread" => thread::scope(|s| {
            s.spawn(list).join().unwrap();
            s.spawn(previews).join().unwrap();
        }),
        "both" => thread::scope(|s| {
            s.spawn(list).join().unwrap();
            list();
            s.spawn(previews).join().unwrap();
        }),
        "reverse" => thread::scope(|s| {
            s.spawn(previews).join().unwrap();
            list();
        }),
        _ => unreachable!(),
    }
    mark("rest", Instant::now(), len);
    let start = Instant::now();
    let released = unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
    mark("relief", start, released);
    assert_eq!(
        Index::from_bytes(store.list().unwrap()).matches().len(),
        count
    );
}
