// ---- Everything above is tests/windows.rs with 3-desktop-test.patch, word for word. Below: what putting back costs, and what a refusal does. ----

use std::io::Write;

/// 2x3, red first: 1 2 3 4, 5 6 7 8 / 9 10 11 12, 13 14 15 0 / 17 18 19 255, 21 22 23 24.
const ALPHA: &str = "89504e470d0a1a0a0000000d4948445200000002000000030806000000b9eade8100000026494441547801011b00e4ff00010203040506070800090a0b0c0d0e0f0000111213ff151617180ee602084399fa3a0000000049454e44ae426082";
/// Its DIB by hand: the head, then the bottom row first and blue first.
const ALPHA_DIB: &str = "28000000020000000300000001002000000000000000000000000000000000000000000000000000\
                         131211ff171615180b0a090c0f0e0d000302010407060508";
/// In the middle of the pixels. The head is whole, and Clept looks at no more when it keeps a PNG.
const CUT: usize = 61;
/// 3 x 3 pixels in gray, 10 to 90, in the seven passes of an interlaced PNG. From the unit test of the candidate.
const INTERLACED: &str = "89504e470d0a1a0a0000000d4948445200000003000000030800000001\
                          0444daf50000001a49444154780101\
                          0f00f0ff000a001e00465a001400500028323c0b1d01c3d3133c290000000049454e44ae426082";
const NOT_PUT: &str = "Clept could not put this item on the clipboard.";
const BUSY: &str = "Another program is using the clipboard. Try again.";
/// How often the clipboard is held in one life of Clept.
const HOLDS: usize = 8;

/// PROCESS_MEMORY_COUNTERS_EX. windows-sys has it in a feature that Clept does not turn on, like all of these.
#[repr(C)]
#[derive(Default)]
struct Counters {
    size: u32,
    faults: u32,
    /// The seventh is the commit charge now, the eighth the highest since the process started.
    sizes: [usize; 9],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn K32GetProcessMemoryInfo(process: HANDLE, counters: *mut Counters, size: u32) -> BOOL;
    fn SetErrorMode(mode: u32) -> u32;
    fn CreateIoCompletionPort(file: HANDLE, port: HANDLE, key: usize, threads: u32) -> HANDLE;
    /// For a job, `about` is no pointer but the id of a process.
    fn GetQueuedCompletionStatus(port: HANDLE, message: *mut u32, key: *mut usize, about: *mut usize, ms: u32) -> BOOL;
}

/// Clept inherits this. SEM_FAILCRITICALERRORS and SEM_NOGPFAULTERRORBOX: a program that crashes ends at once,
/// with no window of Windows that waits for somebody.
fn no_crash_windows() {
    unsafe { SetErrorMode(1 | 2) };
}

/// The private commit of a process: now, and the highest in its life. Windows keeps both.
fn commit_of(process: HANDLE) -> Option<(usize, usize)> {
    let size = size_of::<Counters>() as u32;
    let mut counters = Counters { size, ..Default::default() };
    let known = unsafe { K32GetProcessMemoryInfo(process, &mut counters, size) } != 0;
    known.then_some((counters.sizes[6], counters.sizes[7]))
}

fn commit(run: &Running) -> (usize, usize) {
    commit_of(run.clept.as_raw_handle()).expect("the memory of the tray")
}

/// The same once it has stood still for 2 s.
fn still(run: &Running) -> (usize, usize) {
    let (mut last, mut since) = (commit(run).0, Instant::now());
    until("the memory to stand still", || {
        let now = commit(run);
        if now.0.abs_diff(last) > 1 << 20 {
            (last, since) = (now.0, Instant::now());
        }
        (since.elapsed() > Duration::from_secs(2)).then_some(now)
    })
}

/// Like until(), for what a wrong Clept may never do. The row has to be written then too.
fn within(ms: u64, mut ready: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        wait(5);
        if ready() {
            return true;
        }
    }
    false
}

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

/// A line for judge.py.
fn row(text: String) {
    let mut file = std::fs::OpenOptions::new().append(true).create(true).open(var("ROWS")).unwrap();
    writeln!(file, "{text}").unwrap();
}

fn unhex(text: &str) -> Vec<u8> {
    text.as_bytes().chunks(2).map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap()).collect()
}

