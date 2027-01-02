//! The tray and picker exchange messages through a pipe. Each starts with a line of words,
//! followed by the number of bytes named in the line.

use std::io::{BufRead, BufReader, Error, ErrorKind, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, TryLockError};

use crate::inspect::{InspectRequest, InspectedClip, InspectedContent};
use crate::preview::Preview;
use crate::settings::{Program, Settings};
use crate::store::{Change, ListCursor, Store};

/// From the tray to the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToWindow {
    /// The bytes of an Index, and how many clips the window asked to remove that this list answers, in the
    /// order it asked. The window leaves out the others until then.
    List(Vec<u8>, usize),
    /// The first-page rows of a larger Index, sent ahead of Show on a cold start so the window
    /// can paint immediately and then request the full list with `ToTray::Ready`.
    ListPrefix(Vec<u8>),
    /// The tray has finished loading its initial history and no shortcut is waiting.
    Prepare,
    /// The answer to ToTray::Preview. None when the clip has none.
    Preview { request: PreviewRequest, preview: Option<Preview> },
    /// A first-page preview decoded proactively by the tray during cold start.
    PreloadPreview { request: PreviewRequest, preview: Option<Preview> },
    /// The answer to ToTray::Inspect for the on-demand preview overlay.
    Inspected(InspectedClip),
    Settings(Panel),
    /// The user pressed Win+V as the new hotkey. Windows tells no window about that.
    WinV,
    Show(Page),
}

/// One of the two windows of its process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    List {
        /// Where the user types, or else the mouse pointer. None when nobody knows.
        spot: Option<Spot>,
        /// Stands for what is below the list: an HWND on Windows, a number of the tray's own on Linux, and
        /// a process on macOS. The window returns it with a pick, as the list may open elsewhere before all
        /// of that is pasted.
        into: i32,
    },
    Settings,
}

/// A place in a line of text, or the mouse pointer with no height, in pixels of the desktop, or in
/// points on macOS. They are negative on a screen left of the main one or above it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    pub x: i32,
    pub top: i32,
    pub bottom: i32,
}

/// The settings, and what the user has to know to change them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Panel {
    pub settings: Settings,
    /// Programs that can be ignored.
    pub programs: Vec<Program>,
    /// How many clips are on disk while nothing is saved there.
    pub left_on_disk: usize,
    /// Another program has the hotkey.
    pub hotkey_taken: bool,
    /// Only the desktop can set a hotkey, as some on Linux say. Then nobody here knows which one it is.
    pub hotkey_by_desktop: bool,
}

/// A reply belongs to one clip in the list and one preview size. A later request
/// can supersede it while the tray is still decoding the image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewRequest {
    pub hash: u64,
    pub time: u64,
    pub pinned: bool,
    pub fit: (u32, u32),
}

impl std::fmt::Display for PreviewRequest {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{:x} {} {} {} {}", self.hash, self.time, self.pinned, self.fit.0, self.fit.1)
    }
}

/// From the window to the tray.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToTray {
    /// The picker painted its first frame from a `ListPrefix` and is ready for the full index.
    Ready,
    /// Both windows have been closed since this many Show messages.
    Idle(u64),
    /// The list is off the screen, and has been since this many Show messages. Only on macOS, where the program
    /// below stays in front while the list has the keyboard, so nothing else tells the tray.
    Closed(u64),
    /// The clips the user picked, in order. `plain` leaves out their HTML and RTF. `into` came with the
    /// list they were picked from.
    Pick { hashes: Vec<u64>, plain: bool, into: i32 },
    Change { hashes: Vec<u64>, change: Change },
    Preview(PreviewRequest),
    /// The window no longer has these rows in its preview cache.
    CancelPreviews(Vec<u64>),
    /// Asks the tray to lazily read and inspect one clip for the full preview overlay.
    Inspect(InspectRequest),
    /// Asks for ToWindow::Show(Page::Settings), with a new Panel before it.
    OpenSettings,
    Settings(Settings),
    /// The user is about to press a new hotkey, or has. Meanwhile the tray lets go of the old one, and
    /// says when Win+V was pressed on Windows.
    Recording(bool),
    /// The user wants the clips gone that are on disk while nothing is saved there, and has confirmed it.
    DeleteFromDisk,
    OpenSettingsFile,
}

/// More than any message has. A longer one means that the two ends no longer understand each other.
const LENGTH_MAX: usize = 1 << 30;

pub(crate) fn send(out: &mut impl Write, line: String, rest: &[u8]) -> Result<(), Error> {
    // One write for a short message, so it is one step for the other end too.
    let mut bytes = line.into_bytes();
    bytes.push(b'\n');
    if rest.len() < 4096 {
        bytes.extend(rest);
        out.write_all(&bytes)?;
    } else {
        out.write_all(&bytes)?;
        out.write_all(rest)?;
    }
    out.flush()
}

/// The words of a line, taken from the front. A missing or wrong one is an error.
pub(crate) struct Words<'a>(pub(crate) std::str::SplitAsciiWhitespace<'a>);

impl Words<'_> {
    pub(crate) fn number<T: std::str::FromStr>(&mut self) -> Result<T, Error> {
        self.0.next().and_then(|word| word.parse().ok()).ok_or(ErrorKind::InvalidData.into())
    }

    fn hash(&mut self) -> Result<u64, Error> {
        self.0.next().and_then(|word| u64::from_str_radix(word, 16).ok()).ok_or(ErrorKind::InvalidData.into())
    }

    fn flag(&mut self) -> Result<bool, Error> {
        match self.number::<u8>()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(ErrorKind::InvalidData.into()),
        }
    }

    fn preview_request(&mut self) -> Result<PreviewRequest, Error> {
        Ok(PreviewRequest {
            hash: self.hash()?, time: self.number()?, pinned: self.number()?, fit: (self.number()?, self.number()?),
        })
    }

    fn preview(&mut self, input: &mut impl Read) -> Result<Preview, Error> {
        let size = (self.number::<u32>()?, self.number::<u32>()?);
        let length = usize::try_from(size.0)
            .ok()
            .and_then(|width| usize::try_from(size.1).ok()?.checked_mul(width)?.checked_mul(4))
            .ok_or(ErrorKind::InvalidData)?;
        Ok(Preview { size, rgba: read(input, length)? })
    }

    /// All that are left.
    fn hashes(self) -> Result<Vec<u64>, Error> {
        self.0.map(|word| u64::from_str_radix(word, 16).map_err(|_| ErrorKind::InvalidData.into())).collect()
    }

    /// The bytes after the line, as many as the next word says.
    fn rest(&mut self, input: &mut impl Read) -> Result<Vec<u8>, Error> {
        read(input, self.number()?)
    }

    pub(crate) fn text(&mut self, input: &mut impl Read) -> Result<String, Error> {
        String::from_utf8(self.rest(input)?).map_err(|_| ErrorKind::InvalidData.into())
    }

    fn settings(&mut self, input: &mut impl Read) -> Result<Settings, Error> {
        Settings::parse(&self.text(input)?).map_err(|_| ErrorKind::InvalidData.into())
    }
}

