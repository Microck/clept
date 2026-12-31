// ---- Everything above is tests/windows.rs, word for word. Below: texts, files, and what putting them back costs. ----

use std::ffi::c_void;
use std::io::Write;
use std::os::windows::io::AsRawHandle;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const BIG: usize = 25_000_000;
/// The most that Clept reads from another program: UTF-16 and its zero, in bytes.
const ITEM_MAX: usize = 50_000_000;
/// Above the tray's commit before Enter. Reading the item takes N, or 2 N for a moment, and item and block take 3 N.
/// native_room shows the first, and native_refuse the second.
const ROOM: usize = 65_000_000;
const NOT_PUT: &str = "Clept could not put this item on the clipboard.";

/// PROCESS_MEMORY_COUNTERS_EX. windows-sys has this and the job objects in features that Clept does not turn on, and
/// Cargo.toml has to stay as it is.
#[repr(C)]
#[derive(Default)]
struct Counters {
    size: u32,
    faults: u32,
    /// The seventh is the commit charge now, the eighth the highest since the process started.
    sizes: [usize; 9],
}

/// JOBOBJECT_EXTENDED_LIMIT_INFORMATION on 64 bits.
#[repr(C)]
#[derive(Default)]
struct JobLimits {
    times: [i64; 2],
    flags: u32,
    working_set: [usize; 2],
    processes: u32,
    affinity: usize,
    priority: [u32; 2],
    counts: [u64; 6],
    process_memory: usize,
    job_memory: usize,
    peaks: [usize; 2],
}
const _: () = assert!(size_of::<JobLimits>() == 144);

/// JOBOBJECT_ASSOCIATE_COMPLETION_PORT.
#[repr(C)]
struct JobPort {
    key: *mut c_void,
    port: HANDLE,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn K32GetProcessMemoryInfo(process: HANDLE, counters: *mut Counters, size: u32) -> BOOL;
    fn CreateJobObjectW(security: *const c_void, name: *const u16) -> HANDLE;
    fn AssignProcessToJobObject(job: HANDLE, process: HANDLE) -> BOOL;
    fn SetInformationJobObject(job: HANDLE, class: i32, value: *const c_void, size: u32) -> BOOL;
    fn QueryInformationJobObject(job: HANDLE, class: i32, value: *mut c_void, size: u32, written: *mut u32) -> BOOL;
    fn CreateIoCompletionPort(file: HANDLE, port: HANDLE, key: usize, threads: u32) -> HANDLE;
    /// `about` is a pointer elsewhere. For a job it is the number of a process.
    fn GetQueuedCompletionStatus(port: HANDLE, message: *mut u32, key: *mut usize, about: *mut usize, ms: u32) -> BOOL;
    fn SetErrorMode(mode: u32) -> u32;
}

fn commit_of(process: HANDLE) -> (usize, usize) {
    let size = size_of::<Counters>() as u32;
    let mut counters = Counters { size, ..Default::default() };
    assert_ne!(unsafe { K32GetProcessMemoryInfo(process, &mut counters, size) }, 0);
    (counters.sizes[6], counters.sizes[7])
}

/// The private commit of the tray's process: now, and the highest in its life. Windows keeps both.
fn commit(run: &Running) -> (usize, usize) {
    commit_of(run.clept.as_raw_handle())
}

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

/// A line for judge.py.
fn row(text: String) {
    let mut file = std::fs::OpenOptions::new().append(true).create(true).open(var("ROWS")).unwrap();
    writeln!(file, "{text}").unwrap();
}

/// a to z and again, so that a text that is moved by a few letters is another text.
fn letters(count: usize) -> Vec<u8> {
    (0..count).map(|at| b'a' + (at % 26) as u8).collect()
}

/// Letters as Windows has them: two bytes each, and a zero after them. Made without the encoder that is tested.
fn wide(letters: &[u8]) -> Vec<u8> {
    let mut out = vec![0; letters.len() * 2 + 2];
    for (at, letter) in letters.iter().enumerate() {
        out[at * 2] = *letter;
    }
    out
}