/// FNV-1a. To compare two builds in the evidence. That the bytes are right is checked one by one.
fn sum(bytes: &[u8]) -> String {
    let sum = bytes.iter().fold(0xCBF2_9CE4_8422_2325u64, |sum, &byte| (sum ^ byte as u64).wrapping_mul(0x100_0000_01B3));
    format!("{sum:016x}")
}

/// A registered format by its name, as its number is another one in each session. Others by number.
fn name_of(format: u32) -> String {
    let mut name = [0u16; 256];
    let length = unsafe { GetClipboardFormatNameW(format, name.as_mut_ptr(), name.len() as i32) };
    if length > 0 { String::from_utf16_lossy(&name[..length as usize]) } else { format.to_string() }
}

fn cleptboard() -> HWND {
    unsafe { FindWindowExW(HWND_MESSAGE, null_mut(), w!("CleptClipboard"), null()) }
}

fn owned() -> bool {
    let clept = cleptboard();
    !clept.is_null() && unsafe { GetClipboardOwner() } == clept
}

/// After the step before, which ended its Clept: nothing of it may be found in place of the new one.
fn start(paste: bool) -> Running {
    assert_eq!(var("GITHUB_ACTIONS"), "true", "only for a machine that is thrown away");
    no_crash_windows();
    let gone = || unsafe { FindWindowW(w!("CleptTray"), null()) }.is_null() && cleptboard().is_null() && history_window().is_none();
    until("the last Clept to go", || gone().then_some(()));
    Running::start(Some(Settings { paste, at_cursor: false, ..Settings::default() }))
}

/// A new Clept on the same history: taking the pictures in is not in its numbers.
fn restart(run: &mut Running) {
    let first = run.clept.id();
    run.clept.kill().unwrap();
    run.clept.wait().unwrap();
    until("the first Clept to go", || (unsafe { FindWindowW(w!("CleptTray"), null()) }.is_null() && cleptboard().is_null()).then_some(()));
    run.clept = clept().env("CLEPT_DIR", &run.dir).spawn().unwrap();
    until("the second Clept", || (!unsafe { FindWindowW(w!("CleptTray"), null()) }.is_null() && !cleptboard().is_null()).then_some(()));
    assert_ne!(run.clept.id(), first);
    wait(200);
}

/// One press for the list alone, as press_in_window() does it. That one also waits until no window is called
/// "Clept", but a warning is called so too.
fn post_key(window: HWND, key: u16) {
    let moves = (key == VK_DOWN) as LPARAM;
    let about = 1 | (unsafe { MapVirtualKeyW(key as u32, MAPVK_VK_TO_VSC) } as LPARAM) << 16 | moves << 24;
    unsafe {
        PostMessageW(window, WM_KEYDOWN, key as WPARAM, about);
        PostMessageW(window, WM_KEYUP, key as WPARAM, about | 0xC000_0000);
    }
}

fn changes() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// Every wanted byte. GlobalSize may be more than was asked for, and Windows names no limit, so what
/// follows is not judged here. The sizes go to judge.py.
fn kept_as(clip: &Clip, wanted: &[(&str, Vec<u8>)]) -> bool {
    clip.formats.len() == wanted.len() && clip.formats.iter().zip(wanted).all(|(kept, wanted)| kept.0 == wanted.0 && kept.1.starts_with(&wanted.1))
}

struct Put {
    peak: usize,
    owner: bool,
    /// All, in the order of Windows, also those it makes itself.
    formats: Vec<String>,
    /// GlobalSize of each wanted one.
    sizes: Vec<usize>,
    /// Of what was read, as long as what is wanted.
    sums: Vec<String>,
    right: bool,
}