fn read(input: &mut impl Read, length: usize) -> Result<Vec<u8>, Error> {
    if length > LENGTH_MAX {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; length];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// An error when the other end has closed the pipe, too.
pub(crate) fn line(input: &mut impl BufRead) -> Result<String, Error> {
    let mut line = String::new();
    if input.read_line(&mut line)? == 0 { Err(ErrorKind::UnexpectedEof.into()) } else { Ok(line) }
}

impl ToWindow {
    pub fn send(&self, out: &mut impl Write) -> Result<(), Error> {
        match self {
            ToWindow::List(index, removed) => send(out, format!("list {removed} {}", index.len()), index),
            ToWindow::ListPrefix(index) => send(out, format!("list-prefix {}", index.len()), index),
            ToWindow::Prepare => send(out, "prepare".into(), &[]),
            ToWindow::Preview { request, preview: None } => send(out, format!("no-preview {request}"), &[]),
            ToWindow::Preview { request, preview: Some(Preview { size, rgba }) } => {
                send(out, format!("preview {request} {} {}", size.0, size.1), rgba)
            }
            ToWindow::PreloadPreview { request, preview: None } => send(out, format!("no-preload-preview {request}"), &[]),
            ToWindow::PreloadPreview { request, preview: Some(Preview { size, rgba }) } => {
                send(out, format!("preload-preview {request} {} {}", size.0, size.1), rgba)
            }
            ToWindow::Inspected(InspectedClip { hash, content }) => match content {
                InspectedContent::Text { text, total_chars, total_lines, total_bytes, truncated } => send(
                    out,
                    format!(
                        "inspected-text {hash:x} {total_chars} {total_lines} {total_bytes} {} {}",
                        u8::from(*truncated),
                        text.len()
                    ),
                    text.as_bytes(),
                ),
                InspectedContent::Files { paths, count, truncated } => send(
                    out,
                    format!("inspected-files {hash:x} {count} {} {}", u8::from(*truncated), paths.len()),
                    paths.as_bytes(),
                ),
                InspectedContent::Image { original_size: (ow, oh), preview: Some(Preview { size: (pw, ph), rgba }) } => {
                    send(out, format!("inspected-image {hash:x} {ow} {oh} {pw} {ph}"), rgba)
                }
                InspectedContent::Image { original_size: (ow, oh), preview: None } => {
                    send(out, format!("inspected-no-image {hash:x} {ow} {oh}"), &[])
                }
                InspectedContent::Missing => send(out, format!("inspected-missing {hash:x}"), &[]),
            },
            ToWindow::Settings(panel) => {
                let settings = panel.settings.to_string();
                let programs: String = panel.programs.iter().map(|program| format!("{program}\n")).collect();
                let (taken, by_desktop) = (panel.hotkey_taken as u8, panel.hotkey_by_desktop as u8);
                let (left, lengths) = (panel.left_on_disk, (settings.len(), programs.len()));
                let line = format!("settings {left} {taken} {by_desktop} {} {}", lengths.0, lengths.1);
                send(out, line, (settings + &programs).as_bytes())
            }
            ToWindow::WinV => send(out, "win-v".into(), &[]),
            ToWindow::Show(Page::List { spot: None, into }) => send(out, format!("show-list {into}"), &[]),
            ToWindow::Show(Page::List { spot: Some(Spot { x, top, bottom }), into }) => {
                send(out, format!("show-list-at {x} {top} {bottom} {into}"), &[])
            }
            ToWindow::Show(Page::Settings) => send(out, "show-settings".into(), &[]),
        }
    }

    pub fn receive(input: &mut impl BufRead) -> Result<ToWindow, Error> {
        let line = line(input)?;
        let mut words = Words(line.split_ascii_whitespace());
        Ok(match words.0.next() {
            Some("list") => {
                let removed = words.number()?;
                ToWindow::List(words.rest(input)?, removed)
            }
            Some("list-prefix") => ToWindow::ListPrefix(words.rest(input)?),
            Some("prepare") => ToWindow::Prepare,
            Some("no-preview") => ToWindow::Preview { request: words.preview_request()?, preview: None },
            Some("preview") => {
                ToWindow::Preview { request: words.preview_request()?, preview: Some(words.preview(input)?) }
            }
            Some("no-preload-preview") => ToWindow::PreloadPreview { request: words.preview_request()?, preview: None },
            Some("preload-preview") => {
                ToWindow::PreloadPreview { request: words.preview_request()?, preview: Some(words.preview(input)?) }
            }
            Some("inspected-text") => ToWindow::Inspected(InspectedClip {
                hash: words.hash()?,
                content: InspectedContent::Text {
                    total_chars: words.number()?,
                    total_lines: words.number()?,
                    total_bytes: words.number()?,
                    truncated: words.flag()?,
                    text: words.text(input)?,
                },
            }),
            Some("inspected-files") => ToWindow::Inspected(InspectedClip {
                hash: words.hash()?,
                content: InspectedContent::Files {
                    count: words.number()?,
                    truncated: words.flag()?,
                    paths: words.text(input)?,
                },
            }),
            Some("inspected-image") => ToWindow::Inspected(InspectedClip {
                hash: words.hash()?,
                content: InspectedContent::Image {
                    original_size: (words.number()?, words.number()?),
                    preview: Some(words.preview(input)?),
                },
            }),
            Some("inspected-no-image") => ToWindow::Inspected(InspectedClip {
                hash: words.hash()?,
                content: InspectedContent::Image {
                    original_size: (words.number()?, words.number()?),
                    preview: None,
                },
            }),
            Some("inspected-missing") => {
                ToWindow::Inspected(InspectedClip { hash: words.hash()?, content: InspectedContent::Missing })
            }
            Some("settings") => {
                let left_on_disk = words.number()?;
                let (hotkey_taken, hotkey_by_desktop) = (words.number::<u8>()? == 1, words.number::<u8>()? == 1);
                ToWindow::Settings(Panel {
                    settings: words.settings(input)?,
                    programs: words.text(input)?.lines().map(Program::parse).collect(),
                    left_on_disk,
                    hotkey_taken,
                    hotkey_by_desktop,
                })
            }
            Some("win-v") => ToWindow::WinV,
            Some("show-list") => ToWindow::Show(Page::List { spot: None, into: words.number()? }),
            Some("show-list-at") => {
                let spot = Spot { x: words.number()?, top: words.number()?, bottom: words.number()? };
                ToWindow::Show(Page::List { spot: Some(spot), into: words.number()? })
            }
            Some("show-settings") => ToWindow::Show(Page::Settings),
            _ => return Err(ErrorKind::InvalidData.into()),
        })
    }
}

impl ToTray {
    pub fn send(&self, out: &mut impl Write) -> Result<(), Error> {
        let about = |what: &str, hashes: &[u64]| {
            what.to_owned() + &hashes.iter().map(|hash| format!(" {hash:x}")).collect::<String>()
        };
        match self {
            ToTray::Ready => send(out, "ready".into(), &[]),
            ToTray::Idle(shows) => send(out, format!("idle {shows}"), &[]),
            ToTray::Closed(shows) => send(out, format!("closed {shows}"), &[]),
            ToTray::Pick { hashes, plain, into } => {
                send(out, about(&format!("{} {into}", if *plain { "pick-plain" } else { "pick" }), hashes), &[])
            }
            ToTray::Change { hashes, change } => {
                let change = match change {
                    Change::Remove => "remove",
                    Change::Pin => "pin",
                    Change::Unpin => "unpin",
                };
                send(out, about(change, hashes), &[])
            }
            ToTray::Preview(request) => send(out, format!("preview {request}"), &[]),
            ToTray::CancelPreviews(hashes) => send(out, about("cancel-previews", hashes), &[]),
            ToTray::Inspect(request) => send(out, format!("inspect {request}"), &[]),
            ToTray::OpenSettings => send(out, "open-settings".into(), &[]),
            ToTray::Settings(settings) => {
                let settings = settings.to_string();
                send(out, format!("settings {}", settings.len()), settings.as_bytes())
            }
            ToTray::Recording(true) => send(out, "recording".into(), &[]),
            ToTray::Recording(false) => send(out, "recorded".into(), &[]),
            ToTray::DeleteFromDisk => send(out, "delete-from-disk".into(), &[]),
            ToTray::OpenSettingsFile => send(out, "open-settings-file".into(), &[]),
        }
    }

    pub fn receive(input: &mut impl BufRead) -> Result<ToTray, Error> {
        let line = line(input)?;
        let mut words = Words(line.split_ascii_whitespace());
        Ok(match words.0.next() {
            Some("ready") => ToTray::Ready,
            Some("idle") => ToTray::Idle(words.number()?),
            Some("closed") => ToTray::Closed(words.number()?),
            Some("pick") => ToTray::Pick { into: words.number()?, hashes: words.hashes()?, plain: false },
            Some("pick-plain") => ToTray::Pick { into: words.number()?, hashes: words.hashes()?, plain: true },
            Some("remove") => ToTray::Change { hashes: words.hashes()?, change: Change::Remove },
            Some("pin") => ToTray::Change { hashes: words.hashes()?, change: Change::Pin },
            Some("unpin") => ToTray::Change { hashes: words.hashes()?, change: Change::Unpin },
            Some("preview") => ToTray::Preview(words.preview_request()?),
            Some("cancel-previews") => ToTray::CancelPreviews(words.hashes()?),
            Some("inspect") => {
                ToTray::Inspect(InspectRequest { hash: words.hash()?, fit: (words.number()?, words.number()?) })
            }
            Some("open-settings") => ToTray::OpenSettings,
            Some("settings") => ToTray::Settings(words.settings(input)?),
            Some("recording") => ToTray::Recording(true),
            Some("recorded") => ToTray::Recording(false),
            Some("delete-from-disk") => ToTray::DeleteFromDisk,
            Some("open-settings-file") => ToTray::OpenSettingsFile,
            _ => return Err(ErrorKind::InvalidData.into()),
        })
    }
}

/// macOS ships the menu and picker in one executable.
#[cfg(target_os = "macos")]
pub const PICKER_ARGUMENT: &str = "picker";

/// Xlib otherwise parses the whole Compose table each time the picker starts.
/// Leave custom tables alone since their included files can change independently.
#[cfg(target_os = "linux")]
fn compose_cache() -> Option<std::path::PathBuf> {
    use std::env::var_os;
    use std::os::unix::fs::DirBuilderExt;

    if ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "XCOMPOSECACHE", "XCOMPOSEFILE"].iter().any(|key| var_os(key).is_some())
        || std::env::home_dir()?.join(".XCompose").try_exists().ok()?
    {
        return None;
    }
    let runtime = std::path::PathBuf::from(var_os("XDG_RUNTIME_DIR")?);
    // Xlib interprets an '=' as the start of a cache name override.
    if !runtime.is_absolute() || runtime.as_os_str().as_encoded_bytes().contains(&b'=') {
        return None;
    }
    let cache = runtime.join("clept-compose");
    if !cache.is_dir() {
        std::fs::DirBuilder::new().mode(0o700).create(&cache).ok()?;
    }
    Some(cache)
}

