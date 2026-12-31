//! The clipboard's thread on X11. There the program that copied has the bytes, and gives them to each
//! program that asks. Whatever is larger than one request may be goes over in parts (INCR).

use std::os::fd::AsFd;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rune_dbus::{PollSource, TryRecv, WakeReceiver, poll_until, wake_channel};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::errors::ReplyOrIdError;
use x11rb::protocol::{ErrorKind, Event};
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::*;
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::clipboard::{Clipboard, Command, OnCopy, Programs, SETTLE, SILENCE, Types, is_clept, lock, paste_keys};
use super::formats::{Offer, readable};
use crate::tray::ITEM_MAX;

/// How long the user may hold on to Enter and the keys pressed with it.
const RELEASE: Duration = Duration::from_secs(1);
/// How long a program may take between two parts of a large item. Some are busy meanwhile, and one that
/// has given up does not say so.
const PATIENCE: Duration = Duration::from_secs(30);
/// X11's numbers of the keys are evdev's plus 8.
const EVDEV: u32 = 8;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        CLIPBOARD,
        TARGETS,
        TIMESTAMP,
        MULTIPLE,
        INCR,
        // Where other programs put what this one asks for.
        CLEPT,
        _NET_ACTIVE_WINDOW,
        _NET_CLIENT_LIST,
    }
}

type Failure = Box<dyn std::error::Error>;

/// A picked clip on its way to a program, in parts.
struct Transfer {
    to: Window,
    property: Atom,
    kind: Atom,
    bytes: Arc<Vec<u8>>,
    sent: usize,
    last: Instant,
}

