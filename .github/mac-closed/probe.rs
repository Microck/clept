//! Copies things, looks at what Clept kept, picks one in the real window, and looks at the pasteboard. It
//! pastes into TextEdit, and reads there what came out.
//!
//! These replace what is on the clipboard, press keys and end TextEdit without asking. So `cargo test`
//! leaves them out. Run them only on a Mac that nobody uses, such as a virtual one that does not share its
//! clipboard, and allow the program that starts them (Terminal) in Accessibility first:
//!
//!     scripts/bundle-macos.sh
//!     cargo test --release --test macos -- --ignored
//!
//! They use target/Clept.app. To run the built test on another Mac, name Clept.app in CLEPT_APP. For the
//! place of the list, Clept has to have run there once, with its input method allowed.

#![cfg(target_os = "macos")]

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::ptr::NonNull;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use clept::picker::{Page, Spot, ToWindow};
use clept::settings::{Hotkey, Program, SIZE_MIN, Settings};
use clept::store::{Clip, Index, Kind, Store};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardWriting};
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint, CGRect};
use objc2_core_graphics::*;
use objc2_foundation::{NSArray, NSData, NSString, NSURL};

const TEXT: &str = "public.utf8-plain-text";
const HTML: &str = "public.html";
const PNG: &str = "public.png";

// The places of keys, which are the same on all keyboards but French ones.
const A: u16 = 0;
const F: u16 = 3;
const V: u16 = 9;
const N: u16 = 45;
const O: u16 = 31;
const COMMA: u16 = 43;
const RETURN: u16 = 36;
const TAB: u16 = 48;
const BACKSPACE: u16 = 51;
const ESCAPE: u16 = 53;
const DELETE: u16 = 117;
const PAGE_DOWN: u16 = 121;
const DOWN: u16 = 125;
const UP: u16 = 126;

const NONE: CGEventFlags = CGEventFlags(0);
const CONTROL: CGEventFlags = CGEventFlags::MaskControl;
const CMD: CGEventFlags = CGEventFlags::MaskCommand;
const OPTION: CGEventFlags = CGEventFlags::MaskAlternate;
const SHIFT: CGEventFlags = CGEventFlags::MaskShift;

/// Only one Clept runs at a time, and there is only one clipboard.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

struct Running {
    _turn: MutexGuard<'static, ()>,
    clept: Child,
    pasteboard: Retained<NSPasteboard>,
    dir: PathBuf,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.clept.kill().ok();
        self.clept.wait().ok();
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

fn clept() -> Command {
    let built = || Path::new(env!("CARGO_MANIFEST_DIR")).join("target/Clept.app");
    let app = std::env::var_os("CLEPT_APP").map_or_else(built, PathBuf::from);
    Command::new(app.join("Contents/MacOS/clept"))
}

/// Makes the key to the history when there is none, and allows every program to read it. macOS still asks
/// once for each newly built Clept and test: answer with the password and "Always Allow".
fn key() -> clept::files::Secret {
    if clept::key::load().unwrap().is_none() {
        let mut random = [0; 32];
        std::io::Read::read_exact(&mut std::fs::File::open("/dev/urandom").unwrap(), &mut random).unwrap();
        let hex: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        run("security", &["add-generic-password", "-A", "-a", "", "-s", "Clept history key", "-X", &hex]);
    }
    clept::key::load().unwrap().unwrap()
}

fn run(program: &str, args: &[&str]) {
    assert!(Command::new(program).args(args).status().unwrap().success(), "{program} {args:?}");
}

fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn until<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(found) = ready() {
            return found;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "waited too long for {what}; {}", state());
        wait(5);
    }
}

/// What can tell why nothing was pasted, without any text.
fn state() -> String {
    let session = CGEventSourceStateID::CombinedSessionState;
    let clept: Vec<_> = windows().into_iter().filter(|window| window.name.eq_ignore_ascii_case("clept")).map(|window| {
        // A question of Clept is one of these.
        (window.process, window.layer, window.place.size.width, window.place.size.height)
    }).collect();
    format!(
        "in front: {:?}, keys pressed so far: {}, held: {:#x}, copies so far: {}, windows of Clept: {clept:?}",
        front().map(|front| front.name), keys_pressed(), CGEventSource::flags_state(session).0,
        NSPasteboard::generalPasteboard().changeCount(),
    )
}

/// By this test, Clept and everybody else, without those that are only held, such as Cmd.
fn keys_pressed() -> u32 {
    CGEventSource::counter_for_event_type(CGEventSourceStateID::CombinedSessionState, CGEventType::KeyDown)
}

