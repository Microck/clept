//! Copies things, looks at what Clept kept, picks one in the real window, and looks at the clipboard. It
//! pastes into the editor Mousepad, and reads the file that comes of it.
//!
//! These replace what is on the clipboard, press keys and end every Mousepad without asking. So `cargo
//! test` leaves them out. Run them only on a computer that nobody uses, such as a virtual one that does not
//! share its clipboard:
//!
//!     scripts/build-core.sh
//!     cargo build --release --workspace
//!     cargo test --release --test linux -- --ignored
//!
//! They need:
//! - An X11 session with a window manager, such as Xfce, or Xvfb with Openbox. NOT Wayland: there no program
//!   may press keys or see the windows of others, so each desktop has to be tried by hand.
//! - A Secret Service that is open, such as GNOME Keyring after signing in. A key to the history that is
//!   already there is used and stays.
//! - Mousepad, and no running Clept.
//!
//! To test programs from another folder, name that in CLEPT_BIN.

#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use clept::ID;
use clept::settings::{Hotkey, Program, SIZE_MIN, Settings};
use clept::store::{Clip, Index, Kind, Store};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::*;
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};

const TEXT: &str = "UTF8_STRING";
const HTML: &str = "text/html";
const RTF: &str = "text/rtf";
const PNG: &str = "image/png";
const URIS: &str = "text/uri-list";
const PRIVATE: &str = "x-kde-passwordManagerHint";

// The places of keys, as X11 numbers them.
const A: u8 = 38;
const F: u8 = 41;
const N: u8 = 57;
const O: u8 = 32;
const S: u8 = 39;
const V: u8 = 55;
const COMMA: u8 = 59;
const ENTER: u8 = 36;
const TAB: u8 = 23;
const BACKSPACE: u8 = 22;
const ESCAPE: u8 = 9;
const DELETE: u8 = 119;
const PAGE_DOWN: u8 = 117;
const DOWN: u8 = 116;
const UP: u8 = 111;
const CTRL: u8 = 37;
const SHIFT: u8 = 50;
const SUPER: u8 = 133;

/// Only one Clept runs at a time, and there is only one clipboard.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

x11rb::atom_manager! {
    Atoms: AtomsCookie { CLIPBOARD, TARGETS, HERE, _NET_ACTIVE_WINDOW, _NET_CLIENT_LIST, }
}

struct Running {
    _turn: MutexGuard<'static, ()>,
    clept: Child,
    desktop: Desktop,
    dir: PathBuf,
    key: clept::files::Secret,
}