/// Every byte, and no more of them.
fn same(found: &[u8], wanted: &[u8]) -> bool {
    found == wanted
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

fn changes() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

fn text_clip(text: Vec<u8>) -> Clip {
    let start = String::from_utf8(text[..text.len().min(Clip::TEXT_MAX)].to_vec()).unwrap();
    Clip { kind: Kind::Text, size: (0, 0), text: start, formats: vec![("text".to_owned(), text)] }
}

/// Only the clipboard is looked at, so nothing depends on a window that takes the paste.
fn no_paste() -> Settings {
    Settings { paste: false, at_cursor: false, ..Settings::default() }
}

/// A Clept that finds these clips in its history, the first one newest. They are saved as examples/seed.rs does it:
/// by Clept's own store, with its own key.
fn begin(settings: Settings, clips: Vec<Clip>) -> Running {
    let turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    // Of the step before, which ended its Clept: nothing of it may be found in place of the new one.
    let gone = || unsafe { FindWindowW(w!("CleptTray"), null()) }.is_null() && cleptboard().is_null() && history_window().is_none();
    until("the last Clept to go", || gone().then_some(()));
    let dir = std::env::temp_dir().join(format!("clept text {}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    settings.save(&dir.join("settings.txt")).unwrap();
    let secret = clept::key::load().unwrap().unwrap_or_else(|| clept::key::create().unwrap());
    let store = Store::open(&dir.join("history"), &secret).unwrap();
    let limits = clept::store::Limits { items: u64::MAX, bytes: u64::MAX, age_ms: u64::MAX };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    // The oldest first, as the store moves a clip that is not newer than the last one.
    for (at, clip) in clips.into_iter().enumerate().rev() {
        store.save(clip, now - (at as u64 + 1) * 1000, limits).unwrap();
    }
    drop(store);
    let clept = clept().env("CLEPT_DIR", &dir).spawn().unwrap();
    let owner = unsafe { CreateWindowExW(0, w!("STATIC"), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), null_mut(), null()) };
    // From here on a panic ends this Clept too.
    let run = Running { _turn: turn, clept, owner, dir };
    until("the tray", || (!unsafe { FindWindowW(w!("CleptTray"), null()) }.is_null() && !cleptboard().is_null()).then_some(()));
    // The listener is added right after the window is made.
    wait(200);
    run
}

/// The history as the list shows it.
fn order(run: &Running) -> Vec<u64> {
    let (_store, index) = run.history();
    index.search("").into_iter().map(|at| index.hash(at)).collect()
}

/// One press, sent to the list alone, as press_in_window() does it.
fn post(window: HWND, key: u16) {
    let about = 1 | (unsafe { MapVirtualKeyW(key as u32, MAPVK_VK_TO_VSC) } as LPARAM) << 16;
    let about = about | ((key == VK_DOWN) as LPARAM) << 24;
    unsafe {
        PostMessageW(window, WM_KEYDOWN, key as WPARAM, about);
        PostMessageW(window, WM_KEYUP, key as WPARAM, about | 0xC000_0000);
    }
}

/// Now and highest, once the first has moved by less than 1 MiB for 2 s.
fn stand_still(run: &Running) -> (usize, usize) {
    let (mut last, mut since) = (commit(run).0, Instant::now());
    until("the memory to stand still", || {
        let now = commit(run);
        if now.0.abs_diff(last) > 1 << 20 {
            (last, since) = (now.0, Instant::now());
        }
        (since.elapsed() > Duration::from_secs(2)).then_some(now)
    })
}

struct Answer {
    us: u128,
    before: usize,
    peak_before: usize,
    peak: usize,
    rest: usize,
    size: usize,
    owner: bool,
    right: bool,
}

impl Answer {
    fn keys(&self) -> String {
        let Answer { us, before, peak_before, peak, rest, size, owner, right } = self;
        format!(r#""us":{us},"before":{before},"peak_before":{peak_before},"peak":{peak},"rest":{rest},"size":{size},"owner":{owner},"right":{right}"#)
    }
}

/// Opens the list, goes down in it, and picks. The time runs from the posted Enter until this process can open the
/// clipboard after Clept has written to it.
/// The test may not own the clipboard here: Windows would ask its window first, which answers no messages meanwhile.
fn pick(run: &Running, downs: usize, still: bool, wanted: &[u8]) -> Answer {
    assert!(clept().status().unwrap().success());
    let window = until("the window", history_window);
    // Time for the list to be read again and drawn.
    wait(300);
    for _ in 0..downs {
        post(window, VK_DOWN);
    }
    let (before, peak_before) = if still { stand_still(run) } else { commit(run) };
    assert_ne!(unsafe { GetClipboardOwner() }, run.owner);
    let last = changes();
    let start = Instant::now();
    post(window, VK_RETURN);
    let us = loop {
        // Clept has it open from before the first change until after the last one.
        if changes() != last && owned() && unsafe { OpenClipboard(run.owner) } != 0 {
            let us = start.elapsed().as_micros();
            unsafe { CloseClipboard() };
            break us;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "Clept did not answer");
        std::hint::spin_loop();
    };
    let peak = commit(run).1;
    let found = read(run.owner, CF_TEXT16).unwrap_or_default();
    let (size, right) = (found.len(), same(&found, wanted));
    until("the window to hide", || history_window().is_none().then_some(()));
    wait(1_000);
    let rest = commit(run).0;
    // Nobody else may have written while the bytes were read.
    Answer { us, before, peak_before, peak, rest, size, owner: owned(), right }
}

struct Put {
    owner: bool,
    /// All, in the order of Windows, also those it makes itself.
    formats: Vec<String>,
    /// GlobalSize of each wanted one.
    sizes: Vec<usize>,
    right: bool,
}

impl Put {
    fn keys(&self) -> String {
        format!(r#""owner":{},"right":{},"formats":{:?},"sizes":{:?}"#, self.owner, self.right, self.formats, self.sizes)
    }
}

/// What Clept put on the clipboard. The test owned it before, so its own copy cannot be the answer.
fn put(run: &Running, wanted: &[(u32, Vec<u8>)]) -> Put {
    until("Clept to own the clipboard", || owned().then_some(()));
    // It can be opened only after Clept has written everything and closed it.
    let formats = clipboard(run.owner, || {
        let next = |last: &u32| Some(unsafe { EnumClipboardFormats(*last) }).filter(|format| *format != 0);
        std::iter::successors(next(&0), next).collect::<Vec<_>>()
    });
    let mut right = true;
    let mut sizes = Vec::new();
    for (format, bytes) in wanted {
        let found = read(run.owner, *format).unwrap_or_default();
        right &= same(&found, bytes);
        sizes.push(found.len());
    }
    Put { owner: owned(), formats: formats.into_iter().map(name_of).collect(), sizes, right }
}

#[test]
#[ignore = "for a machine that is thrown away"]
fn native_clean() {
    assert!(unsafe { FindWindowW(w!("CleptTray"), null()) }.is_null(), "a Clept is running");
    assert!(clept::key::load().unwrap().is_none(), "somebody used Clept here");
    // The ruler of all later steps has to refuse what is nearly right.
    let right = wide(&letters(BIG));
    assert_eq!(right.len(), ITEM_MAX + 2);
    assert!(same(&right, &wide(&letters(BIG))));
    let mut changed = right.clone();
    changed[BIG] ^= 1;
    let no_zero = &right[..right.len() - 2];
    let short = wide(&letters(BIG - 1));
    let long = [&right[..], &[0, 0]].concat();
    for (what, wrong) in [("a changed unit", &changed[..]), ("no zero", no_zero), ("one less", &short[..]), ("one more", &long[..])] {
        assert!(!same(wrong, &right), "{what} is taken for right");
    }
    row(r#"{"step":"clean","refused":4}"#.to_owned());
}

#[test]
#[ignore = "for a machine that is thrown away"]
fn native_clips() {
    let run = begin(no_paste(), Vec::new());
    let (html, rtf) = (format("HTML Format"), format("Rich Text Format"));
    let report = |case: &str, captured: bool, put: Put| {
        row(format!(r#"{{"step":"clips","arm":"{}","case":"{case}","captured":{captured},{}}}"#, var("ARM"), put.keys()));
    };
    let kept = |count: usize, wanted: &[(&str, Vec<u8>)]| {
        let clip = run.newest(count);
        clip.formats.len() == wanted.len() && clip.formats.iter().zip(wanted).all(|(kept, wanted)| kept.0 == wanted.0 && kept.1 == wanted.1)
    };

    let text = "Mañana 👩‍👩‍👧\r\n\u{10FFFF}\n\u{A0A}中 ";
    let copied = [(CF_TEXT16, bytes16(text))];
    run.copy(&copied);
    let captured = kept(1, &[("text", text.into())]);
    run.press(&[VK_RETURN]);
    report("text", captured, put(&run, &copied));

    // DROPFILES: where the paths start, a point, a flag, and that the paths are UTF-16.
    let paths = "C:\\Público\\a b.txt\0D:\\\u{10A}日本\\😀.png\0\0";
    let files: Vec<u8> = [20u32, 0, 0, 0, 1].into_iter().flat_map(u32::to_le_bytes).chain(paths.encode_utf16().flat_map(u16::to_le_bytes)).collect();
    let copied = [(CF_FILES, files)];
    run.copy(&copied);
    let captured = kept(2, &[("files", "C:\\Público\\a b.txt\nD:\\\u{10A}日本\\😀.png".into())]);
    run.press(&[VK_RETURN]);
    report("files", captured, put(&run, &copied));

    let text = "hi 👋";
    let rich = [(CF_TEXT16, bytes16(text)), (html, b"Version:0.9\r\nStartHTML:0\r\n<b>hi</b>".to_vec()), (rtf, b"{\\rtf1 {\\b hi}}".to_vec())];
    let wanted = [("text", text.into()), ("HTML Format", rich[1].1.clone()), ("Rich Text Format", rich[2].1.clone())];
    run.copy(&rich);
    let captured = kept(3, &wanted);
    run.press(&[VK_RETURN]);
    report("rich", captured, put(&run, &rich));

    // Copied once more, so that the clipboard is the test's again. Clept keeps it once.
    run.copy(&rich);
    wait(500);
    let captured = kept(3, &wanted);
    hotkey();
    keyboard(&[VK_SHIFT], false);
    chord(&[VK_RETURN]);
    keyboard(&[VK_SHIFT], true);
    report("plain", captured, put(&run, &rich[..1]));
}

/// The two sizes around the most that Clept takes from another program.
#[test]
#[ignore = "for a machine that is thrown away"]
fn native_limits() {
    let run = begin(no_paste(), Vec::new());
    let given = || clipboard(run.owner, || unsafe { GlobalSize(GetClipboardData(CF_TEXT16)) });
    let report = |case: &str, given: usize, kept: bool, put: Put| {
        row(format!(r#"{{"step":"limits","arm":"{}","case":"{case}","given":{given},"kept":{kept},{}}}"#, var("ARM"), put.keys()));
    };

    let most = letters(BIG - 1);
    let copied = [(CF_TEXT16, wide(&most))];
    run.copy(&copied);
    let size = given();
    let kept = run.newest(1).formats == [("text".to_owned(), most)];
    run.press(&[VK_RETURN]);
    report("most", size, kept, put(&run, &copied));
    wait(500);

    run.copy(&[(CF_TEXT16, wide(&letters(BIG)))]);
    let size = given();
    // Clept looks 30 ms after a copy, and 3 s are enough to save one of this size many times.
    wait(3_000);
    let after = [(CF_TEXT16, bytes16("after"))];
    run.copy(&after);
    until("the copy after it", || run.kept().iter().any(|clip| clip.text == "after").then_some(()));
    let kept = run.kept().iter().any(|clip| clip.formats[0].1.len() > BIG - 1);
    run.press(&[VK_RETURN]);
    report("above", size, kept, put(&run, &after));
}

#[test]
#[ignore = "for a machine that is thrown away"]
fn native_use() {
    let texts = [10, 4_096, BIG].map(letters);
    let run = begin(no_paste(), texts.iter().cloned().map(text_clip).collect());
    // A picked item moves to the top, so the next one is always as far down as it is in `texts`.
    for (at, text) in texts.iter().enumerate() {
        let answer = pick(&run, at, text.len() == BIG, &wide(text));
        row(format!(r#"{{"step":"use","arm":"{}","block":{},"letters":{},{}}}"#, var("ARM"), var("BLOCK"), text.len(), answer.keys()));
    }
}

#[test]
#[ignore = "for a machine that is thrown away"]
fn native_curve() {
    let text = letters(BIG);
    let wanted = wide(&text);
    let run = begin(no_paste(), vec![text_clip(text)]);
    let done = Arc::new(AtomicBool::new(false));
    let ended = done.clone();
    // A handle is only a number. The process is ended after the thread.
    let process = run.clept.as_raw_handle() as isize;
    let sampler = std::thread::spawn(move || {
        let (start, mut samples) = (Instant::now(), Vec::new());
        while !ended.load(Ordering::Relaxed) {
            samples.push((start.elapsed().as_micros(), commit_of(process as HANDLE).0));
            std::thread::sleep(Duration::from_millis(1));
        }
        samples
    });
    let answer = pick(&run, 0, true, &wanted);
    done.store(true, Ordering::Relaxed);
    let samples = sampler.join().unwrap();
    let (arm, pair) = (var("ARM"), var("BLOCK"));
    let lines: String = samples.iter().map(|(us, bytes)| format!("{us},{bytes}\n")).collect();
    std::fs::write(format!("{}/{pair}-{arm}.csv", var("CURVES")), lines).unwrap();
    row(format!(r#"{{"step":"curve","arm":"{arm}","block":{pair},"samples":{},{}}}"#, samples.len(), answer.keys()));
}

/// How much memory the tray may have: ROOM above what it has. Above it Windows says no by itself, as on a PC that has
/// none left. And all that Windows tells about it, as judge.py believes no refusal without that.
struct Limited {
    job: HANDLE,
    port: HANDLE,
    tray: u32,
    picker: u32,
    before: usize,
    peak_before: usize,
    members: Vec<usize>,
    /// Before Enter: message, process, milliseconds since the limit.
    early: Vec<[u128; 3]>,
    /// The same since Enter.
    late: Vec<[u128; 3]>,
    since: Instant,
}

impl Limited {
    /// With the list open: its process runs already, so it does not get into the job as a child of the tray.
    fn new(run: &Running, window: HWND, (before, peak_before): (usize, usize)) -> Limited {
        let mut picker = 0;
        unsafe { GetWindowThreadProcessId(window, &mut picker) };
        let job = unsafe { CreateJobObjectW(null(), null()) };
        let port = unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, null_mut(), 0, 1) };
        assert!(!job.is_null() && !port.is_null());
        let mut limited = Limited {
            job, port, tray: run.clept.id(), picker, before, peak_before, members: Vec::new(), early: Vec::new(), late: Vec::new(), since: Instant::now(),
        };
        // JobObjectAssociateCompletionPortInformation. Before the tray is in it, so that no message can be missed.
        limited.tell(7, &JobPort { key: null_mut(), port });
        limited.set(Some(before + ROOM));
        assert_ne!(unsafe { AssignProcessToJobObject(job, run.clept.as_raw_handle()) }, 0, "error {}", unsafe { GetLastError() });
        // What Windows refuses now has nothing to do with Enter.
        wait(500);
        limited.members = limited.processes();
        limited.hear();
        limited.early = std::mem::take(&mut limited.late);
        limited.since = Instant::now();
        limited
    }

    fn tell<T>(&self, class: i32, value: &T) {
        assert_ne!(unsafe { SetInformationJobObject(self.job, class, (&raw const *value).cast(), size_of::<T>() as u32) }, 0);
    }

    fn ask<T>(&self, class: i32, value: &mut T) {
        assert_ne!(unsafe { QueryInformationJobObject(self.job, class, (&raw mut *value).cast(), size_of::<T>() as u32, null_mut()) }, 0);
    }

    /// In bytes, or None for no limit. JobObjectExtendedLimitInformation and JOB_OBJECT_LIMIT_PROCESS_MEMORY.
    fn set(&self, bytes: Option<usize>) {
        self.tell(9, &JobLimits { flags: if bytes.is_some() { 0x100 } else { 0 }, process_memory: bytes.unwrap_or(0), ..Default::default() });
    }

    fn hear(&mut self) {
        let (mut message, mut key, mut process) = (0, 0, 0);
        while unsafe { GetQueuedCompletionStatus(self.port, &mut message, &mut key, &mut process, 0) } != 0 {
            self.late.push([message as u128, process as u128, self.since.elapsed().as_millis()]);
        }
    }

    /// JobObjectBasicProcessIdList. The first number holds two counts of 32 bits, and the second is that of the list.
    fn processes(&self) -> Vec<usize> {
        let mut list = [0usize; 65];
        self.ask(3, &mut list);
        list[1..=list[0] >> 32].to_vec()
    }

    /// Right after what was waited for: the time, who is in the job, and the highest commit of a process in it.
    fn seen(&mut self) -> String {
        self.hear();
        let ms = self.since.elapsed().as_millis();
        let mut limits = JobLimits::default();
        self.ask(9, &mut limits);
        format!(r#""ms":{ms},"job_peak":{},"job_after":{:?}"#, limits.peaks[0], self.processes())
    }

    fn keys(&self) -> String {
        let Limited { tray, picker, before, peak_before, members, early, late, .. } = self;
        format!(
            r#""tray":{tray},"picker":{picker},"job_before":{members:?},"early":{early:?},"late":{late:?},"before":{before},"peak_before":{peak_before},"limit":{}"#,
            before + ROOM
        )
    }
}

impl Drop for Limited {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.job) };
        unsafe { CloseHandle(self.port) };
    }
}

/// The control of native_refuse: under the same limit Clept can read an item of this size. It is the same item with
/// another format, which Clept hands over as it is. So its block takes N and not 2 N, and both fit.
#[test]
#[ignore = "for a machine that is thrown away"]
fn native_room() {
    let bytes = letters(BIG);
    let mut clip = text_clip(bytes.clone());
    clip.formats[0].0 = "HTML Format".into();
    let run = begin(no_paste(), vec![clip]);
    assert!(clept().status().unwrap().success());
    let window = until("the window", history_window);
    wait(300);
    let mut limited = Limited::new(&run, window, stand_still(&run));
    let last = changes();
    post(window, VK_RETURN);
    until("the item", || {
        limited.hear();
        (changes() != last && owned()).then_some(())
    });
    let seen = limited.seen();
    let peak = commit(&run).1;
    let put = put(&run, &[(format("HTML Format"), bytes)]);
    limited.hear();
    row(format!(r#"{{"step":"room","arm":"{}",{},{seen},"peak":{peak},{}}}"#, var("ARM"), limited.keys(), put.keys()));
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
#[ignore = "for a machine that is thrown away"]
fn native_refuse() {
    // SEM_FAILCRITICALERRORS and SEM_NOGPFAULTERRORBOX, which Clept inherits: when it ends by itself, no window of
    // Windows holds it up.
    unsafe { SetErrorMode(1 | 2) };
    let text = letters(BIG);
    let wanted = wide(&text);
    let path = "C:\\second.txt";
    let files = Clip { kind: Kind::Files, size: (1, 0), text: path.into(), formats: vec![("files".into(), path.into())] };
    // Automatic paste is on.
    let mut run = begin(Settings { at_cursor: false, ..Settings::default() }, vec![text_clip(text), files]);
    run.copy(&[(CF_TEXT16, bytes16("before"))]);
    assert_eq!(run.newest(3).text, "before");
    let field = Field::new(50);
    // EM_SETLIMITTEXT, as the big text is pasted here in the end. Windows cuts it.
    unsafe { SendMessageW(field.0, 0xC5, 900, 0) };

    // So a paste would be seen.
    field.to_front();
    hotkey();
    chord(&[VK_RETURN]);
    field.expect("before");
    wait(500);
    let first = order(&run);
    assert_eq!(first.len(), 3);

    // The big text and then the files. Tab marks one and goes down.
    field.to_front();
    hotkey();
    for key in [VK_DOWN, VK_TAB, VK_TAB] {
        chord(&[key]);
    }
    let still = stand_still(&run);
    let last = changes();
    let mut limited = Limited::new(&run, history_window().expect("the list"), still);
    chord(&[VK_RETURN]);

    let (ended, warned) = loop {
        wait(5);
        limited.hear();
        if let Some(status) = run.clept.try_wait().unwrap() {
            break (status.code(), None);
        }
        if let Some(window) = warning() {
            break (None, Some(window));
        }
        assert_eq!(changes(), last, "the limit stopped nothing");
        assert!(limited.since.elapsed() < Duration::from_secs(60), "neither a warning nor the end of Clept");
    };
    let seen = limited.seen();
    // 0 for a tray that is gone. The job still has its number.
    let (mut peak, mut right_words, mut warnings) = (0, false, 0);
    if let Some(window) = warned {
        peak = commit(&run).1;
        // The window is there a moment before its text.
        let words = Instant::now();
        while !right_words && words.elapsed() < Duration::from_secs(2) {
            right_words = says(window, NOT_PUT);
            wait(5);
        }
        warnings = 1;
        limited.set(None);
        unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
        until("the warning to close", || (unsafe { IsWindow(window) } == 0).then_some(()));
    }
    // Longer than the pause between two items.
    let after = Instant::now();
    while after.elapsed() < Duration::from_secs(2) {
        wait(5);
        if let Some(window) = warning() {
            warnings += 1;
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            until("one more warning to close", || (unsafe { IsWindow(window) } == 0).then_some(()));
        }
    }
    limited.hear();
    let untouched = changes() == last;
    let old_text = read(run.owner, CF_TEXT16).is_some_and(|found| same(&found, &bytes16("before")));
    let not_pasted = field.text().is_empty();
    let not_moved = order(&run) == first;
    // The Child is the process that was started, so it is the same one.
    let alive = run.clept.try_wait().unwrap().is_none();

    // So it was the limit: without one the same item goes on the clipboard and moves up.
    let mut again = false;
    if alive {
        field.to_front();
        hotkey();
        chord(&[VK_DOWN]);
        chord(&[VK_RETURN]);
        until("the big text", || (changes() != last && owned()).then_some(()));
        again = read(run.owner, CF_TEXT16).is_some_and(|found| same(&found, &wanted));
        until("the big text to move up", || (order(&run)[0] == first[1]).then_some(()));
    }
    let ended = ended.map_or("null".to_owned(), |code| (code as u32).to_string());
    row(format!(
        r#"{{"step":"refuse","arm":"{}",{},{seen},"peak":{peak},"ended":{ended},"warnings":{warnings},"right_words":{right_words},"untouched":{untouched},"old_text":{old_text},"not_pasted":{not_pasted},"not_moved":{not_moved},"alive":{alive},"again":{again}}}"#,
        var("ARM"), limited.keys()
    ));
}