impl Put {
    fn json(&self) -> String {
        format!(r#""owner":{},"right":{},"formats":{:?},"sizes":{:?},"sums":{:?}"#, self.owner, self.right, self.formats, self.sizes, self.sums)
    }
}

/// What Clept put on the clipboard. The test owned it before, so its own copy cannot be the answer.
fn put(run: &Running, wanted: &[(u32, Vec<u8>)]) -> Put {
    until("Clept to own the clipboard", || owned().then_some(()));
    // It can be opened only after Clept has written everything and closed it.
    let (peak, owner, formats) = clipboard(run.owner, || (commit(run).1, owned(), listed()));
    // In the order that they were put there. What Windows makes from one may stand between them.
    let placed = formats.iter().filter(|format| wanted.iter().any(|(wanted, _)| wanted == *format));
    let mut right = placed.eq(wanted.iter().map(|(format, _)| format));
    let (mut sizes, mut sums) = (Vec::new(), Vec::new());
    for (format, bytes) in wanted {
        let found = read(run.owner, *format).unwrap_or_default();
        right &= found.starts_with(bytes);
        sizes.push(found.len());
        sums.push(sum(&found[..bytes.len().min(found.len())]));
    }
    // Nobody else may have written while the bytes were read.
    Put { peak, owner: owner && owned(), formats: formats.into_iter().map(name_of).collect(), sizes, sums, right }
}

/// The formats of the open clipboard.
fn listed() -> Vec<u32> {
    let next = |last: &u32| Some(unsafe { EnumClipboardFormats(*last) }).filter(|format| *format != 0);
    std::iter::successors(next(&0), next).collect()
}

#[test]
#[ignore = "for a machine that is thrown away"]
fn native_clean() {
    assert!(unsafe { FindWindowW(w!("CleptTray"), null()) }.is_null(), "a Clept is running");
    assert!(clept::key::load().unwrap().is_none(), "somebody used Clept here");
}

fn report(step: &str, case: &str, captured: bool, put: Put) {
    row(format!(r#"{{"step":"{step}","build":"{}","case":"{case}","captured":{captured},{}}}"#, var("BUILD"), put.json()));
}

#[test]
#[ignore = "for a machine that is thrown away"]
fn native_clips() {
    let run = start(false);
    let (png, html, rtf) = (format("PNG"), format("HTML Format"), format("Rich Text Format"));

    let alpha = unhex(ALPHA);
    run.copy(&[(png, alpha.clone())]);
    let captured = kept_as(&run.newest(1), &[("png", alpha.clone())]);
    run.press(&[VK_RETURN]);
    report("clips", "alpha", captured, put(&run, &[(png, alpha.clone()), (CF_DIB, unhex(ALPHA_DIB))]));

    let cut = alpha[..CUT].to_vec();
    run.copy(&[(png, cut.clone())]);
    let captured = kept_as(&run.newest(2), &[("png", cut.clone())]);
    run.press(&[VK_RETURN]);
    report("clips", "cut", captured, put(&run, &[(png, cut)]));

    // DROPFILES: where the paths start, a point, a flag, and that the paths are UTF-16.
    let paths = "C:\\Público\\a b.png\0D:\\folder\0\0";
    let files: Vec<u8> = [20u32, 0, 0, 0, 1].into_iter().flat_map(u32::to_le_bytes).chain(paths.encode_utf16().flat_map(u16::to_le_bytes)).collect();
    run.copy(&[(CF_FILES, files.clone())]);
    let captured = kept_as(&run.newest(3), &[("files", "C:\\Público\\a b.png\nD:\\folder".into())]);
    run.press(&[VK_RETURN]);
    report("clips", "files", captured, put(&run, &[(CF_FILES, files)]));

    let text = "Mañana 👩‍👩‍👧";
    let rich = [(CF_TEXT16, bytes16(text)), (html, b"Version:0.9\r\nStartHTML:0\r\n<b>hi</b>".to_vec()), (rtf, b"{\\rtf1 {\\b hi}}".to_vec())];
    let kept = [("text", text.into()), ("HTML Format", rich[1].1.clone()), ("Rich Text Format", rich[2].1.clone())];
    run.copy(&rich);
    let captured = kept_as(&run.newest(4), &kept);
    run.press(&[VK_RETURN]);
    report("clips", "rich", captured, put(&run, &rich));

    // Copied once more, so that the clipboard is the test's again. Clept keeps it once.
    run.copy(&rich);
    wait(500);
    let captured = kept_as(&run.newest(4), &kept);
    hotkey();
    keyboard(&[VK_SHIFT], false);
    chord(&[VK_RETURN]);
    keyboard(&[VK_SHIFT], true);
    report("clips", "plain", captured, put(&run, &rich[..1]));
}

fn encode(size: (u32, u32), color: png::ColorType, depth: png::BitDepth, palette: &[u8], trns: &[u8], frames: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, size.0, size.1);
    encoder.set_color(color);
    encoder.set_depth(depth);
    if !palette.is_empty() {
        encoder.set_palette(palette.to_vec());
    }
    if !trns.is_empty() {
        encoder.set_trns(trns.to_vec());
    }
    if frames.len() > 1 {
        encoder.set_animated(frames.len() as u32, 0).unwrap();
    }
    let mut writer = encoder.write_header().unwrap();
    for frame in frames {
        writer.write_image_data(frame).unwrap();
    }
    writer.finish().unwrap();
    out
}

/// CF_DIB from red, green, blue and alpha at each place, with the top row first.
fn dib(size: (u32, u32), rgba: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity(40 + size.0 as usize * size.1 as usize * 4);
    out.extend([40, size.0, size.1, 1 | 32 << 16, 0, 0, 0, 0, 0, 0].into_iter().flat_map(u32::to_le_bytes));
    for y in (0..size.1).rev() {
        out.extend((0..size.0).flat_map(|x| {
            let [red, green, blue, alpha] = rgba(x, y);
            [blue, green, red, alpha]
        }));
    }
    out
}

/// One small picture of each kind that a PNG can be, with its pixels written out.
#[test]
#[ignore = "for a machine that is thrown away"]
fn native_kinds() {
    use png::{BitDepth::*, ColorType::*};
    let gray = |value: u8| [value, value, value, 255];
    let nine: Vec<u8> = (1..=9).map(|at| at * 10).collect();
    let nine_gray: Vec<[u8; 4]> = nine.iter().map(|&value| gray(value)).collect();
    let colors = vec![[10, 20, 30, 255], [40, 50, 60, 255], [70, 80, 90, 255]];
    let cases: Vec<(&str, (u32, u32), Vec<u8>, Vec<[u8; 4]>)> = vec![
        ("rgb", (1, 3), encode((1, 3), Rgb, Eight, &[], &[], &[&nine]), colors.clone()),
        (
            "rgba", (2, 2), encode((2, 2), Rgba, Eight, &[], &[], &[&(1..=16).collect::<Vec<u8>>()]),
            vec![[1, 2, 3, 4], [5, 6, 7, 8], [9, 10, 11, 12], [13, 14, 15, 16]],
        ),
        ("rgb16", (1, 1), encode((1, 1), Rgb, Sixteen, &[], &[], &[&[1, 99, 2, 99, 3, 99]]), vec![[1, 2, 3, 255]]),
        (
            "rgb-clear", (2, 1), encode((2, 1), Rgb, Eight, &[], &[0, 4, 0, 5, 0, 6], &[&[1, 2, 3, 4, 5, 6]]),
            vec![[1, 2, 3, 255], [4, 5, 6, 0]],
        ),
        (
            "palette", (3, 1), encode((3, 1), Indexed, Eight, &[1, 2, 3, 4, 5, 6], &[], &[&[1, 0, 1]]),
            vec![[4, 5, 6, 255], [1, 2, 3, 255], [4, 5, 6, 255]],
        ),
        (
            "palette-alpha", (3, 1), encode((3, 1), Indexed, Two, &[1, 2, 3, 4, 5, 6], &[7], &[&[0b0100_0100]]),
            vec![[4, 5, 6, 255], [1, 2, 3, 7], [4, 5, 6, 255]],
        ),
        ("gray", (3, 3), encode((3, 3), Grayscale, Eight, &[], &[], &[&nine]), nine_gray.clone()),
        ("gray-interlaced", (3, 3), unhex(INTERLACED), nine_gray),
        ("gray-alpha", (1, 2), encode((1, 2), GrayscaleAlpha, Eight, &[], &[], &[&[1, 2, 3, 4]]), vec![[1, 1, 1, 2], [3, 3, 3, 4]]),
        ("gray16-alpha", (1, 1), encode((1, 1), GrayscaleAlpha, Sixteen, &[], &[], &[&[1, 99, 2, 99]]), vec![[1, 1, 1, 2]]),
        (
            "gray1", (9, 1), encode((9, 1), Grayscale, One, &[], &[], &[&[0b1010_0000, 0b1000_0000]]),
            [255, 0, 255, 0, 0, 0, 0, 0, 255].map(gray).to_vec(),
        ),
        ("gray2", (5, 1), encode((5, 1), Grayscale, Two, &[], &[], &[&[0b0001_1011, 0b0100_0000]]), [0, 85, 170, 255, 85].map(gray).to_vec()),
        ("gray4", (3, 1), encode((3, 1), Grayscale, Four, &[], &[], &[&[0x07, 0xF0]]), [0, 119, 255].map(gray).to_vec()),
        ("gray-clear", (2, 1), encode((2, 1), Grayscale, Eight, &[], &[0, 20], &[&[10, 20]]), vec![gray(10), [20, 20, 20, 0]]),
        // Only the first picture counts.
        ("animated", (1, 3), encode((1, 3), Rgb, Eight, &[], &[], &[&nine, &[0; 9]]), colors),
    ];
    let run = start(false);
    let png = format("PNG");
    for (at, (case, size, file, pixels)) in cases.into_iter().enumerate() {
        run.copy(&[(png, file.clone())]);
        let captured = kept_as(&run.newest(at + 1), &[("png", file.clone())]);
        run.press(&[VK_RETURN]);
        let bitmap = dib(size, |x, y| pixels[(y * size.0 + x) as usize]);
        report("kinds", case, captured, put(&run, &[(png, file), (CF_DIB, bitmap)]));
    }
}

fn mix(n: u32) -> u32 {
    let n = (n ^ n >> 15).wrapping_mul(0x2C1B_3C6D);
    n ^ n >> 12
}

fn size_of_look(look: &str) -> (u32, u32) {
    if ["big", "broken"].contains(&look) { (10_000, 10_000) } else { (3840, 2160) }
}

/// Red, green, blue and alpha at a place. Dense and flat are the pictures of the earlier runs.
fn pixel(look: &str, x: u32, y: u32) -> [u8; 4] {
    match look {
        "dense" => {
            let [red, green, blue, _] = mix(mix(x.wrapping_mul(0x9E37_79B1) ^ y).wrapping_add(y.wrapping_mul(0x85EB_CA77))).to_le_bytes();
            [red, green, blue, 255]
        }
        "flat" => {
            let window = (x / 640 + y / 480 * 3) as u8;
            let ink = y % 24 > 8 && y % 24 < 20 && x % 640 < 500 && mix(x / 3 + y / 24 * 7919) % 5 < 2;
            if ink { [30, 30, window, 255] } else { [240, 241 - window, 250, 255] }
        }
        // Both change along a row and from row to row, so a pixel in a wrong place shows.
        "gray" | "broken" => {
            let value = (x / 16 + y / 9) as u8;
            [value, value, value, (x / 64 * 3) as u8 ^ (y / 32) as u8]
        }
        "big" => {
            let value = if (x / 9 + y / 7 * 3) % 5 < 2 { 255 } else { 0 };
            [value, value, value, 255]
        }
        _ => panic!("no such picture"),
    }
}

/// A row as the PNG has it.
fn packed(look: &str, y: u32) -> Vec<u8> {
    let row = (0..size_of_look(look).0).map(|x| pixel(look, x, y));
    match look {
        "gray" | "broken" => row.flat_map(|[value, _, _, alpha]| [value, alpha]).collect(),
        "big" => row.collect::<Vec<_>>().chunks(8).map(|eight| eight.iter().fold(0, |bits, pixel| bits << 1 | pixel[0] & 1)).collect(),
        _ => row.flat_map(|[red, green, blue, _]| [red, green, blue]).collect(),
    }
}

/// Once for all builds.
#[test]
#[ignore = "for a machine that is thrown away"]
fn native_pictures() {
    for look in ["flat", "dense", "gray", "big"] {
        let size = size_of_look(look);
        let file = std::fs::File::create_new(format!("{}/{look}.png", var("PICTURES"))).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), size.0, size.1);
        encoder.set_color(match look {
            "gray" => png::ColorType::GrayscaleAlpha,
            "big" => png::ColorType::Grayscale,
            _ => png::ColorType::Rgb,
        });
        if look == "big" {
            encoder.set_depth(png::BitDepth::One);
        }
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().unwrap();
        let mut stream = writer.stream_writer().unwrap();
        for y in 0..size.1 {
            stream.write_all(&packed(look, y)).unwrap();
        }
        stream.finish().unwrap();
    }
    // A picture of one row whose head says 10,000. The head's own checksum has to be right, or it is no picture at all.
    let mut broken = encode((10_000, 1), png::ColorType::GrayscaleAlpha, png::BitDepth::Eight, &[], &[], &[&packed("broken", 0)]);
    broken[20..24].copy_from_slice(&10_000u32.to_be_bytes());
    let checksum = !broken[12..29].iter().fold(!0u32, |sum, &byte| {
        (0..8).fold(sum ^ byte as u32, |sum, _| if sum & 1 == 1 { sum >> 1 ^ 0xEDB8_8320 } else { sum >> 1 })
    });
    broken[29..33].copy_from_slice(&checksum.to_be_bytes());
    std::fs::write(format!("{}/broken.png", var("PICTURES")), broken).unwrap();
}