/// Direct `PostMessageW` payload used on Windows so the tray can trigger a clean retained reveal
/// on `clept-window`'s main thread without waiting for the pipe reader thread or event-loop queue.
pub mod win_fast_show {
    use super::Spot;

    pub const MESSAGE_NAME: &str = "CleptFastShow";

    /// Packs an optional `Spot` into `(wparam, lparam)` for `PostMessageW`.
    /// Returns `None` if any coordinate does not fit in `i16`.
    pub fn pack(spot: Option<Spot>) -> Option<(usize, isize)> {
        match spot {
            None => Some((0, 0)),
            Some(Spot { x, top, bottom }) => {
                let x = u32::from(i16::try_from(x).ok()? as u16);
                let top = u32::from(i16::try_from(top).ok()? as u16);
                let bottom = u32::from(i16::try_from(bottom).ok()? as u16);
                let wp = ((x << 16) | top) as usize;
                let lp = ((1u32 << 16) | bottom) as i32 as isize;
                Some((wp, lp))
            }
        }
    }

    pub fn unpack(wparam: usize, lparam: isize) -> Option<Spot> {
        let lp = lparam as i32 as u32;
        if (lp >> 16) == 0 {
            return None;
        }
        let wp = wparam as u32;
        let x = i32::from((wp >> 16) as u16 as i16);
        let top = i32::from((wp & 0xFFFF) as u16 as i16);
        let bottom = i32::from((lp & 0xFFFF) as u16 as i16);
        Some(Spot { x, top, bottom })
    }
}