impl Drop for Running {
    fn drop(&mut self) {
        // The window ends by itself when the tray's end of the pipe closes.
        self.clept.kill().ok();
        self.clept.wait().ok();
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

fn clept() -> Command {
    let folder = std::env::var_os("CLEPT_BIN").map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target/release"), PathBuf::from);
    Command::new(folder.join("clept"))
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
        assert!(start.elapsed() < Duration::from_secs(15), "waited too long for {what}");
        wait(5);
    }
}

fn window_process() -> bool {
    Command::new("pgrep").args(["-x", "clept-window"]).output().unwrap().status.success()
}

impl Running {
    /// Without settings it is the first run.
    fn start(settings: Option<Settings>) -> Running {
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        // Use the same key for the whole run. Polling the history every 5 ms
        // must not open a new Secret Service session each time.
        let key = clept::key::load().unwrap().unwrap_or_else(|| clept::key::create().unwrap());
        let dir = std::env::temp_dir().join(format!("clept test {}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(settings) = settings {
            settings.save(&dir.join("settings.txt")).unwrap();
        }
        until("the Clept before this one to end", || (!window_process()).then_some(()));
        // It would choose Wayland's clipboard otherwise, and these tests use the one of X11.
        let clept = clept().env("CLEPT_DIR", &dir).env_remove("WAYLAND_DISPLAY").spawn().unwrap();
        until("the window's process", || window_process().then_some(()));
        // The hotkey comes before that process, and what was on the clipboard counts as old until now.
        wait(500);
        Running { _turn: turn, clept, desktop: Desktop::new(), dir, key }
    }

    fn copy_text(&self, text: &str) {
        copy(&[(TEXT, text.as_bytes())]);
    }

    fn until_text(&self, text: &str) {
        until("the item on the clipboard", || (self.desktop.read(TEXT)? == text.as_bytes()).then_some(()));
    }

    fn history(&self) -> (Store, Index) {
        let store = Store::open(&self.dir.join("history"), &self.key).unwrap();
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

    /// Picks something with keys, of which the last one closes the list.
    fn pick(&self, keys: &[u8]) {
        self.desktop.hotkey();
        self.desktop.press(keys);
        self.desktop.until_closed();
    }
}

// ---- another program that copies ---------------------------------------------------

/// Offers these types until somebody else copies, on a thread and a connection of its own.
fn copy(types: &[(&str, &[u8])]) {
    let types: Vec<(String, Vec<u8>)> = types.iter().map(|&(name, bytes)| (name.to_owned(), bytes.to_vec())).collect();
    let (ready, has_it) = channel();
    std::thread::spawn(move || {
        let (x, screen) = x11rb::connect(None).unwrap();
        let atoms = Atoms::new(&x).unwrap().reply().unwrap();
        let window = hidden_window(&x, screen);
        let atom = |name: &str| x.intern_atom(false, name.as_bytes()).unwrap().reply().unwrap().atom;
        let types: Vec<(Atom, Vec<u8>)> = types.into_iter().map(|(name, bytes)| (atom(&name), bytes)).collect();
        x.set_selection_owner(window, atoms.CLIPBOARD, CURRENT_TIME).unwrap().check().unwrap();
        ready.send(()).unwrap();
        loop {
            match x.wait_for_event().unwrap() {
                Event::SelectionRequest(request) => {
                    let (to, property) = (request.requestor, request.property);
                    let found = types.iter().find(|(kind, _)| *kind == request.target);
                    if request.target == atoms.TARGETS {
                        let all: Vec<Atom> = types.iter().map(|(kind, _)| *kind).collect();
                        x.change_property32(PropMode::REPLACE, to, property, AtomEnum::ATOM, &all).unwrap();
                    } else if let Some((kind, bytes)) = found {
                        x.change_property8(PropMode::REPLACE, to, property, *kind, bytes).unwrap();
                    }
                    answer(&x, request, request.target == atoms.TARGETS || found.is_some());
                }
                Event::SelectionClear(_) => return,
                _ => {}
            }
        }
    });
    has_it.recv().unwrap();
}

fn answer(x: &RustConnection, request: SelectionRequestEvent, given: bool) {
    let answer = SelectionNotifyEvent {
        response_type: SELECTION_NOTIFY_EVENT,
        sequence: 0,
        time: request.time,
        requestor: request.requestor,
        selection: request.selection,
        target: request.target,
        property: if given { request.property } else { NONE },
    };
    x.send_event(false, request.requestor, EventMask::NO_EVENT, answer).unwrap();
    x.flush().unwrap();
}

fn hidden_window(x: &RustConnection, screen: usize) -> Window {
    let window = x.generate_id().unwrap();
    let root = x.setup().roots[screen].root;
    x.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new()).unwrap().check().unwrap();
    window
}

// ---- the desktop ---------------------------------------------------------------------

/// A window's left, top, width and height.
type Area = [i32; 4];

struct Desktop {
    x: RustConnection,
    root: Window,
    /// Asks for the clipboard.
    window: Window,
    atoms: Atoms,
}

impl Desktop {
    fn new() -> Desktop {
        let (x, screen) = x11rb::connect(None).unwrap();
        let atoms = Atoms::new(&x).unwrap().reply().unwrap();
        let (root, window) = (x.setup().roots[screen].root, hidden_window(&x, screen));
        Desktop { x, root, window, atoms }
    }