impl Running {
    /// Without settings it is the first run.
    fn start(settings: Option<Settings>) -> Running {
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        key();
        let dir = std::env::temp_dir().join(format!("clept test {}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(settings) = settings {
            settings.save(&dir.join("settings.txt")).unwrap();
        }
        // The folder's own name is another one, and Finder's paths have that.
        let dir = dir.canonicalize().unwrap();
        let clept = Self::launch(&dir);
        Running { _turn: turn, clept, pasteboard: NSPasteboard::generalPasteboard(), dir }
    }

    fn launch(dir: &Path) -> Child {
        until("the Clept before this one to end", || process(&["-x", "clept"]).is_none().then_some(()));
        let clept = clept().env("CLEPT_DIR", dir).spawn().unwrap();
        until("the menu process", || (clept_process()? == clept.id() as i32).then_some(()));
        // The menu bar item is created only after the history and its shortcut are ready.
        until("the menu bar item", || windows().into_iter().find(|window| {
            window.process == clept.id() as i32 && window.layer != 0 && window.place.size.height < 100.0
        }));
        clept
    }

    fn restart(&mut self) {
        self.clept.kill().unwrap();
        self.clept.wait().unwrap();
        self.clept = Self::launch(&self.dir);
    }

    fn copy(&self, types: &[(&str, &[u8])]) {
        self.write(vec![item(types)]);
    }

    fn copy_text(&self, text: &str) {
        self.copy(&[(TEXT, text.as_bytes())]);
    }

    fn write(&self, items: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>>) {
        self.pasteboard.clearContents();
        assert!(self.pasteboard.writeObjects(&NSArray::from_retained_slice(&items)));
    }

    fn read(&self, name: &str) -> Option<Vec<u8>> {
        Some(self.pasteboard.dataForType(&NSString::from_str(name))?.to_vec())
    }

    fn until_text(&self, text: &str) {
        until("the item on the clipboard", || (self.read(TEXT)? == text.as_bytes()).then_some(()));
    }

    fn history(&self) -> (Store, Index) {
        let store = Store::open(&self.dir.join("history"), &key()).unwrap();
        let index = Index::from_bytes(store.list().unwrap());
        (store, index)
    }

    /// Every kept clip, newest first.
    fn kept(&self) -> Vec<Clip> {
        let (store, index) = self.history();
        index.search("").into_iter().map(|at| store.read(index.row(at).hash).unwrap()).collect()
    }

    /// How many clips there are, which can be asked while Clept deletes one.
    fn count(&self) -> usize {
        self.history().1.search("").len()
    }

    fn newest(&self, count: usize) -> Clip {
        until(&format!("clip number {count}"), || {
            let kept = self.kept();
            assert!(kept.len() <= count, "kept something it should not: {:?}", kept[0]);
            (kept.len() == count).then(|| kept[0].clone())
        })
    }

    /// The newest of four once it is of this kind. A picked clip is on the clipboard a moment before
    /// it moves up in the history, as the user is waiting for the first and not for the second.
    fn moved_up(&self, kind: Kind) -> Clip {
        until("the picked clip to move up", || Some(self.newest(4)).filter(|clip| clip.kind == kind))
    }

    fn settings(&self) -> Settings {
        Settings::load(&self.dir.join("settings.txt")).unwrap().unwrap()
    }
}

// ---- keys ------------------------------------------------------------------------

/// Presses or lets go of a key as a keyboard does.
fn key_event(key: u16, down: bool, held: CGEventFlags) {
    post_key(key, down, held);
    wait(15);
}

fn post_key(key: u16, down: bool, held: CGEventFlags) {
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState);
    let event = CGEvent::new_keyboard_event(source.as_deref(), key, down);
    // Arrow keys come with a mark for Fn. When they go up with it, macOS takes Fn for held from then on, and
    // Ctrl+Option+V for another hotkey.
    let own = if down { CGEvent::flags(event.as_deref()) } else { NONE };
    CGEvent::set_flags(event.as_deref(), own | held);
    CGEvent::post(CGEventTapLocation::HIDEventTap, event.as_deref());
}

/// Ctrl+Option+V without the pauses of press_with(), for the half second between two items.
fn shortcut_at_once() {
    post_key(59, true, CONTROL);
    post_key(58, true, CONTROL | OPTION);
    post_key(V, true, CONTROL | OPTION);
    post_key(V, false, CONTROL | OPTION);
    post_key(58, false, CONTROL);
    post_key(59, false, NONE);
}

fn hold(held: CGEventFlags, down: bool) {
    let left = [(CONTROL, 59), (CMD, 55), (SHIFT, 56), (OPTION, 58)];
    left.iter().filter(|(one, _)| held.contains(*one)).for_each(|&(one, key)| key_event(key, down, if down { one } else { NONE }));
}

/// Holds these keys until it goes, also when a test fails meanwhile. macOS would count them as held in the next one.
struct Held(CGEventFlags);

impl Held {
    fn new(held: CGEventFlags) -> Held {
        let keys = Held(held);
        hold(held, true);
        keys
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        hold(self.0, false);
    }
}

fn press_with(held: CGEventFlags, key: u16) {
    hold(held, true);
    key_event(key, true, held);
    key_event(key, false, held);
    hold(held, false);
}

fn press(keys: &[u16]) {
    keys.iter().for_each(|&key| press_with(NONE, key));
}

// ---- windows ---------------------------------------------------------------------

struct Window {
    process: i32,
    number: i64,
    /// Of the program.
    name: String,
    /// 0 for ordinary windows, and more for those that lie over all others.
    layer: i64,
    place: CGRect,
}

/// The visible ones, from the front to the back.
fn windows() -> Vec<Window> {
    window_list(CGWindowListOption::OptionOnScreenOnly)
}

fn window_list(which: CGWindowListOption) -> Vec<Window> {
    let which = which | CGWindowListOption::ExcludeDesktopElements;
    let windows = CGWindowListCopyWindowInfo(which, kCGNullWindowID).unwrap();
    // What Apple says is in it.
    let windows = unsafe { CFRetained::cast_unchecked::<CFArray<CFDictionary<CFString, CFType>>>(windows) };
    let read = |window: CFRetained<CFDictionary<CFString, CFType>>| {
        let number = |name| window.get(name)?.downcast_ref::<CFNumber>()?.as_i64();
        let mut place = CGRect::default();
        unsafe {
            CGRectMakeWithDictionaryRepresentation(window.get(kCGWindowBounds)?.downcast_ref(), &mut place);
            let name = window.get(kCGWindowOwnerName)?.downcast_ref::<CFString>()?.to_string();
            Some(Window {
                process: number(kCGWindowOwnerPID)? as i32, number: number(kCGWindowNumber)?,
                name, layer: number(kCGWindowLayer)?, place,
            })
        }
    };
    windows.iter().filter_map(read).collect()
}

fn process(args: &[&str]) -> Option<i32> {
    let found = Command::new("pgrep").args(args).output().unwrap();
    String::from_utf8(found.stdout).unwrap().lines().next().map(|id| id.parse().unwrap())
}

fn clept_process() -> Option<i32> {
    process(&["-P", &std::process::id().to_string(), "-x", "clept"])
}

fn window_process() -> Option<i32> {
    process(&["-P", &clept_process()?.to_string(), "-f", "/Contents/MacOS/clept picker$"])
}