fn picture(look: &str) -> Vec<u8> {
    std::fs::read(format!("{}/{look}.png", var("PICTURES"))).unwrap()
}

/// A window of the test, as only one that has a window may write to the clipboard.
fn owner_window() -> HWND {
    unsafe { CreateWindowExW(0, w!("STATIC"), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), null_mut(), null()) }
}

/// Without Clept: does Windows take the biggest bitmap at all? If not, nothing here says anything about Clept.
#[test]
#[ignore = "for a machine that is thrown away"]
fn native_big_put() {
    let owner = owner_window();
    let bytes = dib(size_of_look("big"), |x, y| pixel("big", x, y));
    // How far it got, and what Windows said at the first refusal.
    let (emptied, made, locked, taken, error) = clipboard(owner, || unsafe {
        // Only this makes the test the owner, so nothing below counts without it.
        if EmptyClipboard() == 0 {
            return (false, false, false, false, GetLastError());
        }
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if memory.is_null() {
            return (true, false, false, false, GetLastError());
        }
        // Until Windows has taken it, the block is the test's to free. The error is read before that.
        let start = GlobalLock(memory);
        if start.is_null() {
            let error = GetLastError();
            GlobalFree(memory);
            return (true, true, false, false, error);
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), start.cast(), bytes.len());
        GlobalUnlock(memory);
        if SetClipboardData(CF_DIB, memory).is_null() {
            let error = GetLastError();
            GlobalFree(memory);
            return (true, true, true, false, error);
        }
        (true, true, true, true, 0)
    });
    row(format!(
        r#"{{"step":"big-put","bytes":{},"emptied":{emptied},"made":{made},"locked":{locked},"taken":{taken},"error":{error}}}"#,
        bytes.len()
    ));
}