struct Thread {
    x: RustConnection,
    root: Window,
    /// Never shown. The clipboard belongs to windows.
    window: Window,
    atoms: Atoms,
    formats: Vec<(&'static str, Atom)>,
    /// What this program has on the clipboard, and since when.
    own: Vec<(Atom, Arc<Vec<u8>>)>,
    since: Timestamp,
    transfers: Vec<Transfer>,
    look: Option<Instant>,
    /// Only this window may receive the copy currently being read.
    requestor: Option<Window>,
    /// The program that made the last copy.
    source: Option<String>,
    programs: Arc<Mutex<Programs>>,
    /// Whether this thread is the one that fills `programs`.
    sees_windows: bool,
    commands: WakeReceiver<Command>,
    on_copy: OnCopy,
}

/// None when there is no X server, or one without XFixes or XTest, which every one since 2004 has.
/// GNOME on Wayland needs this too: it keeps its clipboard and that of its X server the same, and only
/// the X server lets a program without the keyboard at it. But only the extension sees all windows
/// there, so then `programs` is its own.
pub fn start(on_copy: OnCopy, programs: Option<Arc<Mutex<Programs>>>) -> Option<Clipboard> {
    let (commands, received) = wake_channel().ok()?;
    let sees_windows = programs.is_none();
    let programs = programs.unwrap_or_default();
    let mut thread = Thread::new(received, programs.clone(), sees_windows, on_copy).ok()?;
    std::thread::spawn(move || {
        let ended = thread.run();
        // The desktop is gone, and with it everything Clept is for.
        eprintln!("clept: the X11 connection ended: {ended:?}");
        std::process::exit(0);
    });
    Some(Clipboard::new(commands, programs))
}

impl Thread {
    fn new(commands: WakeReceiver<Command>, programs: Arc<Mutex<Programs>>, sees_windows: bool, on_copy: OnCopy) -> Result<Thread, Failure> {
        let (x, screen) = x11rb::connect(None)?;
        let root = x.setup().roots[screen].root;
        // Atom IDs last for the whole connection. Resolve them in one batch
        // so each new copy needs no round trips to name its offered types.
        let atoms = Atoms::new(&x)?;
        let mut names = Vec::new();
        for name in readable() {
            names.push((name, x.intern_atom(false, name.as_bytes())?));
        }
        let atoms = atoms.reply()?;
        let mut formats = Vec::with_capacity(names.len());
        for (name, reply) in names {
            formats.push((name, reply.reply()?.atom));
        }
        let window = x.generate_id()?;
        let events = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        x.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &events)?.check()?;
        // Without this each of its events is an error.
        x.xfixes_query_version(5, 0)?.reply()?;
        x.xtest_get_version(2, 2)?.reply()?;
        x.xfixes_select_selection_input(window, atoms.CLIPBOARD, SelectionEventMask::SET_SELECTION_OWNER)?.check()?;
        if sees_windows {
            x.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE))?.check()?;
        }
        let mut thread = Thread {
            x,
            root,
            window,
            atoms,
            formats,
            own: Vec::new(),
            since: x11rb::CURRENT_TIME,
            transfers: Vec::new(),
            look: None,
            requestor: None,
            source: None,
            programs,
            sees_windows,
            commands,
            on_copy,
        };
        thread.windows_changed();
        Ok(thread)
    }

    /// Ends only with an error.
    fn run(&mut self) -> Result<(), Failure> {
        loop {
            while let Some(event) = self.x.poll_for_event()? {
                self.hear(event)?;
            }
            if self.look.is_some_and(|look| look <= Instant::now()) {
                self.look = None;
                self.look()?;
                continue;
            }
            if let TryRecv::Item(command) = self.commands.try_recv() {
                self.obey(command)?;
                continue;
            }
            if let Some(at) = self.transfers.iter().position(|transfer| transfer.last.elapsed() >= PATIENCE) {
                self.end(at)?;
                continue;
            }
            self.wait(self.transfers.iter().map(|transfer| transfer.last + PATIENCE).chain(self.look).min())?;
        }
    }

    /// Until the server or the tray has something to say, or until then.
    fn wait(&self, until: Option<Instant>) -> Result<(), Failure> {
        self.x.flush()?;
        let mut sources = [PollSource::read(self.x.stream().as_fd()), PollSource::read(self.commands.as_fd())];
        poll_until(&mut sources, until)?;
        if sources[1].is_readable() {
            self.commands.clear_wakeup();
        }
        Ok(())
    }

    fn hear(&mut self, event: Event) -> Result<(), Failure> {
        match event {
            Event::XfixesSelectionNotify(copied) if copied.owner != self.window => {
                self.own.clear();
                self.requestor = None;
                self.look = (copied.owner != x11rb::NONE).then(|| Instant::now() + SETTLE);
                // Now, as the program may be gone by the time its copy is read. Many copy from a hidden
                // window without a name, and then the program in front is the best guess.
                self.source = self.program_of(copied.owner).or_else(|| lock(&self.programs).front.clone());
            }
            Event::SelectionRequest(request) => self.give(request)?,
            Event::PropertyNotify(changed) if changed.window == self.root => {
                if [self.atoms._NET_ACTIVE_WINDOW, self.atoms._NET_CLIENT_LIST].contains(&changed.atom) {
                    self.windows_changed();
                }
            }
            // The other program took one part, and waits for the next.
            Event::PropertyNotify(changed) if changed.state == Property::DELETE => {
                if let Some(at) = self.transfers.iter().position(|to| (to.to, to.property) == (changed.window, changed.atom)) {
                    self.send_part(at)?;
                }
            }
            // The window has closed, maybe before it had all parts.
            Event::Error(error) if error.error_kind == ErrorKind::Window => self.transfers.retain(|transfer| transfer.to != error.bad_value),
            _ => {}
        }
        Ok(())
    }

    // ---- other programs' copies ---------------------------------------------------

    fn look(&mut self) -> Result<(), Failure> {
        // A late reply or INCR chunk must never land in the next copy's
        // property. Keep the same requestor only while reading this offer.
        let window = self.x.generate_id()?;
        let events = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        self.x.create_window(0, window, self.root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &events)?;
        self.requestor = Some(window);
        let read = self.read_copy();
        self.requestor = None;
        self.x.destroy_window(window)?;
        read
    }

    fn read_copy(&mut self) -> Result<(), Failure> {
        let Some(targets) = self.ask(self.atoms.TARGETS)? else { return Ok(()) };
        let offered = targets.as_chunks::<4>().0;
        let types: Vec<String> = self.formats.iter()
            .filter(|(_, atom)| offered.contains(&atom.to_ne_bytes()))
            .map(|&(name, _)| name.to_owned())
            .collect();
        let (on_copy, source) = (self.on_copy, self.source.take());
        let mut read = |name: &str| self.ask(self.atom_for(name).ok()?).ok()?;
        let mut offer = Offer { types: &types, read: &mut read };
        on_copy(&mut offer, source);
        Ok(())
    }

    fn atom_for(&self, name: &str) -> Result<Atom, Failure> {
        match self.formats.iter().find(|&&(known, _)| known == name) {
            Some(&(_, atom)) => Ok(atom),
            // Some formats are only sent, such as GNOME's file list.
            None => Ok(self.x.intern_atom(false, name.as_bytes())?.reply()?.atom),
        }
    }

    /// The clipboard as one type, or None when the program does not deliver it.
    fn ask(&mut self, kind: Atom) -> Result<Option<Vec<u8>>, Failure> {
        let Some(window) = self.requestor else { return Ok(None) };
        let atoms = self.atoms;
        self.x.convert_selection(window, atoms.CLIPBOARD, kind, atoms.CLEPT, x11rb::CURRENT_TIME)?;
        let answered = self.wait_for(|event| match event {
            Event::SelectionNotify(answer) if answer.requestor == window && answer.target == kind => Some(answer.property == atoms.CLEPT),
            _ => None,
        })?;
        if answered != Some(true) {
            return Ok(None);
        }
        let first = self.x.get_property(true, window, atoms.CLEPT, AtomEnum::ANY, 0, u32::MAX / 4)?.reply()?;
        if first.type_ != atoms.INCR {
            return Ok(Some(first.value).filter(|bytes| bytes.len() <= ITEM_MAX));
        }
        // Deleting the property asked for the first part. An empty one ends it.
        let mut bytes = Vec::new();
        loop {
            let came = self.wait_for(|event| match event {
                Event::PropertyNotify(changed) if (changed.window, changed.atom) == (window, atoms.CLEPT) => {
                    (changed.state == Property::NEW_VALUE).then_some(())
                }
                _ => None,
            })?;
            if came.is_none() {
                return Ok(None);
            }
            let part = self.x.get_property(true, window, atoms.CLEPT, AtomEnum::ANY, 0, u32::MAX / 4)?.reply()?;
            if part.type_ == AtomEnum::NONE.into() {
                continue;
            }
            if part.value.is_empty() {
                return Ok((bytes.len() <= ITEM_MAX).then_some(bytes));
            }
            // Too much is still taken to its end, as the other program would wait for that. It is not kept.
            if bytes.len() <= ITEM_MAX {
                bytes.extend(part.value);
            }
        }
    }

    /// Does whatever else the server says meanwhile. None when the other program stays silent.
    fn wait_for<T>(&mut self, wanted: impl Fn(&Event) -> Option<T>) -> Result<Option<T>, Failure> {
        let until = Instant::now() + SILENCE;
        let requestor = self.requestor;
        loop {
            while let Some(event) = self.x.poll_for_event()? {
                match wanted(&event) {
                    Some(found) => return Ok(Some(found)),
                    None => self.hear(event)?,
                }
                // The new copy needs its own source, types and privacy check.
                if self.requestor != requestor {
                    return Ok(None);
                }
            }
            if Instant::now() >= until {
                return Ok(None);
            }
            // Not wait(), which would swallow the sign that the tray wants something.
            self.x.flush()?;
            poll_until(&mut [PollSource::read(self.x.stream().as_fd())], Some(until))?;
        }
    }

    // ---- Clept's own --------------------------------------------------------------

    fn obey(&mut self, command: Command) -> Result<(), Failure> {
        match command {
            Command::Put(types, done) => _ = done.send(self.put(types)?),
            Command::Paste { terminal, done } => _ = done.send(self.paste(terminal)?),
        }
        Ok(())
    }

    fn put(&mut self, types: Types) -> Result<bool, Failure> {
        let mut own = Vec::with_capacity(types.len());
        for (name, bytes) in types {
            own.push((self.atom_for(&name)?, bytes));
        }
        // The server wants a time from an event, not CURRENT_TIME, so programs can tell which copy is
        // the later one. A change to nothing gives one.
        let atoms = self.atoms;
        self.x.change_property8(PropMode::APPEND, self.window, atoms.TIMESTAMP, AtomEnum::STRING, &[])?;
        let window = self.window;
        let time = self.wait_for(|event| match event {
            Event::PropertyNotify(changed) if (changed.window, changed.atom) == (window, atoms.TIMESTAMP) => Some(changed.time),
            _ => None,
        })?;
        self.since = time.unwrap_or(x11rb::CURRENT_TIME);
        self.own = own;
        self.look = None;
        self.x.set_selection_owner(self.window, atoms.CLIPBOARD, self.since)?.check()?;
        Ok(self.x.get_selection_owner(atoms.CLIPBOARD)?.reply()?.owner == self.window)
    }

    /// Another program wants to paste.
    fn give(&mut self, request: SelectionRequestEvent) -> Result<(), Failure> {
        // Programs from before 1993 name no property and mean this one.
        let property = if request.property == x11rb::NONE { request.target } else { request.property };
        let given = request.selection == self.atoms.CLIPBOARD && self.give_as(request.requestor, property, request.target).unwrap_or(false);
        let answer = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property: if given { property } else { x11rb::NONE },
        };
        // The other window may be gone. That is an error that comes later, as an event nobody hears.
        self.x.send_event(false, request.requestor, EventMask::NO_EVENT, answer)?;
        self.x.flush()?;
        Ok(())
    }

    fn give_as(&mut self, to: Window, property: Atom, kind: Atom) -> Result<bool, ReplyOrIdError> {
        let atoms = self.atoms;
        if kind == atoms.TARGETS {
            let all: Vec<Atom> = [atoms.TARGETS, atoms.TIMESTAMP].into_iter().chain(self.own.iter().map(|own| own.0)).collect();
            self.x.change_property32(PropMode::REPLACE, to, property, AtomEnum::ATOM, &all)?.check()?;
            return Ok(true);
        }
        if kind == atoms.TIMESTAMP {
            self.x.change_property32(PropMode::REPLACE, to, property, AtomEnum::INTEGER, &[self.since])?.check()?;
            return Ok(true);
        }
        let Some((_, bytes)) = self.own.iter().find(|own| own.0 == kind) else { return Ok(false) };
        if bytes.len() <= self.part() {
            self.x.change_property8(PropMode::REPLACE, to, property, kind, bytes)?.check()?;
            return Ok(true);
        }
        // Before the first part, or its taking would go unheard.
        self.x.change_window_attributes(to, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE))?.check()?;
        // A program that asks for the same again has given up on what it was getting.
        self.transfers.retain(|transfer| (transfer.to, transfer.property) != (to, property));
        self.transfers.push(Transfer { to, property, kind, bytes: bytes.clone(), sent: 0, last: Instant::now() });
        self.x.change_property32(PropMode::REPLACE, to, property, atoms.INCR, &[bytes.len() as u32])?.check()?;
        Ok(true)
    }

    /// The most bytes in one request, with room for what else is in it.
    fn part(&self) -> usize {
        (self.x.maximum_request_bytes() - 64).min(256 * 1024)
    }

    /// The last part is an empty one.
    fn send_part(&mut self, at: usize) -> Result<(), Failure> {
        let part = self.part();
        let transfer = &mut self.transfers[at];
        let end = transfer.bytes.len().min(transfer.sent + part);
        let bytes = &transfer.bytes[transfer.sent..end];
        self.x.change_property8(PropMode::REPLACE, transfer.to, transfer.property, transfer.kind, bytes)?;
        if bytes.is_empty() {
            self.end(at)?;
        } else {
            transfer.sent = end;
            transfer.last = Instant::now();
        }
        self.x.flush()?;
        Ok(())
    }

    /// Forgets a transfer, and no longer listens to its window unless another one goes there.
    fn end(&mut self, at: usize) -> Result<(), Failure> {
        let to = self.transfers.swap_remove(at).to;
        // Any program may name these two, and Clept needs to hear them.
        let needed = [self.root, self.window].contains(&to) || self.transfers.iter().any(|other| other.to == to);
        if !needed {
            self.x.change_window_attributes(to, &ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT))?;
        }
        Ok(())
    }

    /// Not while a key is held that would make it another key press: the server mixes these keys with
    /// those of the real keyboard.
    fn paste(&mut self, terminal: bool) -> Result<bool, Failure> {
        let modifiers = self.x.get_modifier_mapping()?.reply()?.keycodes;
        let until = Instant::now() + RELEASE;
        let released = loop {
            let pressed = self.x.query_keymap()?.reply()?.keys;
            // Enter too, or the program would see it repeat.
            let held = modifiers.iter().chain(&[36, 104]).any(|&key| key != 0 && pressed[key as usize / 8] & (1 << (key % 8)) != 0);
            if !held || Instant::now() > until {
                break !held;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        if !released {
            return Ok(false);
        }
        for (key, down) in paste_keys(terminal) {
            let what = if down { KEY_PRESS_EVENT } else { KEY_RELEASE_EVENT };
            self.x.xtest_fake_input(what, (key + EVDEV) as u8, x11rb::CURRENT_TIME, self.root, 0, 0, 0)?;
        }
        self.x.sync()?;
        Ok(true)
    }

    // ---- other programs' windows ---------------------------------------------------

    fn windows_changed(&mut self) {
        if !self.sees_windows {
            return;
        }
        let active = self.windows_in(self.atoms._NET_ACTIVE_WINDOW).first().and_then(|&window| self.program_of(window));
        let open: Vec<String> = self.windows_in(self.atoms._NET_CLIENT_LIST).into_iter().filter_map(|window| self.program_of(window)).collect();
        lock(&self.programs).see(active, open);
    }

    fn windows_in(&self, property: Atom) -> Vec<Window> {
        let reply = self.x.get_property(false, self.root, property, AtomEnum::WINDOW, 0, 4096).ok().and_then(|cookie| cookie.reply().ok());
        reply.and_then(|reply| Some(reply.value32()?.filter(|&window| window != x11rb::NONE).collect())).unwrap_or_default()
    }

    /// The second part of WM_CLASS, which names the desktop file. None for Clept's own windows.
    fn program_of(&self, window: Window) -> Option<String> {
        let class = self.x.get_property(false, window, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256).ok()?.reply().ok()?;
        let name = class.value.split(|&byte| byte == 0).nth(1).filter(|name| !name.is_empty())?;
        Some(String::from_utf8_lossy(name).into_owned()).filter(|name| !is_clept(name))
    }
}