fn is_panel(window: &Window, process: i32) -> bool {
    window.process == process && window.layer != 0 && window.place.size.height >= f64::from(SIZE_MIN.1)
}

fn panel() -> Option<Window> {
    let process = window_process()?;
    windows().into_iter().find(|window| is_panel(window, process))
}

fn list() -> Option<CGRect> {
    Some(panel()?.place)
}

/// What macOS says of a process, or None when it has ended or is not a child of this parent.
fn child(process: i32, parent: i32) -> Option<libc::proc_bsdinfo> {
    let mut about: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let length = size_of_val(&about) as i32;
    let read = unsafe { libc::proc_pidinfo(process, libc::PROC_PIDTBSDINFO, 0, (&raw mut about).cast(), length) };
    // It answers 0 for an error, and all of it or nothing.
    (read == length && about.pbi_pid == process as u32 && about.pbi_ppid == parent as u32
        && about.pbi_status != libc::SZOMB).then_some(about)
}

/// A child of this parent that runs nothing until this goes, also when a test fails meanwhile.
struct Stopped {
    process: i32,
    parent: i32,
    /// When it started, so that no other one with the same number is ever sent a signal.
    since: (u64, u64),
}

impl Stopped {
    fn new(process: i32, parent: i32) -> Stopped {
        let about = child(process, parent).expect("INCONCLUSIVE: the process to stop has gone");
        assert_ne!(about.pbi_status, libc::SSTOP, "INCONCLUSIVE: something else stopped it");
        // Before the signal, so that nothing can come between that and the way back.
        let stopped = Stopped { process, parent, since: (about.pbi_start_tvsec, about.pbi_start_tvusec) };
        assert_eq!(unsafe { libc::kill(process, libc::SIGSTOP) }, 0);
        assert!(stopped.holds(), "INCONCLUSIVE: it did not stop");
        stopped
    }

    fn is_same(&self) -> Option<libc::proc_bsdinfo> {
        child(self.process, self.parent).filter(|about| (about.pbi_start_tvsec, about.pbi_start_tvusec) == self.since)
    }

    fn holds(&self) -> bool {
        self.is_same().is_some_and(|about| about.pbi_status == libc::SSTOP)
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        if self.is_same().is_some() {
            unsafe { libc::kill(self.process, libc::SIGCONT) };
        }
    }
}

#[derive(Debug, PartialEq)]
struct Pipe {
    /// How many bytes nobody has read yet.
    unread: u64,
    /// A thread went to sleep in read(), and nothing was written since.
    waiting: bool,
}

/// The end of a pipe that this process reads from.
fn pipe(process: i32, file: i32) -> Pipe {
    // These are pipe_fdinfo and its fields pipeinfo.pipe_stat.vst_size and pipeinfo.pipe_status in
    // <sys/proc_info.h>, and PIPE_WANTR in <sys/pipe.h>. The libc crate has none of them.
    const PROC_PIDFDPIPEINFO: i32 = 6;
    const LENGTH: usize = 184;
    const SIZE_AT: usize = 112;
    const STATUS_AT: usize = 176;
    const PIPE_WANTR: u32 = 8;
    let mut about = [0u8; LENGTH];
    let read = unsafe {
        libc::proc_pidfdinfo(process, file, PROC_PIDFDPIPEINFO, about.as_mut_ptr().cast(), LENGTH as i32)
    };
    assert_eq!(read, LENGTH as i32, "INCONCLUSIVE: macOS does not tell about this pipe");
    let status = u32::from_ne_bytes(about[STATUS_AT..STATUS_AT + 4].try_into().unwrap());
    Pipe {
        unread: u64::from_ne_bytes(about[SIZE_AT..SIZE_AT + 8].try_into().unwrap()),
        waiting: status & PIPE_WANTR != 0,
    }
}

/// The ordinary window in front of the others.
fn front() -> Option<Window> {
    windows().into_iter().find(|window| window.layer == 0)
}

fn settings_open() -> bool {
    front().zip(window_process()).is_some_and(|(front, process)| front.process == process)
}

fn open_with(held: CGEventFlags, key: u16) -> CGRect {
    press_with(held, key);
    let place = until("the list", list);
    // Until it has the keyboard, and the rows are drawn.
    wait(200);
    place
}

/// Ctrl+Option+V.
fn hotkey() -> CGRect {
    open_with(CONTROL | OPTION, V)
}

/// Picks something with keys, of which the last one closes the list.
fn pick(keys: &[u16]) {
    hotkey();
    press(keys);
    until_closed();
}

fn until_closed() {
    until("the list to close", || list().is_none().then_some(()));
}

/// From the list.
fn open_settings() {
    press_with(CMD, COMMA);
    until("the settings in front", || settings_open().then_some(()));
    wait(300);
    assert!(list().is_none());
}

fn close_settings() {
    press(&[ESCAPE]);
    until("the settings to close", || (!settings_open()).then_some(()));
}

fn point_at(x: f64, y: f64) {
    CGWarpMouseCursorPosition(CGPoint::new(x, y));
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(process: i32) -> *mut CFType;
    fn AXUIElementCopyAttributeValue(element: &CFType, name: &CFString, value: *mut *mut CFType) -> i32;
}

/// TextEdit with an empty file.
struct Field(PathBuf);

impl Field {
    fn new(run: &Running) -> Field {
        let file = run.dir.join("field.txt");
        std::fs::write(&file, "").unwrap();
        let field = Field(file);
        field.to_front();
        field
    }

    fn to_front(&self) {
        // -F: without the windows it had last time.
        self::run("open", &["-F", "-a", "TextEdit", &self.0.to_string_lossy()]);
        until("TextEdit in front", || (front()?.name == "TextEdit").then_some(()));
        wait(500);
    }