    /// The clipboard as one type, or None when it has no such.
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        let kind = self.x.intern_atom(false, name.as_bytes()).unwrap().reply().unwrap().atom;
        self.x.convert_selection(self.window, self.atoms.CLIPBOARD, kind, self.atoms.HERE, CURRENT_TIME).unwrap().check().unwrap();
        let property = until("an answer about the clipboard", || match self.x.poll_for_event().unwrap()? {
            Event::SelectionNotify(answer) if answer.target == kind => Some(answer.property),
            _ => None,
        });
        if property == NONE {
            return None;
        }
        Some(self.x.get_property(true, self.window, property, AtomEnum::ANY, 0, u32::MAX / 4).unwrap().reply().unwrap().value)
    }

    fn windows(&self, property: Atom) -> Vec<Window> {
        let found = self.x.get_property(false, self.root, property, AtomEnum::WINDOW, 0, 4096).unwrap().reply().unwrap();
        found.value32().map(|windows| windows.collect()).unwrap_or_default()
    }

    /// The second part of WM_CLASS. A window that has just closed has none.
    fn class(&self, window: Window) -> Option<String> {
        let class = self.x.get_property(false, window, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256).unwrap().reply().ok()?;
        Some(String::from_utf8_lossy(class.value.split(|&byte| byte == 0).nth(1)?).into_owned())
    }

    /// Of the window with the keyboard.
    fn front(&self) -> Option<String> {
        self.class(*self.windows(self.atoms._NET_ACTIVE_WINDOW).first()?)
    }

    fn area(&self, class: &str) -> Option<Area> {
        let windows = self.windows(self.atoms._NET_CLIENT_LIST);
        let window = windows.into_iter().find(|&window| self.class(window).is_some_and(|found| found.eq_ignore_ascii_case(class)))?;
        let shown = self.x.get_window_attributes(window).unwrap().reply().ok()?.map_state == MapState::VIEWABLE;
        let size = self.x.get_geometry(window).unwrap().reply().ok()?;
        let at = self.x.translate_coordinates(window, self.root, 0, 0).unwrap().reply().ok()?;
        shown.then_some([at.dst_x.into(), at.dst_y.into(), size.width.into(), size.height.into()])
    }

    fn list(&self) -> Option<Area> {
        self.area(&format!("{ID}.list"))
    }

    fn settings_open(&self) -> bool {
        self.front().as_deref() == Some(ID)
    }

    /// Presses or lets go of a key as a keyboard does.
    fn key(&self, key: u8, down: bool) {
        let what = if down { KEY_PRESS_EVENT } else { KEY_RELEASE_EVENT };
        self.x.xtest_fake_input(what, key, CURRENT_TIME, self.root, 0, 0, 0).unwrap().check().unwrap();
        wait(15);
    }

    fn press_with(&self, held: &[u8], key: u8) {
        held.iter().for_each(|&held| self.key(held, true));
        self.key(key, true);
        self.key(key, false);
        held.iter().rev().for_each(|&held| self.key(held, false));
    }

    fn press(&self, keys: &[u8]) {
        keys.iter().for_each(|&key| self.press_with(&[], key));
    }

    fn open_with(&self, held: &[u8], key: u8) -> Area {
        self.press_with(held, key);
        let area = until("the list", || self.list());
        // Until it has the keyboard, and the rows are drawn.
        wait(200);
        area
    }

    fn hotkey(&self) -> Area {
        self.open_with(&[SUPER], V)
    }

    fn until_closed(&self) {
        until("the list to close", || self.list().is_none().then_some(()));
    }

    /// From the list.
    fn open_settings(&self) {
        self.press_with(&[CTRL], COMMA);
        until("the settings in front", || self.settings_open().then_some(()));
        wait(300);
        assert!(self.list().is_none());
    }

    fn close_settings(&self) {
        self.press(&[ESCAPE]);
        until("the settings to close", || (!self.settings_open()).then_some(()));
    }