/// The tray's end.
pub struct Picker {
    on_message: fn(u64, ToTray),
    child: Option<Child>,
    /// How many windows were started. The connection to the last one goes by this number, so none is ever 0. The
    /// system can give a new process the number of an old one while messages of that one are still on their way.
    connections: u64,
    shows: u64,
    /// What `shows` was once the list was last asked for, until the window says that it is closed.
    open: Option<u64>,
    /// How often the list was asked for, of all processes. Never set back, so two openings never look the same.
    openings: u64,
    /// True only when the last message sent to the current picker was `Show(List)` (so no list,
    /// settings, or preview message can still be ahead of a direct fast-show ping in the pipe).
    fast_show_ok: bool,
    list: ListCursor,
}

impl Picker {
    /// `on_message` runs on a thread of its own. It gets the number of the connection, see connection().
    pub const fn new(on_message: fn(u64, ToTray)) -> Picker {
        Picker {
            on_message,
            child: None,
            connections: 0,
            shows: 0,
            open: None,
            openings: 0,
            fast_show_ok: false,
            list: ListCursor::new(),
        }
    }

    pub fn fast_show_ok(&self) -> bool {
        self.fast_show_ok
    }

    pub fn process(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// Which window there is now, to compare with where a message came from. Only process() is for the system.
    pub fn connection(&self) -> Option<u64> {
        self.child.as_ref().map(|_| self.connections)
    }

    /// Starts the window's process, hidden, unless it is running already. Answers its process id, and
    /// whether it is a new one, which knows nothing yet.
    pub fn load(&mut self) -> Result<(u32, bool), Error> {
        if let Some(child) = &mut self.child
            && child.try_wait()?.is_none()
        {
            return Ok((child.id(), false));
        }
        let program = std::env::current_exe()?;
        #[cfg(not(target_os = "macos"))]
        let program = program.with_file_name(format!("clept-window{}", std::env::consts::EXE_SUFFIX));
        let mut picker = Command::new(program);
        #[cfg(target_os = "macos")]
        picker.arg(PICKER_ARGUMENT);
        #[cfg(target_os = "linux")]
        if let Some(cache) = compose_cache() {
            picker.env("XCOMPOSECACHE", cache);
        }
        Ok((self.start(&mut picker)?, true))
    }

    /// Starts this program as the next window, and the thread that hears it. Answers its process id.
    fn start(&mut self, program: &mut Command) -> Result<u32, Error> {
        let mut child = program.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let mut messages = BufReader::new(child.stdout.take().expect("stdout is piped"));
        let on_message = self.on_message;
        let id = child.id();
        self.connections += 1;
        self.fast_show_ok = false;
        let connection = self.connections;
        // Ends when the window's process does.
        std::thread::spawn(move || {
            let mut recording = false;
            while let Ok(message) = ToTray::receive(&mut messages) {
                if let ToTray::Recording(active) = message {
                    recording = active;
                }
                on_message(connection, message);
            }
            // A crash in settings must not leave the shortcut unregistered.
            if recording {
                on_message(connection, ToTray::Recording(false));
            }
        });
        self.child = Some(child);
        self.shows = 0;
        self.open = None;
        self.list = ListCursor::default();
        Ok(id)
    }

    /// The window said ToTray::Closed. An older window has no say, and neither has a message that crossed a
    /// newer request for the list in the pipes. The settings also count as a Show, so the number can be higher.
    pub fn closed(&mut self, connection: u64, shows: u64) {
        if self.connection() == Some(connection) && self.open.is_some_and(|open| open <= shows) {
            self.open = None;
        }
    }

    /// How often the list was asked for, or None while it is open or on its way. From the request on, as the list
    /// can have the keyboard before macOS says that it is on the screen. A process that has ended has no list, but
    /// an error does not say that it has.
    fn openings_when_closed(&mut self) -> Option<u64> {
        let runs = |child: &mut Child| !matches!(child.try_wait(), Ok(Some(_)));
        if self.open.is_some() && self.child.as_mut().is_some_and(runs) { None } else { Some(self.openings) }
    }

    /// Runs this unless another thread has the lock, for which it does not wait. The tray can hold it for long,
    /// as when it looks up all open programs for the settings.
    fn if_free<T>(picker: &Mutex<Picker>, run: impl FnOnce(&mut Picker) -> Option<T>) -> Option<T> {
        let mut picker = match picker.try_lock() {
            Ok(picker) => picker,
            Err(TryLockError::Poisoned(picker)) => picker.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        run(&mut picker)
    }

    /// How often the list was asked for. None while it is open or on its way, or the lock is taken: look again.
    pub fn openings_if_closed(picker: &Mutex<Picker>) -> Option<u64> {
        Picker::if_free(picker, Picker::openings_when_closed)
    }

    /// Runs `press` if the list is closed and was not asked for since there were so many openings. None when it did
    /// not: look again. Nobody can ask for the list meanwhile, as that takes the same lock. So `press` may not wait
    /// for a thread that can be waiting for the lock.
    pub fn unless_opened_since<T>(picker: &Mutex<Picker>, openings: u64, press: impl FnOnce() -> T) -> Option<T> {
        Picker::if_free(picker, |picker| (picker.openings_when_closed() == Some(openings)).then(press))
    }

    /// A shortcut may have crossed the idle message in the pipe. Detach the
    /// child under the same lock as Show so a new press always has a window.
    pub fn retire(&mut self, connection: u64, shows: u64) -> Option<Child> {
        if self.connection() != Some(connection) || self.shows != shows {
            return None;
        }
        self.child.take()
    }

    /// True when the running picker already holds the latest in-process store generation.
    pub fn list_matches(&self, store: &Store) -> bool {
        self.list.matches_generation(store)
    }

    /// Send only changes on the hotkey. A failed read must clear the old list, and a failed
    /// send must never cause the next update to be skipped.
    pub fn update_list(&mut self, store: &Store) -> Result<(), Error> {
        self.send_list(store, 0)
    }

    /// Reads the latest index bytes and advances the cursor, without sending yet. Call
    /// `reset_list()` if sending those bytes fails.
    pub fn take_list_update(&mut self, store: &Store) -> Option<Vec<u8>> {
        match self.list.refresh(store) {
            Ok(None) => None,
            Ok(Some(bytes)) => Some(bytes),
            Err(_) => Some(Vec::new()),
        }
    }

    pub fn reset_list(&mut self) {
        self.list = ListCursor::default();
    }

    fn send_list(&mut self, store: &Store, removed: usize) -> Result<(), Error> {
        let Some(bytes) = self.take_list_update(store) else { return Ok(()) };
        self.send(ToWindow::List(bytes, removed)).inspect_err(|_| self.reset_list())
    }

    pub fn refresh_list(&mut self, store: &Store) {
        self.list = ListCursor::default();
        self.update_list(store).ok();
    }

    /// The list after a change that this window asked for. A window removes its rows before the tray tries to, so it
    /// has to hear of each try, also of one that failed. Another window may have taken its place, and that one
    /// waits for none of these.
    pub fn answer_change(&mut self, connection: u64, removed: usize, store: &Store) {
        self.list = ListCursor::default();
        let removed = if self.connection() == Some(connection) { removed } else { 0 };
        self.send_list(store, removed).ok();
    }

    /// Does nothing while the picker is disconnected.
    pub fn send(&mut self, message: ToWindow) -> Result<(), Error> {
        let Some(child) = &mut self.child else { return Ok(()) };
        message.send(child.stdin.as_mut().expect("stdin is piped"))?;
        self.fast_show_ok = matches!(message, ToWindow::Show(Page::List { .. }));
        if let ToWindow::Show(page) = message {
            self.shows += 1;
            if matches!(page, Page::List { .. }) {
                self.open = Some(self.shows);
                self.openings += 1;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_late_idle_message_cannot_close_a_reopened_picker() {
        let launch = |connection| {
            let mut picker = Picker::new(|_, _| {});
            picker.child = Some(Command::new("cat").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap());
            picker.connections = connection;
            picker
        };
        let show = ToWindow::Show(Page::List { spot: None, into: 0 });
        let mut picker = launch(1);
        picker.load().unwrap();
        picker.send(show.clone()).unwrap();
        let retired = picker.retire(1, 1).unwrap();
        picker.send(ToWindow::List(vec![], 0)).unwrap();
        let output = retired.wait_with_output().unwrap();
        let mut bytes = &output.stdout[..];
        assert_eq!(ToWindow::receive(&mut bytes).unwrap(), show);
        assert!(bytes.is_empty());

        let mut picker = launch(2);
        let process = picker.load().unwrap().0;
        picker.send(show.clone()).unwrap();
        assert!(picker.retire(1, 1).is_none());
        picker.send(show.clone()).unwrap();
        assert!(picker.retire(2, 1).is_none());
        assert_eq!(picker.load().unwrap(), (process, false));
        let output = picker.retire(2, 2).unwrap().wait_with_output().unwrap();
        let mut bytes = &output.stdout[..];
        assert_eq!(ToWindow::receive(&mut bytes).unwrap(), show);
        assert_eq!(ToWindow::receive(&mut bytes).unwrap(), show);
        assert!(bytes.is_empty());
    }

    /// Its window is `cat`, which keeps what it was sent and never answers.
    #[cfg(unix)]
    fn with_a_window() -> (Picker, u64) {
        let mut picker = Picker::new(|_, _| {});
        picker.child = Some(Command::new("cat").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap());
        picker.connections = 1;
        (picker, 1)
    }

    #[cfg(unix)]
    fn end(mut picker: Picker) {
        picker.child.take().unwrap().wait_with_output().unwrap();
    }

    #[cfg(unix)]
    const LIST: ToWindow = ToWindow::Show(Page::List { spot: None, into: 7 });

    #[cfg(unix)]
    #[test]
    fn the_list_is_open_from_the_request_until_that_window_closed_it() {
        let (mut picker, connection) = with_a_window();
        assert_eq!(picker.openings_when_closed(), Some(0));
        picker.send(LIST).unwrap();
        assert_eq!(picker.openings_when_closed(), None);
        // Another window, such as the one before it.
        picker.closed(connection + 1, 1);
        assert_eq!(picker.openings_when_closed(), None);
        picker.closed(connection, 1);
        assert_eq!(picker.openings_when_closed(), Some(1));
        // Opened and closed since then, which a paste that is waiting has to see.
        picker.send(LIST).unwrap();
        picker.closed(connection, 2);
        assert_eq!(picker.openings_when_closed(), Some(2));
        end(picker);
    }

    #[cfg(unix)]
    #[test]
    fn a_close_that_crossed_a_new_request_does_not_count() {
        let (mut picker, connection) = with_a_window();
        picker.send(LIST).unwrap();
        // Pressed again while it was closing, or while it was open.
        picker.send(LIST).unwrap();
        picker.closed(connection, 1);
        assert_eq!(picker.openings_when_closed(), None);
        picker.closed(connection, 2);
        assert_eq!(picker.openings_when_closed(), Some(2));
        // The same once more, as when it closes and then loses the keyboard.
        picker.closed(connection, 2);
        assert_eq!(picker.openings_when_closed(), Some(2));
        end(picker);
    }

    #[cfg(unix)]
    #[test]
    fn the_settings_do_not_open_the_list_but_count_as_a_show() {
        let (mut picker, connection) = with_a_window();
        picker.send(ToWindow::Show(Page::Settings)).unwrap();
        assert_eq!(picker.openings_when_closed(), Some(0));
        picker.send(LIST).unwrap();
        // From before the list.
        picker.closed(connection, 1);
        assert_eq!(picker.openings_when_closed(), None);
        picker.send(ToWindow::Show(Page::Settings)).unwrap();
        assert_eq!(picker.openings_when_closed(), None);
        picker.closed(connection, 3);
        assert_eq!(picker.openings_when_closed(), Some(1));
        end(picker);
    }

    #[cfg(unix)]
    #[test]
    fn a_window_that_ended_has_no_list_and_a_new_one_starts_again() {
        let (mut picker, first) = with_a_window();
        picker.send(LIST).unwrap();
        assert_eq!(picker.openings_when_closed(), None);
        let child = picker.child.as_mut().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(picker.openings_when_closed(), Some(1));

        // What load() does for a new process. The test cannot start the real one.
        let second = first + 1;
        (picker.child, picker.connections, picker.shows, picker.open) = (with_a_window().0.child, second, 0, None);
        picker.send(LIST).unwrap();
        // Still in the pipe of the first.
        picker.closed(first, 1);
        assert!(picker.retire(first, 1).is_none());
        assert_eq!(picker.openings_when_closed(), None);
        picker.closed(second, 1);
        assert_eq!(picker.openings_when_closed(), Some(2));
        end(picker);
    }

    /// Through start(), so with the numbers that the tray gets. Its `cat` is told what a window would say.
    #[cfg(unix)]
    #[test]
    fn a_window_keeps_its_number_after_the_next_one_started() {
        use std::sync::{OnceLock, mpsc};

        static HEARD: OnceLock<mpsc::Sender<(u64, ToTray)>> = OnceLock::new();
        let (tell, heard) = mpsc::channel();
        HEARD.set(tell).unwrap();
        let hear = || heard.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        let mut picker = Picker::new(|connection, message| HEARD.get().unwrap().send((connection, message)).unwrap());
        assert_eq!(picker.connection(), None);
        let process = picker.start(&mut Command::new("cat")).unwrap();
        assert_eq!((picker.process(), picker.connection()), (Some(process), Some(1)));
        let mut first = picker.child.take().unwrap();
        assert_eq!(picker.connection(), None);
        ToTray::Recording(true).send(first.stdin.as_mut().unwrap()).unwrap();
        assert_eq!(hear(), (1, ToTray::Recording(true)));

        let process = picker.start(&mut Command::new("cat")).unwrap();
        // One that cannot start takes nobody's place.
        picker.start(&mut Command::new("/")).unwrap_err();
        assert_eq!((picker.process(), picker.connection()), (Some(process), Some(2)));
        // The first ends only now, and start() says for it that it does not record any more.
        first.wait().unwrap();
        assert_eq!(hear(), (1, ToTray::Recording(false)));
        ToTray::Idle(0).send(picker.child.as_mut().unwrap().stdin.as_mut().unwrap()).unwrap();
        assert_eq!(hear(), (2, ToTray::Idle(0)));
        // Both were shown as often.
        assert!(picker.retire(1, 0).is_none());
        picker.retire(2, 0).unwrap().wait().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_request_that_was_not_sent_opens_nothing() {
        // Alone in a process of its own, as each one that another test starts has a copy of this pipe for a moment.
        if std::env::var_os("CLEPT_TEST_ALONE").is_none() {
            let test = "picker::tests::a_request_that_was_not_sent_opens_nothing";
            let program = std::env::current_exe().unwrap();
            let ran = Command::new(program).args(["--exact", test]).env("CLEPT_TEST_ALONE", "1").output().unwrap();
            let said = String::from_utf8_lossy(&ran.stdout);
            assert!(ran.status.success() && said.contains("test result: ok. 1 passed;"), "{ran:?}");
            return;
        }
        let mut picker = Picker::new(|_, _| {});
        picker.send(LIST).unwrap();
        assert_eq!(picker.openings_when_closed(), Some(0));
        let (mut picker, _) = with_a_window();
        let child = picker.child.as_mut().unwrap();
        // wait() would close it, and then there is nothing to write to.
        let stdin = child.stdin.take();
        child.kill().unwrap();
        child.wait().unwrap();
        child.stdin = stdin;
        assert_eq!(picker.send(LIST).unwrap_err().kind(), ErrorKind::BrokenPipe);
        // The next line alone says the same for any `open`, as the process has ended.
        assert_eq!((picker.shows, picker.open, picker.openings), (0, None, 0));
        assert_eq!(picker.openings_when_closed(), Some(0));
    }

    /// Without waiting: this would only come back once the other thread lets go.
    #[cfg(unix)]
    #[test]
    fn a_taken_lock_is_not_waited_for_and_nothing_is_pressed() {
        let picker = Mutex::new(Picker::new(|_, _| {}));
        let (answer, answers) = std::sync::mpsc::channel();
        std::thread::scope(|threads| {
            // When this fails, the lock goes first, and the thread can end.
            let taken = picker.lock().unwrap();
            threads.spawn(|| {
                let looked = Picker::openings_if_closed(&picker);
                let pressed = Picker::unless_opened_since(&picker, 0, || panic!("pressed without the lock"));
                answer.send((looked, pressed)).unwrap();
            });
            let limit = std::time::Duration::from_secs(10);
            assert_eq!(answers.recv_timeout(limit).expect("it waited for the lock"), (None, None::<()>));
            drop(taken);
        });
        assert_eq!(Picker::openings_if_closed(&picker), Some(0));
        assert_eq!(Picker::unless_opened_since(&picker, 0, || "pressed"), Some("pressed"));
    }

    #[cfg(unix)]
    #[test]
    fn nobody_can_ask_for_the_list_while_the_keys_are_pressed() {
        let picker = Mutex::new(Picker::new(|_, _| {}));
        let taken = || std::thread::scope(|threads| {
            threads.spawn(|| matches!(picker.try_lock(), Err(TryLockError::WouldBlock))).join().unwrap()
        });
        assert_eq!(Picker::unless_opened_since(&picker, 0, taken), Some(true));
        assert!(!taken());
    }

    #[cfg(unix)]
    #[test]
    fn a_list_since_then_needs_another_look() {
        let (picker, connection) = with_a_window();
        let picker = Mutex::new(picker);
        let press = |openings| Picker::unless_opened_since(&picker, openings, || ());
        assert_eq!(press(0), Some(()));
        picker.lock().unwrap().send(LIST).unwrap();
        assert_eq!((Picker::openings_if_closed(&picker), press(0), press(1)), (None, None, None));
        // Closed again, the old look is no good, and a new one is.
        picker.lock().unwrap().closed(connection, 1);
        assert_eq!((press(0), Picker::openings_if_closed(&picker), press(1)), (None, Some(1), Some(())));
        end(picker.into_inner().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn a_panic_elsewhere_does_not_end_pasting() {
        let picker = Mutex::new(Picker::new(|_, _| {}));
        std::thread::scope(|threads| {
            threads.spawn(|| {
                let _taken = picker.lock().unwrap();
                panic!("on purpose");
            }).join().unwrap_err();
        });
        assert!(picker.is_poisoned());
        assert_eq!(Picker::unless_opened_since(&picker, 0, || ()), Some(()));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn an_error_does_not_close_the_list() {
        let (mut picker, _) = with_a_window();
        let process = picker.process().unwrap();
        picker.send(LIST).unwrap();
        // Somebody else learns that the process has ended, so Child gets an error instead of an answer.
        let child = picker.child.as_mut().unwrap();
        child.kill().unwrap();
        assert_eq!(unsafe { libc::waitpid(process as i32, std::ptr::null_mut(), 0) }, process as i32);
        child.try_wait().unwrap_err();
        assert_eq!(picker.openings_when_closed(), None);
    }

    /// The window hides after it has sent the pick, so the pick comes first and its paste has to wait.
    #[cfg(unix)]
    #[test]
    fn a_pick_comes_while_its_list_is_still_open() {
        let (mut picker, connection) = with_a_window();
        picker.send(LIST).unwrap();
        let mut pipe = Vec::new();
        ToTray::Pick { hashes: vec![1], plain: false, into: 7 }.send(&mut pipe).unwrap();
        ToTray::Closed(1).send(&mut pipe).unwrap();
        let mut pipe = &pipe[..];
        assert!(matches!(ToTray::receive(&mut pipe).unwrap(), ToTray::Pick { into: 7, .. }));
        assert_eq!(picker.openings_when_closed(), None);
        let ToTray::Closed(shows) = ToTray::receive(&mut pipe).unwrap() else { panic!("not closed") };
        picker.closed(connection, shows);
        assert_eq!(picker.openings_when_closed(), Some(1));
        end(picker);
    }

    #[cfg(unix)]
    #[test]
    fn a_list_answers_only_the_window_that_asked() {
        let mut picker = Picker::new(|_, _| {});
        let store = Store::memory();
        // Without a window there is nobody to tell.
        picker.answer_change(1, 2, &store);
        picker.child = Some(Command::new("cat").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap());
        picker.connections = 1;
        picker.answer_change(1, 2, &store);
        picker.answer_change(2, 2, &store);
        picker.refresh_list(&store);
        let output = picker.child.take().unwrap().wait_with_output().unwrap();
        let mut bytes = &output.stdout[..];
        for removed in [2, 0, 0] {
            assert_eq!(ToWindow::receive(&mut bytes).unwrap(), ToWindow::List(store.list().unwrap(), removed));
        }
        assert!(bytes.is_empty());
    }

    /// It asked, and its process ended before the tray had the answer.
    #[cfg(unix)]
    #[test]
    fn a_late_change_is_not_answered_to_the_next_window() {
        use std::sync::{OnceLock, mpsc};

        static HEARD: OnceLock<mpsc::Sender<(u64, ToTray)>> = OnceLock::new();
        let (tell, heard) = mpsc::channel();
        HEARD.set(tell).unwrap();
        let mut picker = Picker::new(|connection, message| HEARD.get().unwrap().send((connection, message)).unwrap());
        let store = Store::memory();
        picker.start(&mut Command::new("cat")).unwrap();
        let mut first = picker.child.take().unwrap();
        ToTray::Change { hashes: vec![1, 5], change: Change::Remove }.send(first.stdin.as_mut().unwrap()).unwrap();
        let (asked, message) = heard.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        let ToTray::Change { hashes, change: Change::Remove } = message else { panic!("not a delete") };
        first.wait().unwrap();

        // Like start(), but nobody else reads what this one is sent.
        let next = with_a_window().0.child;
        (picker.child, picker.connections) = (next, picker.connections + 1);
        picker.answer_change(asked, hashes.len(), &store);
        picker.answer_change(asked + 1, 1, &store);
        let output = picker.child.take().unwrap().wait_with_output().unwrap();
        let mut bytes = &output.stdout[..];
        for removed in [0, 1] {
            assert_eq!(ToWindow::receive(&mut bytes).unwrap(), ToWindow::List(store.list().unwrap(), removed));
        }
        assert!(bytes.is_empty());
    }

    #[test]
    fn messages_survive_the_pipe() {
        let panel = Panel {
            settings: Settings {
                skip_secrets: true,
                ignored: vec![Program::parse("KeePass")],
                ignore_regex: vec![r"^OTP:\s*\d{6}$".into(), r"secret_[0-9]+".into()],
                ..Settings::default()
            },
            programs: ["Code: Visual Studio Code", "Mi banco"].map(Program::parse).into(),
            left_on_disk: 12,
            hotkey_taken: true,
            hotkey_by_desktop: false,
        };
        let request = PreviewRequest { hash: u64::MAX, time: 1 << 49, pinned: true, fit: (240, 84) };
        let to_window = [
            ToWindow::List(b"rows\nand rows".to_vec(), 0),
            ToWindow::List(vec![7; 100_000], 3),
            ToWindow::ListPrefix(b"prefix".to_vec()),
            ToWindow::Prepare,
            ToWindow::Preview { request, preview: None },
            ToWindow::Preview { request, preview: Some(Preview { size: (2, 1), rgba: b"\n\n\n\n1234".to_vec() }) },
            ToWindow::PreloadPreview { request, preview: None },
            ToWindow::PreloadPreview { request, preview: Some(Preview { size: (1, 1), rgba: b"abcd".to_vec() }) },
            ToWindow::Inspected(InspectedClip {
                hash: 0x1234_abcd,
                content: InspectedContent::Text {
                    text: "line 1\nline 2 — café".into(),
                    total_chars: 19,
                    total_lines: 2,
                    total_bytes: 22,
                    truncated: true,
                },
            }),
            ToWindow::Inspected(InspectedClip {
                hash: 0x55,
                content: InspectedContent::Files {
                    paths: "/tmp/a.txt\n/tmp/b.txt".into(),
                    count: 2,
                    truncated: false,
                },
            }),
            ToWindow::Inspected(InspectedClip {
                hash: u64::MAX,
                content: InspectedContent::Image {
                    original_size: (1920, 1080),
                    preview: Some(Preview { size: (2, 1), rgba: b"\n\n\n\n5678".to_vec() }),
                },
            }),
            ToWindow::Inspected(InspectedClip {
                hash: 9,
                content: InspectedContent::Image { original_size: (800, 600), preview: None },
            }),
            ToWindow::Inspected(InspectedClip { hash: 0, content: InspectedContent::Missing }),
            ToWindow::Settings(panel),
            ToWindow::Settings(Panel { hotkey_by_desktop: true, ..Panel::default() }),
            ToWindow::WinV,
            ToWindow::Show(Page::List { spot: None, into: 0 }),
            ToWindow::Show(Page::List { spot: Some(Spot { x: -1080, top: 24, bottom: 44 }), into: i32::MIN }),
            ToWindow::Show(Page::Settings),
        ];
        let mut pipe = Vec::new();
        to_window.iter().for_each(|message| message.send(&mut pipe).unwrap());
        let mut pipe = pipe.as_slice();
        assert_eq!(to_window.each_ref().map(|_| ToWindow::receive(&mut pipe).unwrap()), to_window);
        assert_eq!(ToWindow::receive(&mut pipe).unwrap_err().kind(), ErrorKind::UnexpectedEof);

        let to_tray = [
            ToTray::Ready,
            ToTray::Idle(4),
            ToTray::Closed(u64::MAX),
            ToTray::Pick { hashes: vec![0xab, u64::MAX], plain: false, into: i32::MIN },
            ToTray::Pick { hashes: vec![1], plain: true, into: 0 },
            ToTray::Change { hashes: vec![1, 5], change: Change::Remove },
            ToTray::Change { hashes: vec![2], change: Change::Pin },
            ToTray::Change { hashes: vec![3], change: Change::Unpin },
            ToTray::Preview(request),
            ToTray::CancelPreviews(vec![request.hash, 7]),
            ToTray::Inspect(InspectRequest { hash: u64::MAX, fit: (976, 568) }),
            ToTray::OpenSettings,
            ToTray::Settings(Settings {
                skip_secrets: true,
                ignore_regex: vec![r"(?i)bearer\s+\S+".into()],
                ..Settings::default()
            }),
            ToTray::Recording(true),
            ToTray::Recording(false),
            ToTray::DeleteFromDisk,
            ToTray::OpenSettingsFile,
        ];
        let mut pipe = Vec::new();
        to_tray.iter().for_each(|message| message.send(&mut pipe).unwrap());
        let mut pipe = pipe.as_slice();
        assert_eq!(to_tray.each_ref().map(|_| ToTray::receive(&mut pipe).unwrap()), to_tray);
    }

    #[test]
    fn win_fast_show_spot_roundtrips() {
        for spot in [
            None,
            Some(Spot { x: 0, top: 0, bottom: 0 }),
            Some(Spot { x: 300, top: 250, bottom: 278 }),
            Some(Spot { x: -1080, top: -200, bottom: -180 }),
            Some(Spot { x: i32::from(i16::MIN), top: i32::from(i16::MAX), bottom: -1 }),
        ] {
            let (wp, lp) = win_fast_show::pack(spot).unwrap();
            assert_eq!(win_fast_show::unpack(wp, lp), spot);
        }
        assert!(win_fast_show::pack(Some(Spot { x: 40_000, top: 0, bottom: 20 })).is_none());
    }

    #[test]
    fn nonsense_is_an_error() {
        for line in [
            "", "\n", "closed\n", "closed x\n", "pick 0 xyz\n", "pick xyz\n", "remove xyz\n",
            "settings 3\nabc", "settings 99\nabc", "preview 1 2\n",
            "inspect\n", "inspect xyz 100 100\n", "inspect 1 100\n", "inspect 1 -5 100\n",
        ] {
            assert!(ToTray::receive(&mut line.as_bytes()).is_err(), "{line}");
        }
        for line in [
            "list 0 4\nabc",
            "list 4\n",
            "list 0 9999999999999\n",
            "preview 1 1000 false 240 84 99999999 99999999\n",
            "preview 0 1000 true 240 84 4294967295 4294967295\n",
            "preview 0 1000 false 240 84 1073741824 4\n",
            "inspected-text 1 5 1 5 2 5\nhello",
            "inspected-text 1 5 1 5 0 9\nhello",
            "inspected-text xyz 5 1 5 0 5\nhello",
            "inspected-files 1 2 2 3\nabc",
            "inspected-files 1 2 0 9\nabc",
            "inspected-image 1 10 10 4294967295 4294967295\n",
            "inspected-image 1 10 10 1073741824 4\n",
            "inspected-no-image 1 10\n",
            "inspected-missing\n",
            "inspected-missing zzz\n",
        ] {
            assert!(ToWindow::receive(&mut line.as_bytes()).is_err(), "{line}");
        }
        let mut bad_utf8 = b"inspected-text 1 2 1 2 0 2\n\xff\xfe".as_slice();
        assert!(ToWindow::receive(&mut bad_utf8).is_err());
    }
}