    /// What it shows, or None while it is busy. Not from the file: saved twice in quick succession,
    /// TextEdit waits for itself for good.
    fn text(&self) -> Option<String> {
        let get = |element: &CFType, name| {
            let mut value = std::ptr::null_mut();
            unsafe { AXUIElementCopyAttributeValue(element, &CFString::from_static_str(name), &mut value) };
            NonNull::new(value).map(|value| unsafe { CFRetained::from_raw(value) })
        };
        let program = unsafe { CFRetained::from_raw(NonNull::new(AXUIElementCreateApplication(front()?.process))?) };
        let shown = get(&*get(&program, "AXFocusedUIElement")?, "AXValue")?;
        Some(shown.downcast_ref::<CFString>()?.to_string())
    }

    /// Waits for this text, sees that nothing follows it, and empties the field.
    fn expect(&self, text: &str) {
        until(&format!("{text:?} in TextEdit"), || (self.text()? == text).then_some(()));
        wait(500);
        assert_eq!(self.text().as_deref(), Some(text));
        press_with(CMD, A);
        press(&[BACKSPACE]);
        until("TextEdit to be empty", || self.text()?.is_empty().then_some(()));
    }

    fn quit() {
        Command::new("pkill").args(["-x", "TextEdit"]).status().ok();
        until("TextEdit to end", || (!windows().iter().any(|window| window.name == "TextEdit")).then_some(()));
    }
}

impl Drop for Field {
    fn drop(&mut self) {
        Command::new("pkill").args(["-x", "TextEdit"]).status().ok();
    }
}