    fn point_at(&self, x: i16, y: i16) {
        self.x.warp_pointer(NONE, self.root, 0, 0, 0, 0, x, y).unwrap().check().unwrap();
    }
}

/// Mousepad with an empty file.
struct Field<'a> {
    desktop: &'a Desktop,
    file: PathBuf,
    /// The thread that waits for it to end.
    ended: Receiver<()>,
}

/// As X11 and its desktop file call it.
const EDITOR: [&str; 2] = ["Mousepad", "org.xfce.mousepad"];

impl Field<'_> {
    fn new(run: &Running) -> Field<'_> {
        let file = run.dir.join("field.txt");
        std::fs::write(&file, "").unwrap();
        // It keeps its settings in memory, or it would ask whether to bring back what the last test left in it.
        let mut editor = Command::new("mousepad").env("GSETTINGS_BACKEND", "memory").arg("--disable-server").arg(&file).spawn().unwrap();
        let (tell, ended) = channel();
        std::thread::spawn(move || {
            editor.wait().ok();
            tell.send(()).ok();
        });
        let field = Field { desktop: &run.desktop, file, ended };
        until("Mousepad in front", || field.in_front().then_some(()));
        wait(500);
        field
    }

    fn in_front(&self) -> bool {
        self.desktop.front().is_some_and(|front| EDITOR.iter().any(|name| front.eq_ignore_ascii_case(name)))
    }

    /// Saves it and reads the file.
    fn text(&self) -> String {
        self.desktop.press_with(&[CTRL], S);
        wait(150);
        std::fs::read_to_string(&self.file).unwrap().trim_end_matches('\n').to_owned()
    }

    /// Waits for this text, sees that nothing follows it, and empties the field.
    fn expect(&self, text: &str) {
        until(&format!("{text:?} in Mousepad"), || (self.text() == text).then_some(()));
        wait(500);
        assert_eq!(self.text(), text);
        self.desktop.press_with(&[CTRL], A);
        self.desktop.press(&[BACKSPACE]);
        until("Mousepad to be empty", || self.text().is_empty().then_some(()));
    }

    fn quit(&self) {
        Command::new("pkill").args(["-x", "mousepad"]).status().unwrap();
        self.ended.recv_timeout(Duration::from_secs(15)).expect("Mousepad ends");
    }
}

impl Drop for Field<'_> {
    fn drop(&mut self) {
        Command::new("pkill").args(["-x", "mousepad"]).status().ok();
    }
}

