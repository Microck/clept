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

use std::collections::BTreeSet;
use std::io::{PipeReader, PipeWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::ptr::NonNull;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clept::picker::{PICKER_ARGUMENT, Page, Panel, ToWindow};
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
const P: u16 = 35;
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

    /// Presses Cmd+P and answers which clip that pinned or unpinned, which is the highlighted one. The window
    /// asks for one or the other by the list that it has. With an older one it asks for what is already so,
    /// and this fails. So a second answer proves that the list sent after the first has reached the window.
    fn highlighted(&self) -> String {
        let pins = || {
            let index = self.history().1;
            let rows = index.search("").into_iter().map(|at| index.row(at));
            rows.filter(|row| row.pinned).map(|row| row.preview.to_owned()).collect::<BTreeSet<String>>()
        };
        let before = pins();
        press_with(CMD, P);
        let after = until("a pin to change", || Some(pins()).filter(|after| *after != before));
        // For the list that follows. If this is too short the next answer is missing, never wrong.
        wait(200);
        let changed: Vec<&String> = before.symmetric_difference(&after).collect();
        assert_eq!(changed.len(), 1, "pinned before: {before:?}, and after: {after:?}");
        changed[0].clone()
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

/// The window's process without a tray, so that the test holds its pipes.
struct Alone {
    _turn: MutexGuard<'static, ()>,
    window: Child,
    answers: PipeReader,
}

impl Drop for Alone {
    fn drop(&mut self) {
        self.window.kill().ok();
        self.window.wait().ok();
    }
}

impl Alone {
    /// With the list open. The writer is another end for its answers, which only finish once that is gone too.
    fn open() -> (Alone, PipeWriter) {
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let settings = Settings { at_cursor: false, ..Settings::default() };
        let store = Store::memory();
        let clip = Clip { kind: Kind::Text, size: (0, 0), text: "kept".into(), formats: vec![(TEXT.into(), b"kept".to_vec())] };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
        store.save(clip, now, settings.limits()).unwrap();

        let (answers, end) = std::io::pipe().unwrap();
        let window = clept().arg(PICKER_ARGUMENT).stdin(Stdio::piped()).stdout(end.try_clone().unwrap()).spawn().unwrap();
        let alone = Alone { _turn: turn, window, answers };
        let mut input = alone.window.stdin.as_ref().unwrap();
        ToWindow::Settings(Panel { settings, ..Panel::default() }).send(&mut input).unwrap();
        ToWindow::List(store.list().unwrap(), 0).send(&mut input).unwrap();
        ToWindow::Show(Page::List { spot: None, into: 0 }).send(&mut input).unwrap();
        until("the list", || alone.is_open().then_some(()));
        // As in open_with().
        wait(200);
        (alone, end)
    }

    fn is_open(&self) -> bool {
        windows().iter().any(|window| is_panel(window, self.window.id() as i32))
    }

    /// The process quits when its input ends, as when the tray is gone.
    fn end_input(&mut self) {
        drop(self.window.stdin.take());
    }

    /// Waits until the process has ended. Gives the first word of each of its answers.
    fn ended(mut self) -> Vec<String> {
        let mut answers = self.answers.try_clone().unwrap();
        let read = std::thread::spawn(move || {
            let mut all = String::new();
            answers.read_to_string(&mut all).unwrap();
            all
        });
        let end = until("the window's process to end", || self.window.try_wait().unwrap());
        assert!(end.success(), "{end}");
        let all = read.join().unwrap().replace('#', "");
        all.lines().map(|line| line.split(' ').next().unwrap().to_owned()).collect()
    }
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

    // Losing the search key or Down would pick this one instead.
    run.copy_text("fifth");
    run.newest(2);
    run.copy_text("second");
    run.newest(3);
    // Search as soon as the new process shows its panel, without hotkey()'s settling delay.
    press_with(CONTROL | OPTION, V);
    let after = until("the relaunched list", list);
    press(&[F]);
    assert_ne!(panel().unwrap().number, number);
    assert_ne!(window_process().unwrap(), picker);
    assert_eq!(after, before);
    press(&[DOWN, RETURN]);
    until_closed();
    run.until_text("first");
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn the_window_ends_with_its_input() {
    let (mut open, end) = Alone::open();
    drop(end);
    open.end_input();
    assert!(open.ended().is_empty());

    let (mut picked, end) = Alone::open();
    drop(end);
    press(&[RETURN]);
    until("the list to close", || (!picked.is_open()).then_some(()));
    // Its answer comes a turn later.
    wait(200);
    picked.end_input();
    assert_eq!(picked.ended(), ["pick", "closed"]);
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn a_quit_in_the_turn_of_a_pick_ends_the_window() {
    let (mut alone, mut end) = Alone::open();
    // Far more than a pipe holds, and nobody reads it yet. So the pick asks for the list to close, and then waits
    // with its answer, still in that turn.
    std::thread::spawn(move || end.write_all(&vec![b'#'; 1 << 20]));
    wait(300);
    press(&[RETURN]);
    wait(500);
    assert!(alone.is_open());
    alone.end_input();
    // Until the process has seen it.
    wait(500);
    // The quit made Rune forget the close. With "closed" the two did not share a turn, and this shows nothing.
    assert_eq!(alone.ended(), ["pick"]);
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

/// Opens a list of two clips, and may press Down and then copy a third. Answers the highlighted clip before the
/// copy, once the copy is saved, and once the window has the list with it, and then what Return put on the
/// clipboard.
///
/// A copy alone sends nothing to an open list on macOS, but a pin does. So no answer depends on how long anything takes.
fn pick_from_an_open_list(down: bool, copy: bool) -> [String; 4] {
    // Disable pins-on-top so highlighted()'s Cmd+P probe does not move the probed row to index 0.
    let run = Running::start(Some(Settings { paste: false, at_cursor: false, pins_on_top: false, ..Settings::default() }));
    run.copy_text("old");
    run.newest(1);
    run.copy_text("recent");
    run.newest(2);
    hotkey();
    if down {
        press(&[DOWN]);
    }
    let before = run.highlighted();
    if copy {
        run.copy_text("new");
        assert_eq!(run.newest(3).text, "new");
    }
    let saved = run.highlighted();
    let arrived = run.highlighted();
    // The text alone would not do, as the last copy is on the clipboard already.
    let changes = run.pasteboard.changeCount();
    press(&[RETURN]);
    until_closed();
    let picked = until("the picked clip", || {
        if run.pasteboard.changeCount() == changes { None } else { run.read(TEXT) }
    });
    [before, saved, arrived, String::from_utf8(picked).unwrap()]
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn an_open_list_keeps_the_second_clip_when_a_new_one_arrives() {
    assert_eq!(pick_from_an_open_list(true, true), ["old", "old", "old", "old"]);
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn an_open_list_keeps_the_second_clip_when_none_arrives() {
    assert_eq!(pick_from_an_open_list(true, false), ["old", "old", "old", "old"]);
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn an_open_list_goes_from_the_first_clip_to_a_new_one() {
    assert_eq!(pick_from_an_open_list(false, true), ["recent", "recent", "new", "new"]);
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

/// A picture that cannot be packed, 5120 pixels wide and 2880 high, with 44 of the 50 million bytes that Clept keeps
/// of an item. It is read back here, so that what the test expects does not come from Clept.
fn big_picture() -> Vec<u8> {
    let mut noise = 0x9e37_79b9_7f4a_7c15_u64;
    let pixels: Vec<u8> = (0..5120 * 2880 * 3 / 8).flat_map(|_| {
        noise ^= noise << 13;
        noise ^= noise >> 7;
        noise ^= noise << 17;
        noise.to_le_bytes()
    }).collect();

    let mut picture = Vec::new();
    let mut encoder = png::Encoder::new(&mut picture, 5120, 2880);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::NoCompression);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    assert!((40_000_000..=50_000_000).contains(&picture.len()), "{} bytes", picture.len());

    let mut reader = png::Decoder::new(std::io::Cursor::new(&picture[..])).read_info().unwrap();
    let mut read = vec![0; reader.output_buffer_size().unwrap()];
    let about = reader.next_frame(&mut read).unwrap();
    assert_eq!((about.width, about.height), (5120, 2880));
    assert_eq!((about.color_type, about.bit_depth), (png::ColorType::Rgb, png::BitDepth::Eight));
    // Never assert_eq! here or below, which would print all of it.
    assert!(read == pixels, "the picture does not hold its pixels");
    picture
}

/// Several items with a big picture among them come out whole and in their order. This would also pass if Clept held
/// on to all of them until the last one is pasted: it is about what the user gets, and not about memory.
#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn big_and_mixed_items_are_put_back_whole() {
    let rich = [(TEXT, &b"two"[..]), (HTML, b"<b>two</b>"), ("public.rtf", br"{\rtf1 {\b two}}")];
    let picture = big_picture();
    let mut run = Running::start(Some(Settings::default()));

    let changes = |run: &Running| run.pasteboard.changeCount();
    // Newest first, and without reading the clips themselves.
    let order = |run: &Running| -> Vec<u64> {
        let (_, index) = run.history();
        index.search("").into_iter().map(|at| index.hash(at)).collect()
    };
    // How long the picture on the pasteboard is and where it first differs from this one, or None when it does not.
    let difference = |run: &Running, from: &[u8]| -> Option<(usize, Option<usize>)> {
        let found = run.read(PNG).unwrap_or_default();
        (found != from).then(|| (found.len(), found.iter().zip(from).position(|(one, other)| one != other)))
    };
    // Gives how much the pasteboard counts for one item, which is put there just as Clept does it.
    let copy = |types: &[(&str, &[u8])], count: usize| {
        let before = changes(&run);
        run.copy(types);
        let counted = changes(&run) - before;
        until("the copy in the history", || (run.count() == count).then_some(()));
        counted
    };
    // The picture lies between the texts, which would be pasted as one otherwise.
    let each = copy(&rich, 1);
    assert!(each > 0);
    assert_eq!(copy(&[(PNG, &picture)], 2), each);
    assert_eq!(difference(&run, &picture), None);
    assert_eq!(copy(&[(TEXT, b"one")], 3), each);
    let [one, big, two] = order(&run)[..] else { panic!("not three clips") };
    let kept = run.history().0.read(big).unwrap();
    assert_eq!((kept.kind, kept.size, kept.formats.len()), (Kind::Image, (5120, 2880), 1));
    assert!(kept.formats[0].1 == picture, "Clept kept another picture");
    drop(kept);

    // Marks two items and picks them. Gives the count from before, and returns once all is quiet again.
    let field = Field::new(&run);
    let pick_two = |run: &Running, keys: &[u16], text: &str, after: [u64; 3]| {
        field.to_front();
        until("the empty field", || field.text()?.is_empty().then_some(()));
        let before = changes(run);
        pick(keys);
        // Without a key from here on, as any key would tell macOS that Cmd is up.
        until("the text in TextEdit", || (field.text()? == text).then_some(()));
        // Clept moves them up when it is done with both. The last of them ends on top.
        until("both to move up", || (order(run) == after).then_some(()));
        wait(500);
        assert_eq!(field.text().as_deref(), Some(text));
        assert_eq!(changes(run) - before, 2 * each, "not one write for each item");
        for state in [CGEventSourceStateID::HIDSystemState, CGEventSourceStateID::CombinedSessionState] {
            assert!(!CGEventSource::flags_state(state).contains(CMD), "Cmd is still held");
            assert!(!CGEventSource::key_state(state, V), "V is still down");
        }
        before
    };

    // The picture last. It is not there yet, so it can only come from Clept.
    assert_eq!((run.read(TEXT).as_deref(), run.read(PNG).is_some()), (Some(&b"one"[..]), false));
    let before = pick_two(&run, &[TAB, TAB, RETURN], "one", [big, one, two]);
    // It has to outlast Clept. This is the first look at it, as a second one could be answered from this process.
    run.clept.kill().unwrap();
    run.clept.wait().unwrap();
    assert_eq!(difference(&run, &picture), None);
    for (name, _) in rich {
        assert!(run.read(name).is_none(), "{name} is there too");
    }
    assert_eq!(changes(&run) - before, 2 * each);
    field.expect("one");

    // The picture first, by a new Clept from the same history. Nothing of it may be left after the text.
    run.restart();
    assert_eq!(order(&run), [big, one, two]);
    pick_two(&run, &[TAB, DOWN, TAB, RETURN], "two", [two, big, one]);
    for (name, bytes) in rich {
        assert_eq!(run.read(name).as_deref(), Some(bytes), "{name}");
    }
    assert!(run.read(PNG).is_none(), "the picture is still there");
    field.expect("two");

    // A single other byte has to show, or the looks at the picture above say nothing. No Clept has to keep this one.
    run.clept.kill().unwrap();
    run.clept.wait().unwrap();
    let middle = picture.len() / 2;
    let mut other = picture.clone();
    other[middle] ^= 1;
    run.copy(&[(PNG, &other)]);
    assert_eq!(difference(&run, &picture), Some((picture.len(), Some(middle))));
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