// ---- the tests -------------------------------------------------------------------

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn saved_clips_prepare_a_hidden_picker_that_exits_when_unused() {
    let mut run = Running::start(Some(Settings { paste: false, at_cursor: false, ..Settings::default() }));
    run.copy_text("saved");
    run.newest(1);
    run.restart();
    let picker = until("the hidden picker", window_process);
    run.copy_text("new");
    run.newest(2);
    wait(3_000);
    assert_eq!(window_process(), Some(picker));
    assert!(!windows().iter().any(|w| w.process == picker));
    until("the unused picker to exit", || window_process().is_none().then_some(()));
    hotkey();
    assert_ne!(window_process(), Some(picker));
    press(&[DOWN, RETURN]);
    until_closed();
    run.until_text("saved");
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn the_prepared_picker_accepts_keys_on_first_open() {
    let mut run = Running::start(Some(Settings { paste: false, at_cursor: false, size: (512, 360), ..Settings::default() }));
    let saved = "one 日本語 👩‍👩‍👧";
    run.copy_text(saved);
    run.newest(1);
    run.copy(&[("public.tiff", &tiff())]);
    run.newest(2);
    run.restart();
    let picker = until("the hidden picker", window_process);
    // Dropping either search key would leave this newer clip selected.
    run.copy_text("no");
    run.newest(3);
    // Send the search as soon as the panel appears, without hotkey()'s settling delay.
    press_with(CONTROL | OPTION, V);
    let opened = until("the prepared list", panel);
    press(&[O, N, RETURN]);
    assert_eq!(opened.process, picker);
    assert_eq!((opened.place.size.width, opened.place.size.height), (512.0, 360.0));
    until_closed();
    run.until_text(saved);
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn the_shortcut_reopens_after_the_hidden_window_exits() {
    let run = Running::start(Some(Settings { paste: false, at_cursor: false, size: (512, 360), ..Settings::default() }));
    run.copy_text("first");
    run.newest(1);
    assert!(window_process().is_none());
    assert!(!window_list(CGWindowListOption::OptionAll).iter().any(|w| is_panel(w, run.clept.id() as i32)));
    let before = hotkey();
    let number = panel().unwrap().number;
    let picker = window_process().unwrap();
    assert_ne!(picker, run.clept.id() as i32);
    press(&[ESCAPE]);
    until_closed();
    assert_eq!(hotkey(), before);
    assert_eq!(panel().unwrap().number, number, "a quick reopen should reuse the panel");
    assert_eq!(window_process(), Some(picker));
    press(&[ESCAPE]);
    until_closed();
    wait(3_000);
    until("the idle panel to be destroyed", || {
        window_list(CGWindowListOption::OptionAll).iter().all(|w| w.number != number).then_some(())
    });
    until("the picker to exit", || window_process().is_none().then_some(()));

    run.copy_text("second");
    run.newest(2);
    let after = hotkey();
    assert_ne!(panel().unwrap().number, number);
    assert_ne!(window_process().unwrap(), picker);
    assert_eq!(after, before);
    press(&[DOWN, RETURN]);
    until_closed();
    run.until_text("first");
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn losing_the_picker_during_recording_restores_the_shortcut() {
    let session = Running::start(Some(Settings { paste: false, at_cursor: false, ..Settings::default() }));
    session.copy_text("kept");
    session.newest(1);
    hotkey();
    open_settings();
    press(&[DOWN, RETURN]);
    wait(300);
    let recording = window_process().unwrap();
    run("/bin/kill", &["-KILL", &recording.to_string()]);
    until("the settings to disappear", || (!settings_open()).then_some(()));
    session.copy_text("second");
    session.newest(2);
    hotkey();
    assert_ne!(window_process(), Some(recording));
    press(&[DOWN, RETURN]);
    until_closed();
    session.until_text("kept");
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn search_after_a_pause_picks_the_filtered_row() {
    let run = Running::start(Some(Settings { paste: false, ..Settings::default() }));
    run.copy_text("one");
    run.newest(1);
    run.copy_text("other");
    run.newest(2);
    hotkey();
    press(&[O]);
    wait(1000);
    press(&[N]);
    wait(1000);
    press(&[RETURN]);
    until_closed();
    run.until_text("one");
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn quick_copies_after_an_image_stay_in_order() {
    // Vary the phase of the first copy relative to the pasteboard poll. Keep one
    // burst going for a minute so deferred timers can lose copies between polls.
    for (delay, count) in [(0, 10), (40, 10), (80, 10), (120, 200)] {
        copy_burst(delay, count);
    }
}

fn copy_burst(delay: u64, count: usize) {
    let ignored = vec![
        Program { file: "com.apple.TextEdit".into(), name: "TextEdit".into() },
        Program { file: "test.clept.removed".into(), name: "Removed".into() },
    ];
    let run = Running::start(Some(Settings { ignore_programs: true, ignored, ..Settings::default() }));
    wait(delay);
    // Another process can keep the history busy through several pasteboard changes.
    let lock = std::fs::File::options().read(true).write(true).open(run.dir.join("history/lock")).unwrap();
    lock.lock().unwrap();
    let text = |n| format!("copy {n} · 東京");
    for n in 0..count {
        if n == 6 {
            lock.unlock().unwrap();
        }
        if n % 10 == 0 {
            // A different green channel each time so deduplication cannot hide a missed copy.
            let mut image = tiff();
            image[9] = (n / 10) as u8;
            if n > 0 { wait(300) }
            run.copy(&[("public.tiff", &image)]);
        }
        wait(300);
        run.copy_text(&text(n));
    }
    let total = count + count.div_ceil(10);
    assert_eq!(run.newest(total).text, text(count - 1));
    let clips = run.kept();
    let mut clips = clips.iter().rev();
    for n in 0..count {
        if n % 10 == 0 {
            assert_eq!(clips.next().unwrap().kind, Kind::Image);
        }
        assert_eq!(clips.next().unwrap().text, text(n));
    }
    run.copy(&[(TEXT, b"ignored"), ("org.nspasteboard.source", b"com.apple.TextEdit")]);
    wait(300);
    // A clipboard relay can name an app that is no longer installed.
    run.copy(&[(TEXT, b"relayed"), ("org.nspasteboard.source", b"test.clept.removed")]);
    wait(300);
    run.copy(&[(TEXT, b"private"), ("org.nspasteboard.ConcealedType", b"")]);
    wait(300);
    run.copy_text("next");
    assert_eq!(run.newest(total + 1).text, "next");
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn copies_are_kept_and_put_back() {
    let run = Running::start(Some(Settings { paste: false, ..Settings::default() }));
    let text = "Mañana, 👩‍👩‍👧";
    let (html, rtf) = (b"<b>hi</b>", br"{\rtf1 {\b hi}}");

    // Text, with its formatting.
    run.copy(&[(TEXT, text.as_bytes()), (HTML, html), ("public.rtf", rtf)]);
    let kept = run.newest(1);
    assert_eq!((kept.kind, kept.text.as_str()), (Kind::Text, text));
    let formats = [("text", text.as_bytes()), (HTML, html), ("public.rtf", rtf)];
    assert_eq!(kept.formats, formats.map(|(name, bytes)| (name.to_owned(), bytes.to_vec())));

    // Passwords and the like, by each of the common marks.
    for mark in ["ConcealedType", "TransientType", "AutoGeneratedType"] {
        run.copy(&[(TEXT, b"hunter2"), (&format!("org.nspasteboard.{mark}"), b"")]);
        wait(400);
    }

    // Files. They have to be there, as macOS tells other programs nothing of a file that is not.
    let paths = [run.dir.join("Público a.txt"), run.dir.join("folder")];
    std::fs::write(&paths[0], "").unwrap();
    std::fs::create_dir(&paths[1]).unwrap();
    let urls = paths.each_ref().map(|path| {
        NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy())).absoluteString().unwrap().to_string()
    });
    run.write(urls.iter().map(|url| item(&[("public.file-url", url.as_bytes())])).collect());
    let kept = run.newest(2);
    assert_eq!((kept.kind, kept.size), (Kind::Files, (2, 0)));
    assert!(kept.text.starts_with("Público a.txt, folder / /"), "{}", kept.text);
    // Their addresses can be written in more than one way, but lead to the same files.
    let [(name, lines)] = &kept.formats[..] else { panic!("{:?}", kept.formats) };
    let found: Vec<_> = str::from_utf8(lines).unwrap().lines().map(|path| std::fs::canonicalize(path).unwrap()).collect();
    assert_eq!((name.as_str(), found), ("files", paths.iter().map(|path| std::fs::canonicalize(path).unwrap()).collect()));

    // A picture in the way that most programs copy one: TIFF, two pixels wide, red and then blue.
    run.copy(&[("public.tiff", &tiff())]);
    let kept = run.newest(3);
    assert_eq!((kept.kind, kept.size), (Kind::Image, (2, 1)));

    // Pick the picture, one below the text just copied.
    run.copy_text("something else");
    run.newest(4);
    pick(&[DOWN, RETURN]);
    let png = until("the picture", || run.read(PNG));
    assert!(png.starts_with(b"\x89PNG"));
    // macOS makes this from it, for programs that take no PNG.
    assert!(run.read("public.tiff").is_some());

    // Picking moved it to the top, so the files are third now and the text is last.
    run.moved_up(Kind::Image);
    pick(&[DOWN, DOWN, RETURN]);
    until("the files", || run.read("public.file-url"));
    let put = run.pasteboard.pasteboardItems().unwrap();
    let put: Vec<String> = put.iter().filter_map(|item| Some(item.stringForType(&NSString::from_str("public.file-url"))?.to_string())).collect();
    let file = |url: &String| {
        let path = NSURL::URLWithString(&NSString::from_str(url)).unwrap().path().unwrap();
        std::fs::canonicalize(path.to_string()).unwrap()
    };
    assert_eq!(put.iter().map(file).collect::<Vec<_>>(), urls.iter().map(file).collect::<Vec<_>>());

    // The text comes back with its formatting, and nothing is kept twice.
    run.moved_up(Kind::Files);
    pick(&[PAGE_DOWN, RETURN]);
    run.until_text(text);
    assert_eq!((run.read(HTML), run.read("public.rtf")), (Some(html.to_vec()), Some(rtf.to_vec())));
    assert_eq!(run.moved_up(Kind::Text).formats.len(), 3);

    // Delete it. The first Escape answers the question with no, and the second closes the list.
    pick(&[DELETE, ESCAPE, ESCAPE]);
    wait(300);
    assert_eq!(run.newest(4).kind, Kind::Text);
    pick(&[DELETE, RETURN, ESCAPE]);
    assert_eq!(run.newest(3).kind, Kind::Files);
}

/// Data and no promises, which this process could not keep: nothing here answers macOS.
fn item(types: &[(&str, &[u8])]) -> Retained<ProtocolObject<dyn NSPasteboardWriting>> {
    let item = NSPasteboardItem::new();
    for (name, bytes) in types {
        assert!(item.setData_forType(&NSData::with_bytes(bytes), &NSString::from_str(name)));
    }
    ProtocolObject::from_retained(item)
}

/// A red and a blue pixel.
fn tiff() -> Vec<u8> {
    // The pixels lie between the head and the list of what they are.
    let mut file = b"MM\0*\0\0\0\x0e\xff\0\0\0\0\xff".to_vec();
    // Width, height, bits, no compression, RGB, where the pixels are, colours each, rows, and bytes.
    let about: [(u16, u32); 9] = [(256, 2), (257, 1), (258, 8), (259, 1), (262, 2), (273, 8), (277, 3), (278, 1), (279, 6)];
    file.extend((about.len() as u16).to_be_bytes());
    for (tag, value) in about {
        // As one 32-bit number.
        file.extend(tag.to_be_bytes());
        file.extend(4u16.to_be_bytes());
        file.extend(1u32.to_be_bytes());
        file.extend(value.to_be_bytes());
    }
    file.extend([0; 4]);
    file
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn a_picked_item_is_pasted() {
    let run = Running::start(Some(Settings::default()));
    let copy = |text: &str| run.copy(&[(TEXT, text.as_bytes()), (HTML, format!("<b>{text}</b>").as_bytes())]);
    for (count, text) in ["three", "two", "one"].into_iter().enumerate() {
        copy(text);
        run.newest(count + 1);
    }
    let field = Field::new(&run);

    pick(&[RETURN]);
    field.expect("one");

    // Several, in the order they were marked: one is on top, then two and three.
    pick(&[DOWN, TAB, UP, UP, TAB, RETURN]);
    field.expect("two\none");
    // Both moved up, and what was pasted together is not kept as one.
    let kept = until("both to move up", || Some(run.newest(3)).filter(|clip| clip.text == "one").map(|_| run.kept()));
    assert_eq!(kept.iter().map(|clip| clip.text.as_str()).collect::<Vec<_>>(), ["one", "two", "three"]);

    // It waits until Shift is up, or this would be another key press.
    hotkey();
    let shift = Held::new(SHIFT);
    key_event(RETURN, true, SHIFT);
    key_event(RETURN, false, SHIFT);
    until_closed();
    let closed = Instant::now();
    let mut looks = 0;
    while closed.elapsed() < Duration::from_millis(400) {
        if let Some(text) = field.text() {
            assert_eq!(text, "", "pasted while Shift was held");
            looks += 1;
        }
        wait(5);
    }
    assert!(looks >= 10, "TextEdit answered only {looks} times");
    assert!(CGEventSource::flags_state(CGEventSourceStateID::CombinedSessionState).contains(SHIFT));
    // Clept gives up after a second.
    assert!(closed.elapsed() < Duration::from_millis(800), "the test took too long to let go of Shift");
    drop(shift);
    field.expect("one");
    assert_eq!(run.read(HTML), None);

    // When the program ends, macOS gives the keyboard to another one, and the list closes.
    hotkey();
    Field::quit();
    until_closed();

    // Turned off in the settings, as the user does it.
    let field = Field::new(&run);
    hotkey();
    open_settings();
    // The first press goes to the hotkey, and the others to what is below it.
    press(&[DOWN, DOWN, DOWN, RETURN]);
    until("the setting to be saved", || (!run.settings().paste).then_some(()));
    close_settings();
    field.to_front();
    pick(&[DOWN, DOWN, RETURN]);
    run.until_text("three");
    wait(1000);
    assert_eq!(field.text().as_deref(), Some(""));
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn each_of_several_items_is_pasted() {
    let run = Running::start(Some(Settings::default()));
    run.copy_text("two");
    run.newest(1);
    // Between the texts, which would be pasted as one otherwise. This file takes no picture.
    run.copy(&[("public.tiff", &tiff())]);
    run.newest(2);
    run.copy_text("one");
    run.newest(3);
    let field = Field::new(&run);

    pick(&[TAB, TAB, TAB, RETURN]);
    // Without a key from here on, as any key would tell macOS that Cmd is up.
    until("the first text in TextEdit", || (field.text()? == "one").then_some(()));
    until("both texts in TextEdit", || (field.text()? == "onetwo").then_some(()));
    wait(500);
    for state in [CGEventSourceStateID::HIDSystemState, CGEventSourceStateID::CombinedSessionState] {
        assert!(!CGEventSource::flags_state(state).contains(CMD), "Cmd is still held");
        assert!(!CGEventSource::key_state(state, V), "V is still down");
    }
    field.expect("onetwo");
}

/// "one", a picture and "two", from the newest on. Clept pastes texts as one, so the picture keeps these two apart.
/// A plain file in TextEdit ignores it.
fn copy_three(run: &Running) {
    run.copy_text("two");
    until_on_top(run, "two");
    run.copy(&[("public.tiff", &tiff())]);
    until_on_top(run, "");
    run.copy_text("one");
    until_on_top(run, "one");
}

/// Clept moves the picked items up in their order when it is done with them, pasted or not.
fn until_on_top(run: &Running, text: &str) {
    until("the item on top", || (run.kept().first()?.text == text).then_some(()));
}

/// Clept waits half a second between two items, and the user can open the list again meanwhile.
#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn a_list_opened_elsewhere_ends_a_paste() {
    let run = Running::start(Some(Settings::default()));
    let to = |program: &str| {
        self::run("open", &["-a", program]);
        until("the other program in front", || (front()?.name == program).then_some(()));
    };
    self::run("open", &[&run.dir.to_string_lossy()]);
    until("Finder in front", || (front()?.name == "Finder").then_some(()));
    let field = Field::new(&run);
    // Over the same program, over another one, and over another one with a way back that opens no list.
    for (elsewhere, back) in [(false, false), (true, false), (true, true)] {
        copy_three(&run);
        field.to_front();
        pick(&[TAB, TAB, TAB, RETURN]);
        // Looked up before the half second begins, as pgrep is slow.
        let picker = window_process().unwrap();
        until("the first item", || (field.text()? == "one").then_some(()));

        if elsewhere {
            to("Finder");
        }
        shortcut_at_once();
        until("the list", || windows().iter().any(|window| is_panel(window, picker)).then_some(()));
        // Clept puts the next item on the clipboard half a second after the first. Later than that the test
        // would prove nothing.
        assert_eq!(run.read(TEXT).as_deref(), Some(&b"one"[..]), "the list opened too late");
        // Without a wait, as the_prepared_picker_accepts_keys_on_first_open() does.
        press(&[ESCAPE]);
        until_closed();
        if back {
            to("TextEdit");
            // Clept looks every few ms whether it may go on, and moves the items up when it gives up. So it did
            // look after this.
            wait(50);
            assert_eq!(run.kept()[0].text, "one", "the way back took too long");
        }

        until_on_top(&run, "two");
        // It did get to the picture, and stopped there.
        assert_eq!(run.read(TEXT).as_deref(), (!elsewhere).then_some(&b"two"[..]));
        assert_eq!(run.read(PNG).is_some(), elsewhere);
        if elsewhere && !back {
            to("TextEdit");
        }
        field.expect(if elsewhere { "one" } else { "onetwo" });
    }
}

/// What a_list_on_its_way_ends_a_paste() relies on, with `cat` instead of Clept's window. It presses no keys.
#[test]
fn a_stopped_process_takes_one_message_from_its_pipe_and_does_nothing_with_it() {
    let mut cat = Command::new("cat").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let process = cat.id() as i32;
    let mut to = cat.stdin.take().unwrap();
    let mut from = cat.stdout.take().unwrap();
    until("cat to read", || (pipe(process, 0) == Pipe { unread: 0, waiting: true }).then_some(()));
    let stopped = Stopped::new(process, std::process::id() as i32);
    assert_eq!(pipe(process, 0), Pipe { unread: 0, waiting: true });

    // Its read() was under way, and macOS finishes that.
    to.write_all(&[1; 31]).unwrap();
    until("the first message to go", || (pipe(process, 0) == Pipe { unread: 0, waiting: false }).then_some(()));
    // There is no other read() until it goes on.
    to.write_all(&[2; 31]).unwrap();
    assert_eq!(pipe(process, 0), Pipe { unread: 31, waiting: false });
    assert!(stopped.holds());
    assert_eq!(pipe(std::process::id() as i32, from.as_raw_fd()).unread, 0, "it did something with the first one");

    drop(stopped);
    drop(to);
    let mut all = Vec::new();
    from.read_to_end(&mut all).unwrap();
    assert_eq!(all, [[1; 31], [2; 31]].concat());
    assert!(cat.wait().unwrap().success());
}

/// The list can have the keyboard before macOS says that it is on the screen. This stretches that moment: the window
/// is stopped, so the list is asked for and cannot appear. A Clept that only looks at the screen pastes all the same.
///
/// Only "Clept pasted under the list" is a verdict against Clept. All that begins with INCONCLUSIVE, and any wait
/// that takes too long, says nothing about it, and is no pass either.
#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn a_list_on_its_way_ends_a_paste() {
    let run = Running::start(Some(Settings { at_cursor: false, ..Settings::default() }));
    let tray = run.clept.id() as i32;
    let field = Field::new(&run);
    let into = front().unwrap().process;
    copy_three(&run);
    pick(&[TAB, TAB, TAB, RETURN]);
    // Clept sends where the mouse is. Only the number of digits matters below.
    point_at(300.0, 300.0);
    let picker = window_process().unwrap();
    let mut show = Vec::new();
    let spot = Some(Spot { x: 300, top: 300, bottom: 300 });
    ToWindow::Show(Page::List { spot, into }).send(&mut show).unwrap();
    let show = show.len() as u64;

    until("the first item", || (field.text()? == "one").then_some(()));
    let keys = keys_pressed();
    let copies = run.pasteboard.changeCount();
    assert_eq!(run.read(TEXT).as_deref(), Some(&b"one"[..]), "INCONCLUSIVE: the test was too slow");
    // Clept puts the next item there before it pastes it. So what is seen before this fails was before that paste.
    let in_time = || assert_eq!(run.pasteboard.changeCount(), copies, "INCONCLUSIVE: the test was too slow");

    let stopped = Stopped::new(picker, tray);
    assert_eq!(pipe(picker, 0), Pipe { unread: 0, waiting: true }, "INCONCLUSIVE: the window was busy");
    // The read() that is under way can take the first request with it, and then nothing tells what it was. The
    // second one stays. No other message has this length: the shorter ones come only at the start and from the
    // settings, and all others are longer.
    let mut shortcuts = 0;
    let mut ask = |taken: bool| {
        shortcut_at_once();
        shortcuts += 1;
        until("the request for the list", || {
            in_time();
            let pipe = pipe(picker, 0);
            (pipe.unread == show || taken && pipe == Pipe { unread: 0, waiting: false }).then_some(pipe.unread)
        })
    };
    if ask(true) == 0 {
        ask(false);
    }
    // Clept has asked for the list, before it began with the picture, and the list cannot appear.
    in_time();
    assert!(stopped.holds(), "INCONCLUSIVE: the window went on");

    until_on_top(&run, "two");
    let picture = run.read(PNG).is_some();
    // Keys arrive in their order. Once this one is in the field, all that Clept pressed before has arrived too.
    press(&[N]);
    let text = until("the key after the paste", || field.text().filter(|text| text.ends_with('n')));
    let pressed = (keys_pressed() - keys).checked_sub(shortcuts + 1).expect("INCONCLUSIVE: macOS missed a key");
    assert!(stopped.holds(), "INCONCLUSIVE: the window went on");
    assert!(windows().iter().all(|window| window.process != picker), "INCONCLUSIVE: the list appeared");
    assert_eq!(front().map(|front| front.process), Some(into), "INCONCLUSIVE: another program came to the front");

    // The request was a real one: the list opens now, and nobody pressed the shortcut again.
    drop(stopped);
    until("the list", || windows().iter().any(|window| is_panel(window, picker)).then_some(()));
    assert_eq!(pressed, 0, "Clept pasted under the list, and the field holds {text:?}");
    assert_eq!((text.as_str(), picture), ("onen", true), "INCONCLUSIVE: Clept pressed nothing, but this is not what it leaves");
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn delete_is_for_selected_search_text_first() {
    let run = Running::start(Some(Settings { ask_delete: false, ..Settings::default() }));
    for (count, text) in ["one", "two"].into_iter().enumerate() {
        run.copy_text(text);
        run.newest(count + 1);
    }
    let field = Field::new(&run);
    for (held, key) in [(NONE, DELETE), (SHIFT, BACKSPACE)] {
        hotkey();
        press(&[O, N]);
        press_with(CMD, A);
        press_with(held, key);
        wait(500);
        assert_eq!(run.count(), 2, "key {key} deleted a clip");
        // The search is empty, or "two" would not be in the list.
        press(&[RETURN]);
        until_closed();
        field.expect("two");
    }
    // With nothing selected they delete the clip, and the search stays.
    for (left, held, key) in [(1, NONE, DELETE), (0, SHIFT, BACKSPACE)] {
        hotkey();
        press(&[O]);
        press_with(held, key);
        until("the clip to go", || (run.count() == left).then_some(()));
        press(&[ESCAPE]);
        until_closed();
    }
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn the_list_opens_where_the_user_types() {
    let open = || {
        let place = hotkey();
        press(&[ESCAPE]);
        until_closed();
        place
    };
    // Small, so that it fits below the text on a small screen too.
    let run = Running::start(Some(Settings { size: SIZE_MIN, ..Settings::default() }));
    let field = Field::new(&run);
    let text = front().unwrap().place;
    // Far from the text.
    point_at(text.origin.x + text.size.width - 5.0, text.origin.y + text.size.height - 5.0);
    press(&[A]);
    wait(300);
    let first = open();
    assert!((0.0..40.0).contains(&(first.origin.x - text.origin.x)), "the list at {first:?}, and TextEdit at {text:?}");
    press(&[A; 10]);
    let later = open();
    assert!(later.origin.x > first.origin.x + 40.0, "the list at {later:?}, and first at {first:?}");
    assert_eq!(later.origin.y, first.origin.y);
    press(&[RETURN; 3]);
    let lower = open();
    assert!(lower.origin.y > first.origin.y + 20.0, "the list at {lower:?}, and first at {first:?}");
    drop(field);
    drop(run);

    // Turned off, the text cursor counts for nothing.
    let run = Running::start(Some(Settings { at_cursor: false, ..Settings::default() }));
    let _field = Field::new(&run);
    let list = open();
    let screen = CGDisplayBounds(CGMainDisplayID());
    let middle = |place: CGRect| place.origin.x + place.size.width / 2.0;
    assert!((middle(list) - middle(screen)).abs() <= 2.0, "not in the middle: {list:?}");
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn a_history_in_memory_leaves_no_file() {
    let settings = Settings { memory_only: true, skip_private: false, paste: false, ..Settings::default() };
    let run = Running::start(Some(settings));
    // Private ones are kept too, as the user chose that.
    run.copy(&[(TEXT, b"hunter2"), ("org.nspasteboard.ConcealedType", b"")]);
    wait(400);
    run.copy_text("something else");
    wait(400);
    assert!(window_process().is_none());
    pick(&[DOWN, RETURN]);
    run.until_text("hunter2");
    assert!(!run.dir.join("history").exists());
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn copies_from_an_ignored_program_are_not_kept() {
    // The name the user reads has no say in it.
    let ignored = vec![Program { file: "com.apple.TextEdit".into(), name: "Another name".into() }];
    let mut settings = Settings { ignore_programs: true, ignored, ..Settings::default() };
    let run = Running::start(Some(settings.clone()));
    // The program in front counts as the one that copied, as macOS does not say.
    let field = Field::new(&run);
    // Longer than Clept looks back for a program that was in front before.
    wait(600);
    run.copy_text("not this");
    wait(600);
    assert!(run.kept().is_empty());
    drop(field);
    drop(run);

    // The names stay in the settings when none is to be ignored.
    settings.ignore_programs = false;
    let run = Running::start(Some(settings));
    let _field = Field::new(&run);
    run.copy_text("but this");
    run.newest(1);
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn another_hotkey_can_be_recorded() {
    let run = Running::start(Some(Settings::default()));
    run.copy_text("first");
    run.newest(1);
    let field = Field::new(&run);
    hotkey();
    open_settings();
    // The settings hear the hotkey that Clept has, and it stays the same.
    press(&[DOWN, RETURN]);
    wait(300);
    press_with(CONTROL | OPTION, V);
    wait(500);
    assert!(settings_open() && list().is_none());
    assert_eq!(run.settings().hotkey, Hotkey::DEFAULT);
    press(&[RETURN]);
    wait(300);
    press_with(CMD | SHIFT, F);
    let new = Hotkey::parse("Shift+Cmd+F").unwrap();
    until("the hotkey to be saved", || (run.settings().hotkey == new).then_some(()));
    close_settings();

    field.to_front();
    open_with(CMD | SHIFT, F);
    press(&[RETURN]);
    until_closed();
    field.expect("first");
    // The old one reaches TextEdit again (Ctrl+Option+V inserts SYN), and Option+V keeps typing its character.
    press_with(CONTROL | OPTION, V);
    wait(300);
    assert!(list().is_none());
    field.expect("\u{16}");
    press_with(OPTION, V);
    wait(300);
    assert!(list().is_none());
    field.expect("√");
}
