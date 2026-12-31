// ---- Everything above is tests/windows.rs, word for word. Below: pictures and what putting them back costs. ----

use std::io::Write;
use std::os::windows::io::AsRawHandle;

/// 2x3, red first: 1 2 3 4, 5 6 7 8 / 9 10 11 12, 13 14 15 0 / 17 18 19 255, 21 22 23 24.
const ALPHA: &str = "89504e470d0a1a0a0000000d4948445200000002000000030806000000b9eade8100000026494441547801011b00e4ff00010203040506070800090a0b0c0d0e0f0000111213ff151617180ee602084399fa3a0000000049454e44ae426082";
/// Its DIB by hand: the head, then the bottom row first and blue first.
const ALPHA_DIB: &str = "28000000020000000300000001002000000000000000000000000000000000000000000000000000\
                         131211ff171615180b0a090c0f0e0d000302010407060508";
/// In the middle of the pixels. The head is whole, and Clept looks at no more when it keeps a PNG.
const CUT: usize = 61;
const SIDES: (u32, u32) = (3840, 2160);

/// PROCESS_MEMORY_COUNTERS_EX. windows-sys has it in a feature that Clept does not turn on.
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
}

/// The private commit of the tray's process: now, and the highest in its life. Windows keeps both.
fn commit(run: &Running) -> (usize, usize) {
    let size = size_of::<Counters>() as u32;
    let mut counters = Counters { size, ..Default::default() };
    assert_ne!(unsafe { K32GetProcessMemoryInfo(run.clept.as_raw_handle(), &mut counters, size) }, 0);
    (counters.sizes[6], counters.sizes[7])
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
fn start() -> Running {
    let gone = || unsafe { FindWindowW(w!("CleptTray"), null()) }.is_null() && cleptboard().is_null() && history_window().is_none();
    until("the last Clept to go", || gone().then_some(()));
    // Only the clipboard is looked at, so nothing depends on a window that takes the paste.
    Running::start(Some(Settings { paste: false, at_cursor: false, ..Settings::default() }))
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
    right: bool,
}

/// What Clept put on the clipboard. The test owned it before, so its own copy cannot be the answer.
fn put(run: &Running, wanted: &[(u32, Vec<u8>)]) -> Put {
    until("Clept to own the clipboard", || owned().then_some(()));
    // It can be opened only after Clept has written everything and closed it.
    let (peak, owner, formats) = clipboard(run.owner, || {
        let peak = commit(run).1;
        let next = |last: &u32| Some(unsafe { EnumClipboardFormats(*last) }).filter(|format| *format != 0);
        (peak, owned(), std::iter::successors(next(&0), next).collect::<Vec<_>>())
    });
    // In the order that they were put there. What Windows makes from one may stand between them.
    let placed = formats.iter().filter(|format| wanted.iter().any(|(wanted, _)| wanted == *format));
    let mut right = placed.eq(wanted.iter().map(|(format, _)| format));
    let mut sizes = Vec::new();
    for (format, bytes) in wanted {
        let found = read(run.owner, *format).unwrap_or_default();
        right &= found.starts_with(bytes);
        sizes.push(found.len());
    }
    // Nobody else may have written while the bytes were read.
    Put { peak, owner: owner && owned(), formats: formats.into_iter().map(name_of).collect(), sizes, right }
}

#[test]
#[ignore = "for a machine that is thrown away"]
fn native_clean() {
    assert!(unsafe { FindWindowW(w!("CleptTray"), null()) }.is_null(), "a Clept is running");
    assert!(clept::key::load().unwrap().is_none(), "somebody used Clept here");
}

#[test]
#[ignore = "for a machine that is thrown away"]
fn native_clips() {
    let run = start();
    let (png, html, rtf) = (format("PNG"), format("HTML Format"), format("Rich Text Format"));
    let report = |case: &str, captured: bool, put: Put| {
        row(format!(
            r#"{{"step":"clips","build":"{}","case":"{case}","captured":{captured},"owner":{},"right":{},"formats":{:?},"sizes":{:?}}}"#,
            var("BUILD"), put.owner, put.right, put.formats, put.sizes
        ));
    };

    let alpha = unhex(ALPHA);
    run.copy(&[(png, alpha.clone())]);
    let captured = kept_as(&run.newest(1), &[("png", alpha.clone())]);
    run.press(&[VK_RETURN]);
    report("alpha", captured, put(&run, &[(png, alpha.clone()), (CF_DIB, unhex(ALPHA_DIB))]));

    let cut = alpha[..CUT].to_vec();
    run.copy(&[(png, cut.clone())]);
    let captured = kept_as(&run.newest(2), &[("png", cut.clone())]);
    run.press(&[VK_RETURN]);
    report("cut", captured, put(&run, &[(png, cut)]));

    // DROPFILES: where the paths start, a point, a flag, and that the paths are UTF-16.
    let paths = "C:\\Público\\a b.png\0D:\\folder\0\0";
    let files: Vec<u8> = [20u32, 0, 0, 0, 1].into_iter().flat_map(u32::to_le_bytes).chain(paths.encode_utf16().flat_map(u16::to_le_bytes)).collect();
    run.copy(&[(CF_FILES, files.clone())]);
    let captured = kept_as(&run.newest(3), &[("files", "C:\\Público\\a b.png\nD:\\folder".into())]);
    run.press(&[VK_RETURN]);
    report("files", captured, put(&run, &[(CF_FILES, files)]));

    let text = "Mañana 👩‍👩‍👧";
    let rich = [(CF_TEXT16, bytes16(text)), (html, b"Version:0.9\r\nStartHTML:0\r\n<b>hi</b>".to_vec()), (rtf, b"{\\rtf1 {\\b hi}}".to_vec())];
    let kept = [("text", text.into()), ("HTML Format", rich[1].1.clone()), ("Rich Text Format", rich[2].1.clone())];
    run.copy(&rich);
    let captured = kept_as(&run.newest(4), &kept);
    run.press(&[VK_RETURN]);
    report("rich", captured, put(&run, &rich));

    // Copied once more, so that the clipboard is the test's again. Clept keeps it once.
    run.copy(&rich);
    wait(500);
    let captured = kept_as(&run.newest(4), &kept);
    hotkey();
    keyboard(&[VK_SHIFT], false);
    chord(&[VK_RETURN]);
    keyboard(&[VK_SHIFT], true);
    report("plain", captured, put(&run, &rich[..1]));
}

/// Red, green and blue at a place. The same pictures as in the earlier Linux runs.
fn pixel(look: &str, x: u32, y: u32) -> [u8; 3] {
    let mix = |n: u32| {
        let n = (n ^ n >> 15).wrapping_mul(0x2C1B_3C6D);
        n ^ n >> 12
    };
    match look {
        "dense" => {
            let [red, green, blue, _] = mix(mix(x.wrapping_mul(0x9E37_79B1) ^ y).wrapping_add(y.wrapping_mul(0x85EB_CA77))).to_le_bytes();
            [red, green, blue]
        }
        "flat" => {
            let window = (x / 640 + y / 480 * 3) as u8;
            let ink = y % 24 > 8 && y % 24 < 20 && x % 640 < 500 && mix(x / 3 + y / 24 * 7919) % 5 < 2;
            if ink { [30, 30, window] } else { [240, 241 - window, 250] }
        }
        _ => panic!("no such picture"),
    }
}

/// Once for both builds.
#[test]
#[ignore = "for a machine that is thrown away"]
fn native_pictures() {
    for look in ["flat", "dense"] {
        let file = std::fs::File::create_new(format!("{}/{look}.png", var("PICTURES"))).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), SIDES.0, SIDES.1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().unwrap();
        let mut stream = writer.stream_writer().unwrap();
        for y in 0..SIDES.1 {
            stream.write_all(&(0..SIDES.0).flat_map(|x| pixel(look, x, y)).collect::<Vec<_>>()).unwrap();
        }
        stream.finish().unwrap();
    }
}