// ---- the tests -------------------------------------------------------------------

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn settings_keep_the_picker_alive_until_both_windows_close() {
    let run = Running::start(Some(Settings { paste: false, at_cursor: false, size: (512, 360), ..Settings::default() }));
    run.copy_text("first");
    run.newest(1);
    let before = run.desktop.hotkey();
    run.desktop.open_settings();
    wait(16_000);
    assert!(run.desktop.settings_open());
    run.desktop.close_settings();
    wait(3_000);
    until("the idle window to exit", || (!window_process()).then_some(()));

    run.copy_text("second");
    run.newest(2);
    assert_eq!(run.desktop.hotkey(), before);
    run.desktop.press(&[DOWN, ENTER]);
    run.desktop.until_closed();
    run.until_text("first");
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn copies_stay_in_order_while_the_history_is_locked() {
    let run = Running::start(Some(Settings::default()));
    let lock = std::fs::File::options().read(true).write(true).open(run.dir.join("history/lock")).unwrap();
    lock.lock().unwrap();
    for text in ["first", "second", "third", "fourth"] {
        run.copy_text(text);
        wait(300);
    }
    drop(lock);
    run.copy_text("last");
    until("the last copy", || (run.kept().first()?.text == "last").then_some(()));
    let texts = run.kept().into_iter().map(|clip| clip.text).collect::<Vec<_>>();
    assert_eq!(texts, ["last", "fourth", "third", "second", "first"]);
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn copies_are_kept_and_put_back() {
    let run = Running::start(Some(Settings { paste: false, ..Settings::default() }));
    let text = "Mañana, 👩‍👩‍👧";
    let (html, rtf) = (b"<b>hi</b>", br"{\rtf1 {\b hi}}");

    // Text and formatting among types Clept does not read.
    copy(&[("application/x-editor", b"style"), (RTF, rtf), (TEXT, text.as_bytes()), (HTML, html)]);
    let kept = run.newest(1);
    assert_eq!((kept.kind, kept.text.as_str()), (Kind::Text, text));
    let formats = [("text", text.as_bytes()), (HTML, html), (RTF, rtf)];
    assert_eq!(kept.formats, formats.map(|(name, bytes)| (name.to_owned(), bytes.to_vec())));

    // A password.
    copy(&[(TEXT, b"hunter2"), (PRIVATE, b"secret")]);
    wait(400);

    // Files, as file managers write them.
    copy(&[(URIS, b"file:///tmp/P%C3%BAblico%20a.txt\r\nfile:///tmp/folder\r\n")]);
    let kept = run.newest(2);
    assert_eq!((kept.kind, kept.size), (Kind::Files, (2, 0)));
    assert_eq!(kept.formats, [("files".to_owned(), "/tmp/Público a.txt\n/tmp/folder".into())]);

    // A picture, two pixels wide.
    let picture = png();
    copy(&[(PNG, &picture)]);
    let kept = run.newest(3);
    assert_eq!((kept.kind, kept.size), (Kind::Image, (2, 1)));

    // Pick the picture, one below the text just copied.
    run.copy_text("something else");
    run.newest(4);
    run.pick(&[DOWN, ENTER]);
    assert_eq!(until("the picture", || run.desktop.read(PNG)), picture);

    // Picking moved it to the top, so the files are third now and the text is last.
    run.moved_up(Kind::Image);
    run.pick(&[DOWN, DOWN, ENTER]);
    let uris = String::from_utf8(until("the files", || run.desktop.read(URIS))).unwrap();
    assert_eq!(uris.lines().collect::<Vec<_>>(), ["file:///tmp/P%C3%BAblico%20a.txt", "file:///tmp/folder"]);

    // The text comes back with its formatting, and nothing is kept twice.
    run.moved_up(Kind::Files);
    run.pick(&[PAGE_DOWN, ENTER]);
    run.until_text(text);
    assert_eq!((run.desktop.read(HTML), run.desktop.read(RTF)), (Some(html.to_vec()), Some(rtf.to_vec())));
    assert_eq!(run.moved_up(Kind::Text).formats.len(), 3);

    // Delete it. The first Escape answers the question with no, and the second closes the list.
    run.pick(&[DELETE, ESCAPE, ESCAPE]);
    wait(300);
    assert_eq!(run.newest(4).kind, Kind::Text);
    run.pick(&[DELETE, ENTER, ESCAPE]);
    until("the text to go", || (run.count() == 3).then_some(()));
    assert_eq!(run.newest(3).kind, Kind::Files);
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn a_new_copy_has_its_own_privacy_hint() {
    let run = Running::start(Some(Settings::default()));
    let Desktop { x, window, atoms, .. } = &run.desktop;
    x.set_selection_owner(*window, atoms.CLIPBOARD, CURRENT_TIME).unwrap().check().unwrap();
    let request = until("Clept to ask for the first copy's types", || match x.poll_for_event().unwrap()? {
        Event::SelectionRequest(request) if request.target == atoms.TARGETS => Some(request),
        _ => None,
    });

    // The second owner takes over before the first owner answers. Reading
    // its text with the first owner's types would miss the password hint.
    copy(&[(TEXT, b"private"), (PRIVATE, b"secret")]);
    let text = x.intern_atom(false, TEXT.as_bytes()).unwrap().reply().unwrap().atom;
    x.change_property32(PropMode::REPLACE, request.requestor, request.property, AtomEnum::ATOM, &[text]).unwrap();
    answer(x, request, true);
    wait(400);
    run.copy_text("public");
    assert_eq!(run.newest(1).text, "public");
}

/// A red and a blue pixel, with metadata that must survive a paste.
fn png() -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, 2, 1);
    encoder.set_color(png::ColorType::Rgb);
    encoder.add_itxt_chunk("Description".into(), "赤と青".into()).unwrap();
    encoder.write_header().unwrap().write_image_data(&[255, 0, 0, 0, 0, 255]).unwrap();
    file
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn a_picked_item_is_pasted() {
    let run = Running::start(Some(Settings::default()));
    let desktop = &run.desktop;
    for (count, text) in ["three", "two", "one"].into_iter().enumerate() {
        copy(&[(TEXT, text.as_bytes()), (HTML, format!("<b>{text}</b>").as_bytes())]);
        run.newest(count + 1);
    }
    let field = Field::new(&run);

    run.pick(&[ENTER]);
    field.expect("one");

    // Several, in the order they were marked: one is on top, then two and three.
    run.pick(&[DOWN, TAB, UP, UP, TAB, ENTER]);
    field.expect("two\none");
    // Both moved up, and what was pasted together is not kept as one.
    let kept = until("both to move up", || Some(run.newest(3)).filter(|clip| clip.text == "one").map(|_| run.kept()));
    assert_eq!(kept.iter().map(|clip| clip.text.as_str()).collect::<Vec<_>>(), ["one", "two", "three"]);

    // It waits until Shift is up, or this would be another key press. Clept gives up after a second.
    desktop.hotkey();
    desktop.key(SHIFT, true);
    desktop.press(&[ENTER]);
    desktop.until_closed();
    wait(400);
    desktop.key(SHIFT, false);
    field.expect("one");
    assert_eq!(desktop.read(HTML), None);

    // Turned off in the settings, as the user does it.
    desktop.hotkey();
    desktop.open_settings();
    // The first press goes to the hotkey, and the others to what is below it.
    desktop.press(&[DOWN, DOWN, DOWN, ENTER]);
    until("the setting to be saved", || (!run.settings().paste).then_some(()));
    desktop.close_settings();
    until("Mousepad in front", || field.in_front().then_some(()));
    run.pick(&[DOWN, DOWN, ENTER]);
    run.until_text("three");
    wait(1000);
    assert_eq!(field.text(), "");

    // Without a program to go back to, the list still works.
    desktop.hotkey();
    field.quit();
    desktop.press(&[ESCAPE]);
    desktop.until_closed();
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn deleting_marked_clips_keeps_the_filtered_selection() {
    let run = Running::start(Some(Settings { ask_delete: false, ..Settings::default() }));
    let desktop = &run.desktop;
    for (count, text) in ["one", "two", "three", "four"].into_iter().enumerate() {
        run.copy_text(text);
        run.newest(count + 1);
    }
    let field = Field::new(&run);
    desktop.hotkey();
    // Mark four and two, then narrow the search to one before deleting the marks.
    desktop.press(&[TAB, DOWN, TAB, O, N, DELETE]);
    until("both marked clips to go", || (run.count() == 2).then_some(()));
    assert_eq!(run.kept().iter().map(|clip| clip.text.as_str()).collect::<Vec<_>>(), ["three", "one"]);
    desktop.press(&[ENTER]);
    desktop.until_closed();
    field.expect("one");
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn delete_is_for_selected_search_text_first() {
    let run = Running::start(Some(Settings { ask_delete: false, ..Settings::default() }));
    let desktop = &run.desktop;
    for (count, text) in ["one", "two"].into_iter().enumerate() {
        run.copy_text(text);
        run.newest(count + 1);
    }
    let field = Field::new(&run);
    desktop.hotkey();
    desktop.press(&[O, N]);
    desktop.press_with(&[CTRL], A);
    desktop.press(&[DELETE]);
    wait(500);
    assert_eq!(run.count(), 2, "Delete deleted a clip");
    // The search is empty, or "two" would not be in the list.
    desktop.press(&[ENTER]);
    desktop.until_closed();
    field.expect("two");
    // With nothing selected it deletes the clip.
    desktop.hotkey();
    desktop.press(&[O, N, DELETE]);
    until("the clip to go", || (run.count() == 1).then_some(()));
    desktop.press(&[ESCAPE]);
    desktop.until_closed();
    assert_eq!(run.kept()[0].text, "two");
}

/// The text cursor itself needs IBus and a program that speaks to it, so here nobody tells where it is.
#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn the_list_opens_at_the_pointer_or_near_the_top() {
    use x11rb::properties::{WmSizeHints, WmSizeHintsSpecification};

    let open = |at_cursor: bool| {
        // Small, so that it fits below the pointer on a small screen too.
        let run = Running::start(Some(Settings { size: SIZE_MIN, at_cursor, ..Settings::default() }));
        run.desktop.point_at(200, 100);
        let area = run.desktop.hotkey();
        let window = run.desktop.windows(run.desktop.atoms._NET_ACTIVE_WINDOW)[0];
        let hints = WmSizeHints::get_normal_hints(&run.desktop.x, window).unwrap().reply().unwrap().unwrap();
        assert!(matches!(hints.position, Some((WmSizeHintsSpecification::UserSpecified, ..))));
        assert_eq!(hints.min_size, Some((area[2], area[3])));
        run.desktop.press(&[ESCAPE]);
        run.desktop.until_closed();
        let screen = run.desktop.x.get_geometry(run.desktop.root).unwrap().reply().unwrap();
        (area, i32::from(screen.width))
    };
    let ([x, y, ..], _) = open(true);
    // How far below depends on the scaling.
    assert!(x == 200 && (100..120).contains(&y), "the list at {x}, {y}");
    let ([x, _, width, _], screen) = open(false);
    assert!((2 * x + width - screen).abs() <= 2, "not in the middle: {x}, {width} wide");
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn a_history_in_memory_leaves_no_file() {
    let settings = Settings { memory_only: true, skip_private: false, paste: false, ..Settings::default() };
    let run = Running::start(Some(settings));
    // Private ones are kept too, as the user chose that.
    copy(&[(TEXT, b"hunter2"), (PRIVATE, b"secret")]);
    wait(400);
    run.copy_text("something else");
    wait(400);
    run.pick(&[DOWN, ENTER]);
    run.until_text("hunter2");
    assert!(!run.dir.join("history").exists());
}

#[test]
#[ignore = "takes over the clipboard and the keyboard, see the top of this file"]
fn copies_from_an_ignored_program_are_not_kept() {
    // The name the user reads has no say in it.
    let ignored = EDITOR.map(|file| Program { file: file.into(), name: "Another name".into() }).into();
    let mut settings = Settings { ignore_programs: true, ignored, ..Settings::default() };
    let run = Running::start(Some(settings.clone()));
    // The program in front counts as the one that copied, as the test's own window has no name.
    let field = Field::new(&run);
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
    let desktop = &run.desktop;
    run.copy_text("first");
    run.newest(1);
    let field = Field::new(&run);
    desktop.hotkey();
    desktop.open_settings();
    // Super+V stays with Clept while it records, and the settings hear of it.
    desktop.press(&[DOWN, ENTER]);
    wait(300);
    desktop.press_with(&[SUPER], V);
    wait(500);
    assert!(desktop.settings_open() && desktop.list().is_none());
    assert_eq!(run.settings().hotkey, Hotkey::DEFAULT);
    desktop.press(&[ENTER]);
    wait(300);
    desktop.press_with(&[SUPER, SHIFT], F);
    let new = Hotkey::parse("Shift+Super+F").unwrap();
    until("the hotkey to be saved", || (run.settings().hotkey == new).then_some(()));
    desktop.close_settings();

    until("Mousepad in front", || field.in_front().then_some(()));
    desktop.open_with(&[SUPER, SHIFT], F);
    desktop.press(&[ENTER]);
    desktop.until_closed();
    field.expect("first");
    // The old one is free again.
    desktop.press_with(&[SUPER], V);
    wait(500);
    assert!(desktop.list().is_none());
}
