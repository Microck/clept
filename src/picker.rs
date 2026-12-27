//! The tray and picker exchange the same messages on every desktop. On macOS they share a process and
//! queue updates for each other. On Windows and Linux they send a line of words through a pipe,
//! followed by the number of bytes named in the line.

use std::io::{BufRead, Error, ErrorKind, Read, Write};
#[cfg(not(target_os = "macos"))]
use std::{io::BufReader, process::{Child, Command, Stdio}};
#[cfg(target_os = "macos")]
use std::sync::mpsc::{Sender, channel};

use crate::preview::Preview;
use crate::settings::{Program, Settings};
use crate::store::{Change, ListCursor, Store};

/// From the tray to the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToWindow {
    /// The bytes of an Index.
    List(Vec<u8>),
    /// The tray has finished loading its initial history and no shortcut is waiting.
    Prepare,
    /// The answer to ToTray::Preview. None when the clip has none.
    Preview { request: PreviewRequest, preview: Option<Preview> },
    Settings(Panel),
    /// The user pressed Win+V as the new hotkey. Windows tells no window about that.
    WinV,
    Show(Page),
}

/// One of the two windows of its process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// Where the user types, or else the mouse pointer. None when nobody knows.
    List(Option<Spot>),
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
    /// Both windows have been closed since this many Show messages.
    Idle(u64),
    /// The clips the user picked, in order. `plain` leaves out their HTML and RTF.
    Pick { hashes: Vec<u64>, plain: bool },
    Change { hashes: Vec<u64>, change: Change },
    Preview(PreviewRequest),
    /// The window no longer has these rows in its preview cache.
    CancelPreviews(Vec<u64>),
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

    fn preview_request(&mut self) -> Result<PreviewRequest, Error> {
        Ok(PreviewRequest {
            hash: self.hash()?, time: self.number()?, pinned: self.number()?, fit: (self.number()?, self.number()?),
        })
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
            ToWindow::List(index) => send(out, format!("list {}", index.len()), index),
            ToWindow::Prepare => send(out, "prepare".into(), &[]),
            ToWindow::Preview { request, preview: None } => send(out, format!("no-preview {request}"), &[]),
            ToWindow::Preview { request, preview: Some(Preview { size, rgba }) } => {
                send(out, format!("preview {request} {} {}", size.0, size.1), rgba)
            }
            ToWindow::Settings(panel) => {
                let settings = panel.settings.to_string();
                let programs: String = panel.programs.iter().map(|program| format!("{program}\n")).collect();
                let (taken, by_desktop) = (panel.hotkey_taken as u8, panel.hotkey_by_desktop as u8);
                let (left, lengths) = (panel.left_on_disk, (settings.len(), programs.len()));
                let line = format!("settings {left} {taken} {by_desktop} {} {}", lengths.0, lengths.1);
                send(out, line, (settings + &programs).as_bytes())
            }
            ToWindow::WinV => send(out, "win-v".into(), &[]),
            ToWindow::Show(Page::List(None)) => send(out, "show-list".into(), &[]),
            ToWindow::Show(Page::List(Some(Spot { x, top, bottom }))) => send(out, format!("show-list-at {x} {top} {bottom}"), &[]),
            ToWindow::Show(Page::Settings) => send(out, "show-settings".into(), &[]),
        }
    }

    pub fn receive(input: &mut impl BufRead) -> Result<ToWindow, Error> {
        let line = line(input)?;
        let mut words = Words(line.split_ascii_whitespace());
        Ok(match words.0.next() {
            Some("list") => ToWindow::List(words.rest(input)?),
            Some("prepare") => ToWindow::Prepare,
            Some("no-preview") => ToWindow::Preview { request: words.preview_request()?, preview: None },
            Some("preview") => {
                let request = words.preview_request()?;
                let size = (words.number::<u32>()?, words.number::<u32>()?);
                let length = usize::try_from(size.0)
                    .ok()
                    .and_then(|width| usize::try_from(size.1).ok()?.checked_mul(width)?.checked_mul(4))
                    .ok_or(ErrorKind::InvalidData)?;
                let rgba = read(input, length)?;
                ToWindow::Preview { request, preview: Some(Preview { size, rgba }) }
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
            Some("show-list") => ToWindow::Show(Page::List(None)),
            Some("show-list-at") => {
                let spot = Spot { x: words.number()?, top: words.number()?, bottom: words.number()? };
                ToWindow::Show(Page::List(Some(spot)))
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
            ToTray::Idle(shows) => send(out, format!("idle {shows}"), &[]),
            ToTray::Pick { hashes, plain } => {
                send(out, about(if *plain { "pick-plain" } else { "pick" }, hashes), &[])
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
            Some("idle") => ToTray::Idle(words.number()?),
            Some("pick") => ToTray::Pick { hashes: words.hashes()?, plain: false },
            Some("pick-plain") => ToTray::Pick { hashes: words.hashes()?, plain: true },
            Some("remove") => ToTray::Change { hashes: words.hashes()?, change: Change::Remove },
            Some("pin") => ToTray::Change { hashes: words.hashes()?, change: Change::Pin },
            Some("unpin") => ToTray::Change { hashes: words.hashes()?, change: Change::Unpin },
            Some("preview") => ToTray::Preview(words.preview_request()?),
            Some("cancel-previews") => ToTray::CancelPreviews(words.hashes()?),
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

/// The Mac menu processes these in order. The show count survives the
/// window so a late idle notification cannot retire a newer one.
#[cfg(target_os = "macos")]
#[derive(Debug, PartialEq, Eq)]
pub enum WindowEvent {
    Start(u64),
    Message(ToWindow),
    Retire,
}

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

/// The tray's end.
pub struct Picker {
    on_message: fn(u32, ToTray),
    #[cfg(not(target_os = "macos"))]
    child: Option<Child>,
    #[cfg(target_os = "macos")]
    active: bool,
    #[cfg(target_os = "macos")]
    post: Option<Box<dyn Fn(WindowEvent) + Send>>,
    shows: u64,
    list: ListCursor,
}

impl Picker {
    /// `on_message` runs on a thread of its own.
    pub const fn new(on_message: fn(u32, ToTray)) -> Picker {
        Picker {
            on_message, shows: 0, list: ListCursor::new(),
            #[cfg(not(target_os = "macos"))]
            child: None,
            #[cfg(target_os = "macos")]
            active: false,
            #[cfg(target_os = "macos")]
            post: None,
        }
    }

    /// Starts the window's process, hidden, unless it is running already. Answers its process id, and
    /// whether it is a new one, which knows nothing yet.
    #[cfg(not(target_os = "macos"))]
    pub fn load(&mut self) -> Result<(u32, bool), Error> {
        if let Some(child) = &mut self.child
            && child.try_wait()?.is_none()
        {
            return Ok((child.id(), false));
        }
        let program = std::env::current_exe()?.with_file_name(format!("clept-window{}", std::env::consts::EXE_SUFFIX));
        let mut picker = Command::new(program);
        #[cfg(target_os = "linux")]
        if let Some(cache) = compose_cache() {
            picker.env("XCOMPOSECACHE", cache);
        }
        let mut child = picker.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let mut messages = BufReader::new(child.stdout.take().expect("stdout is piped"));
        let on_message = self.on_message;
        let id = child.id();
        // Ends when the window's process does.
        std::thread::spawn(move || {
            while let Ok(message) = ToTray::receive(&mut messages) {
                on_message(id, message);
            }
        });
        self.child = Some(child);
        self.shows = 0;
        self.list = ListCursor::default();
        Ok((id, true))
    }

    /// A shortcut may have crossed the idle message in the pipe. Detach the
    /// child under the same lock as Show so a new press always has a window.
    #[cfg(not(target_os = "macos"))]
    pub fn retire(&mut self, process: u32, shows: u64) -> Option<Child> {
        if self.child.as_ref()?.id() != process || self.shows != shows {
            return None;
        }
        self.child.take()
    }

    /// Send only changes on the hotkey. A failed read must clear the old list, and a failed
    /// send must never cause the next update to be skipped.
    pub fn update_list(&mut self, store: &Store) -> Result<(), Error> {
        let bytes = match self.list.refresh(store) {
            Ok(None) => return Ok(()),
            Ok(Some(bytes)) => bytes,
            Err(_) => Vec::new(),
        };
        self.send(ToWindow::List(bytes)).inspect_err(|_| self.list = ListCursor::default())
    }

    /// A window may have removed a row before the tray tried and failed to delete it.
    pub fn refresh_list(&mut self, store: &Store) {
        self.list = ListCursor::default();
        self.update_list(store).ok();
    }

    /// Does nothing while the picker is disconnected.
    pub fn send(&mut self, message: ToWindow) -> Result<(), Error> {
        let show = matches!(message, ToWindow::Show(_));
        #[cfg(target_os = "macos")]
        {
            if !self.active {
                return Ok(());
            }
            self.post(WindowEvent::Message(message));
        }
        #[cfg(not(target_os = "macos"))]
        {
            let Some(child) = &mut self.child else { return Ok(()) };
            message.send(child.stdin.as_mut().expect("stdin is piped"))?;
        }
        if show {
            self.shows += 1;
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
impl Picker {
    pub fn connect(&mut self, post: impl Fn(WindowEvent) + Send + 'static) -> Sender<ToTray> {
        let (give, listen) = channel();
        self.post = Some(Box::new(post));
        let on_message = self.on_message;
        std::thread::spawn(move || {
            for message in listen {
                on_message(std::process::id(), message);
            }
        });
        give
    }

    fn post(&self, event: WindowEvent) {
        self.post.as_ref().expect("connected before launch")(event);
    }

    pub fn load(&mut self) -> Result<(u32, bool), Error> {
        let new = !self.active;
        if new {
            self.post(WindowEvent::Start(self.shows));
            self.active = true;
            self.list = ListCursor::default();
        }
        Ok((std::process::id(), new))
    }

    pub fn retire(&mut self, shows: u64) {
        if self.active && self.shows == shows {
            self.post(WindowEvent::Retire);
            self.active = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn a_late_idle_message_cannot_close_a_reopened_picker() {
        let mut picker = Picker::new(|_, _| {});
        let (post, events) = channel();
        let _tray = picker.connect(move |event| post.send(event).unwrap());
        let show = ToWindow::Show(Page::List(None));
        assert!(picker.load().unwrap().1);
        picker.send(show.clone()).unwrap();
        picker.retire(1);
        picker.send(ToWindow::List(vec![])).unwrap();
        assert_eq!(events.try_recv(), Ok(WindowEvent::Start(0)));
        assert_eq!(events.try_recv(), Ok(WindowEvent::Message(show.clone())));
        assert_eq!(events.try_recv(), Ok(WindowEvent::Retire));

        assert!(picker.load().unwrap().1);
        picker.send(show.clone()).unwrap();
        picker.retire(1);
        assert!(!picker.load().unwrap().1);
        assert_eq!(events.try_recv(), Ok(WindowEvent::Start(1)));
        assert_eq!(events.try_recv(), Ok(WindowEvent::Message(show)));
        assert_eq!(events.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty));
    }

    #[test]
    fn messages_survive_the_pipe() {
        let panel = Panel {
            settings: Settings { ignored: vec![Program::parse("KeePass")], ..Settings::default() },
            programs: ["Code: Visual Studio Code", "Mi banco"].map(Program::parse).into(),
            left_on_disk: 12,
            hotkey_taken: true,
            hotkey_by_desktop: false,
        };
        let request = PreviewRequest { hash: u64::MAX, time: 1 << 49, pinned: true, fit: (240, 84) };
        let to_window = [
            ToWindow::List(b"rows\nand rows".to_vec()),
            ToWindow::List(vec![7; 100_000]),
            ToWindow::Prepare,
            ToWindow::Preview { request, preview: None },
            ToWindow::Preview { request, preview: Some(Preview { size: (2, 1), rgba: b"\n\n\n\n1234".to_vec() }) },
            ToWindow::Settings(panel),
            ToWindow::Settings(Panel { hotkey_by_desktop: true, ..Panel::default() }),
            ToWindow::WinV,
            ToWindow::Show(Page::List(None)),
            ToWindow::Show(Page::List(Some(Spot { x: -1080, top: 24, bottom: 44 }))),
            ToWindow::Show(Page::Settings),
        ];
        let mut pipe = Vec::new();
        to_window.iter().for_each(|message| message.send(&mut pipe).unwrap());
        let mut pipe = pipe.as_slice();
        assert_eq!(to_window.each_ref().map(|_| ToWindow::receive(&mut pipe).unwrap()), to_window);
        assert_eq!(ToWindow::receive(&mut pipe).unwrap_err().kind(), ErrorKind::UnexpectedEof);

        let to_tray = [
            ToTray::Idle(4),
            ToTray::Pick { hashes: vec![0xab, u64::MAX], plain: false },
            ToTray::Pick { hashes: vec![1], plain: true },
            ToTray::Change { hashes: vec![1, 5], change: Change::Remove },
            ToTray::Change { hashes: vec![2], change: Change::Pin },
            ToTray::Change { hashes: vec![3], change: Change::Unpin },
            ToTray::Preview(request),
            ToTray::CancelPreviews(vec![request.hash, 7]),
            ToTray::OpenSettings,
            ToTray::Settings(Settings::default()),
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
    fn nonsense_is_an_error() {
        for line in ["", "\n", "pick xyz\n", "remove xyz\n", "settings 3\nabc", "settings 99\nabc", "preview 1 2\n"] {
            assert!(ToTray::receive(&mut line.as_bytes()).is_err(), "{line}");
        }
        for line in [
            "list 4\nabc",
            "list 9999999999999\n",
            "preview 1 1000 false 240 84 99999999 99999999\n",
            "preview 0 1000 true 240 84 4294967295 4294967295\n",
            "preview 0 1000 false 240 84 1073741824 4\n",
        ] {
            assert!(ToWindow::receive(&mut line.as_bytes()).is_err(), "{line}");
        }
    }
}