#[test]
#[ignore = "for a machine that is thrown away"]
fn native_memory() {
    let look = var("LOOK");
    let original = std::fs::read(format!("{}/{look}.png", var("PICTURES"))).unwrap();
    let mut dib: Vec<u8> = [40, SIDES.0, SIDES.1, 1 | 32 << 16, 0, 0, 0, 0, 0, 0].into_iter().flat_map(u32::to_le_bytes).collect();
    for y in (0..SIDES.1).rev() {
        dib.extend((0..SIDES.0).flat_map(|x| {
            let [red, green, blue] = pixel(&look, x, y);
            [blue, green, red, 255]
        }));
    }

    let mut run = start();
    let png = format("PNG");
    run.copy(&[(png, original.clone())]);
    let kept = run.newest(1);
    let file = original.len();
    let captured = kept_as(&kept, &[("png", original)]);
    let kept = kept.formats.into_iter().next().unwrap().1;

    // A new Clept on the same history: taking the picture in is not in its numbers.
    let first = run.clept.id();
    run.clept.kill().unwrap();
    run.clept.wait().unwrap();
    until("the first Clept to go", || (unsafe { FindWindowW(w!("CleptTray"), null()) }.is_null() && cleptboard().is_null()).then_some(()));
    run.clept = clept().env("CLEPT_DIR", &run.dir).spawn().unwrap();
    until("the second Clept", || (!unsafe { FindWindowW(w!("CleptTray"), null()) }.is_null() && !cleptboard().is_null()).then_some(()));
    assert_ne!(run.clept.id(), first);
    wait(200);

    // The list opens and gets its small picture. Then nothing may move any more.
    assert!(clept().status().unwrap().success());
    until("the window", history_window);
    let (mut last, mut since) = (commit(&run).0, Instant::now());
    let (before, peak_before) = until("the memory to stand still", || {
        let now = commit(&run);
        if now.0.abs_diff(last) > 1 << 20 {
            (last, since) = (now.0, Instant::now());
        }
        (since.elapsed() > Duration::from_secs(2)).then_some(now)
    });
    press_in_window(&[VK_RETURN]);
    let n = kept.len();
    let put = put(&run, &[(png, kept), (CF_DIB, dib)]);
    row(format!(
        r#"{{"step":"memory","build":"{}","look":"{look}","pair":{},"file":{file},"n":{n},"captured":{captured},"owner":{},"right":{},"before":{before},"peak_before":{peak_before},"peak":{},"formats":{:?},"sizes":{:?}}}"#,
        var("BUILD"), var("PAIR"), put.owner, put.right, put.peak, put.formats, put.sizes
    ));
}