/// In another process than the one above, which is gone.
#[test]
#[ignore = "for a machine that is thrown away"]
fn native_big_read() {
    let owner = owner_window();
    let formats: Vec<String> = clipboard(owner, listed).into_iter().map(name_of).collect();
    let bytes = dib(size_of_look("big"), |x, y| pixel("big", x, y));
    let found = read(owner, CF_DIB).unwrap_or_default();
    let sum = sum(&found[..bytes.len().min(found.len())]);
    row(format!(r#"{{"step":"big-read","right":{},"formats":{formats:?},"size":{},"sum":"{sum}"}}"#, found.starts_with(&bytes), found.len()));
    clipboard(owner, || unsafe { EmptyClipboard() });
}

/// What Windows says about a job: the kind of message, the process, and when.
fn hear(port: HANDLE, since: Instant, heard: &mut Vec<[u128; 3]>) {
    let (mut message, mut key, mut process) = (0, 0, 0);
    while unsafe { GetQueuedCompletionStatus(port, &mut message, &mut key, &mut process, 0) } != 0 {
        heard.push([message as u128, process as u128, since.elapsed().as_millis()]);
    }
}

/// The processes in it. The first number holds two counts of 32 bits, and the second of them is that of the list.
fn members(job: &MemoryLimit) -> Vec<usize> {
    let mut list = [0usize; 65];
    let size = size_of_val(&list) as u32;
    assert_ne!(unsafe { QueryInformationJobObject(job.0, JobObjectBasicProcessIdList, list.as_mut_ptr().cast(), size, null_mut()) }, 0);
    list[1..=list[0] >> 32].to_vec()
}

/// The highest commit of any process while it was in the job. What was refused is not in it.
fn highest(job: &MemoryLimit) -> usize {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    let size = size_of_val(&limits) as u32;
    assert_ne!(unsafe { QueryInformationJobObject(job.0, JobObjectExtendedLimitInformation, (&raw mut limits).cast(), size, null_mut()) }, 0);
    limits.PeakProcessMemoryUsed
}

/// Windows refuses Clept memory while it prepares a picture. Nothing here expects one end or the other: it writes
/// down which one came, and judge.py knows which build has to end how.
#[test]
#[ignore = "for a machine that is thrown away"]
fn native_refusal() {
    let most: usize = var("LIMIT").parse().unwrap();
    let mut run = start(true);
    let png = format("PNG");
    let file = picture("big");
    let old = bytes16("before");
    run.copy(&[(png, file.clone())]);
    let captured = kept_as(&run.newest(1), &[("png", file.clone())]);
    run.copy(&[(CF_TEXT16, old.clone())]);
    assert_eq!(run.newest(2).kind, Kind::Text);
    restart(&mut run);

    let field = Field::new(50);
    field.to_front();
    hotkey();
    let window = history_window().expect("the list");
    // The picture, and after it the text, which may not be pasted either.
    for key in [VK_DOWN, VK_TAB, VK_UP, VK_TAB] {
        chord(&[key]);
    }
    let (before, peak_before) = still(&run);
    let mut picker = 0;
    unsafe { GetWindowThreadProcessId(window, &mut picker) };

    // The picker runs already, so it does not get into the job as a child of the tray would.
    let job = MemoryLimit(unsafe { CreateJobObjectW(null(), null()) });
    let port = unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, null_mut(), 0, 1) };
    assert!(!job.0.is_null() && !port.is_null());
    let about = JOBOBJECT_ASSOCIATE_COMPLETION_PORT { CompletionKey: null_mut(), CompletionPort: port };
    let size = size_of_val(&about) as u32;
    assert_ne!(unsafe { SetInformationJobObject(job.0, JobObjectAssociateCompletionPortInformation, (&raw const about).cast(), size) }, 0);
    assert_ne!(unsafe { AssignProcessToJobObject(job.0, run.clept.as_raw_handle()) }, 0, "error {}", unsafe { GetLastError() });
    job.set(Some(most));
    let since = Instant::now();
    wait(500);
    let (mut early, mut late) = (Vec::new(), Vec::new());
    hear(port, since, &mut early);
    let job_before = members(&job);
    let number = changes();

    let enter = Instant::now();
    chord(&[VK_RETURN]);
    let (outcome, code, alert) = loop {
        wait(5);
        hear(port, enter, &mut late);
        if let Some(ended) = run.clept.try_wait().unwrap() {
            break ("ended", ended.code().unwrap_or(0) as u32, null_mut());
        }
        if let Some(alert) = warning().filter(|&window| says(window, NOT_PUT)) {
            break ("alert", 0, alert);
        }
        if enter.elapsed() > Duration::from_secs(15) {
            break ("neither", 0, null_mut());
        }
    };
    let ms = enter.elapsed().as_millis();
    let job_peak = highest(&job);
    // 0 when Windows no longer knows it. The job's number is there in any case.
    let peak = commit_of(run.clept.as_raw_handle()).map_or(0, |(_, peak)| peak);
    let job_after = members(&job);
    job.set(None);
    let mut alerts = warning().is_some() as u32;
    if !alert.is_null() {
        unsafe { PostMessageW(alert, WM_CLOSE, 0, 0) };
        within(5_000, || unsafe { IsWindow(alert) } == 0);
    }
    // Longer than the pause between two items. A second warning would be there by then.
    wait(1_500);
    hear(port, enter, &mut late);
    alerts += (!alert.is_null() && warning().is_some()) as u32;
    let same_number = changes() == number;
    let same_bytes = read(run.owner, CF_TEXT16) == Some(old);
    let empty_field = field.text().is_empty();
    let kinds = |run: &Running| run.kept().iter().map(|clip| clip.kind).collect::<Vec<_>>();
    let same_order = kinds(&run) == [Kind::Text, Kind::Image];
    let alive = run.clept.try_wait().unwrap().is_none();
    let after = if alive { still(&run).0 } else { 0 };
    let first = format!(
        r#"{{"step":"refusal","build":"{}","limit":{most},"n":{},"captured":{captured},"tray":{},"picker":{picker},"job_before":{job_before:?},"job_after":{job_after:?},"early":{early:?},"late":{late:?},"outcome":"{outcome}","code":{code},"ms":{ms},"before":{before},"peak_before":{peak_before},"peak":{peak},"job_peak":{job_peak},"after":{after},"alerts":{alerts},"same_number":{same_number},"same_bytes":{same_bytes},"empty_field":{empty_field},"same_order":{same_order},"alive":{alive}"#,
        var("BUILD"), file.len(), run.clept.id()
    );
    // In the log too, should what follows end the test.
    println!("{first}");

    // So it was the limit: without one the same tray puts the same picture back. Then the text, which shows that
    // this field gets what Clept pastes.
    let (mut restored, mut moved, mut pasted) = (false, false, false);
    if alive && outcome == "alert" {
        let bitmap = dib(size_of_look("big"), |x, y| pixel("big", x, y));
        field.to_front();
        hotkey();
        chord(&[VK_DOWN]);
        chord(&[VK_RETURN]);
        restored = within(15_000, owned) && put(&run, &[(png, file), (CF_DIB, bitmap)]).right;
        moved = within(5_000, || kinds(&run) == [Kind::Image, Kind::Text]);
        field.to_front();
        hotkey();
        chord(&[VK_DOWN]);
        chord(&[VK_RETURN]);
        pasted = within(15_000, || field.text() == "before");
    }
    row(format!(r#"{first},"restored":{restored},"moved":{moved},"pasted":{pasted}}}"#));
    unsafe { CloseHandle(port) };
}

/// The project's own test, from 3-desktop-test.patch. On B it has to fail.
#[test]
#[ignore = "for a machine that is thrown away"]
fn native_own_refusal() {
    no_crash_windows();
    an_item_without_memory_leaves_the_clipboard_as_it_was();
}

/// Another program has the clipboard open for all of Clept's tries, again and again.
#[test]
#[ignore = "for a machine that is thrown away"]
fn native_busy() {
    let mut run = start(false);
    let png = format("PNG");
    let file = picture("dense");
    let old = bytes16("before");
    run.copy(&[(png, file.clone())]);
    let captured = kept_as(&run.newest(1), &[("png", file.clone())]);
    run.copy(&[(CF_TEXT16, old.clone())]);
    assert_eq!(run.newest(2).kind, Kind::Text);
    restart(&mut run);
    let number = changes();
    let (mut commits, mut said) = (Vec::new(), 0);
    let pick = || {
        assert!(clept().status().unwrap().success());
        let window = until("the window", history_window);
        wait(500);
        post_key(window, VK_DOWN);
        post_key(window, VK_RETURN);
    };
    for _ in 0..HOLDS {
        // Opened by the test before Enter, and closed only after the warning.
        let alert = clipboard(run.owner, || {
            pick();
            until("the warning", warning)
        });
        said += within(2_000, || says(alert, BUSY)) as usize;
        unsafe { PostMessageW(alert, WM_CLOSE, 0, 0) };
        until("the warning to close", || (unsafe { IsWindow(alert) } == 0).then_some(()));
        commits.push(still(&run).0);
    }
    let untouched = changes() == number && read(run.owner, CF_TEXT16) == Some(old);
    pick();
    let put = put(&run, &[(png, file), (CF_DIB, dib(size_of_look("dense"), |x, y| pixel("dense", x, y)))]);
    row(format!(
        r#"{{"step":"busy","build":"{}","captured":{captured},"said":{said},"commits":{commits:?},"untouched":{untouched},{}}}"#,
        var("BUILD"), put.json()
    ));
}

#[test]
#[ignore = "for a machine that is thrown away"]
fn native_memory() {
    let look = var("LOOK");
    // The same picture for two copies of one program.
    let shown = if look == "noise" { "flat" } else { look.as_str() };
    let png = format("PNG");
    let text = "A few words";
    let (copied, kept): ((u32, Vec<u8>), (&str, Vec<u8>)) = if shown == "text" {
        ((CF_TEXT16, bytes16(text)), ("text", text.into()))
    } else {
        ((png, picture(shown)), ("png", picture(shown)))
    };
    let mut wanted = vec![copied];
    if !["text", "broken"].contains(&shown) {
        wanted.push((CF_DIB, dib(size_of_look(shown), |x, y| pixel(shown, x, y))));
    }

    let mut run = start(false);
    run.copy(&wanted[..1]);
    let clip = run.newest(1);
    let captured = kept_as(&clip, std::slice::from_ref(&kept));
    let n = clip.formats[0].1.len();
    restart(&mut run);

    // The list opens and gets its small picture. Then nothing may move any more.
    assert!(clept().status().unwrap().success());
    let window = until("the window", history_window);
    let (before, peak_before) = still(&run);
    let number = changes();
    let enter = Instant::now();
    post_key(window, VK_RETURN);
    until("the clipboard to change", || (changes() != number).then_some(()));
    let ms = enter.elapsed().as_millis();
    let put = put(&run, &wanted);
    let after = still(&run).0;
    row(format!(
        r#"{{"step":"memory","build":"{}","look":"{look}","pair":{},"file":{},"n":{n},"captured":{captured},"before":{before},"peak_before":{peak_before},"peak":{},"after":{after},"ms":{ms},{}}}"#,
        var("BUILD"), var("PAIR"), kept.1.len(), put.peak, put.json()
    ));
}
