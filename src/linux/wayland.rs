//! The clipboard's thread on Wayland, where a program sees the clipboard only while it has the keyboard.
//! ext-data-control and its older twin of wlroots are the way for clipboard managers. KDE, Sway,
//! Hyprland, niri and COSMIC have one of them. GNOME has neither, and uses the extension in gnome/.

use std::collections::HashMap;
use std::io::{ErrorKind, Write};
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rune_dbus::{PollSource, TryRecv, WakeReceiver, poll_until, wake_channel};
use wayland_client::backend::{ObjectId, WaylandError};
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop, event_created_child};
use wayland_protocols::ext::data_control::v1::client as ext;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;
use wayland_protocols_plasma::plasma_window_management::client::{
    org_kde_plasma_window::{self, OrgKdePlasmaWindow},
    org_kde_plasma_window_management::{self, OrgKdePlasmaWindowManagement},
};
use wayland_protocols_wlr::data_control::v1::client as wlr;
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};

use super::clipboard::{Clipboard, Command, KEY_LEFTCTRL, KEY_LEFTSHIFT, OnCopy, Programs, SETTLE, Types, lock, paste_keys, read_all};
use super::formats::Offer;

/// The two protocols differ only in their names.
enum Manager {
    Ext(ext::ext_data_control_manager_v1::ExtDataControlManagerV1, ext::ext_data_control_device_v1::ExtDataControlDeviceV1),
    Wlr(wlr::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1, wlr::zwlr_data_control_device_v1::ZwlrDataControlDeviceV1),
}

#[derive(Clone)]
enum Copied {
    Ext(ext::ext_data_control_offer_v1::ExtDataControlOfferV1),
    Wlr(wlr::zwlr_data_control_offer_v1::ZwlrDataControlOfferV1),
}

impl Copied {
    fn receive(&self, name: &str, into: &OwnedFd) {
        match self {
            Copied::Ext(offer) => offer.receive(name.into(), into.as_fd()),
            Copied::Wlr(offer) => offer.receive(name.into(), into.as_fd()),
        }
    }

    fn destroy(&self) {
        match self {
            Copied::Ext(offer) => offer.destroy(),
            Copied::Wlr(offer) => offer.destroy(),
        }
    }

    fn types(&self) -> Vec<String> {
        let types = match self {
            Copied::Ext(offer) => offer.data::<Mutex<Vec<String>>>(),
            Copied::Wlr(offer) => offer.data::<Mutex<Vec<String>>>(),
        };
        lock(types.expect("each offer is made with it")).clone()
    }
}

/// What presses keys. KWin lets only a program use its own one whose desktop file asks for it.
enum Keyboard {
    Virtual(ZwpVirtualKeyboardV1),
    Kwin(OrgKdeKwinFakeInput),
}

#[derive(Default)]
struct Window {
    program: String,
    active: bool,
}

struct State {
    /// What is on the clipboard now, and when to look at it.
    copied: Option<Copied>,
    look: Option<Instant>,
    windows: HashMap<ObjectId, Window>,
    programs: Arc<Mutex<Programs>>,
}

impl State {
    fn selection(&mut self, offer: Option<Copied>) {
        if let Some(old) = std::mem::replace(&mut self.copied, offer) {
            old.destroy();
        }
        self.look = self.copied.is_some().then(|| Instant::now() + SETTLE);
    }

    fn window_changed(&mut self) {
        let active = self.windows.values().find(|window| window.active).map(|window| window.program.clone());
        lock(&self.programs).see(active, self.windows.values().map(|window| window.program.clone()));
    }
}

macro_rules! data_control {
    ($module:ident, $kind:ident, $manager:ident::$Manager:ident, $device:ident::$Device:ident, $offer:ident::$Offer:ident, $source:ident::$Source:ident) => {
        delegate_noop!(State: ignore $module::$manager::$Manager);

        impl Dispatch<$module::$device::$Device, ()> for State {
            fn event(
                state: &mut Self,
                _: &$module::$device::$Device,
                event: $module::$device::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    $module::$device::Event::Selection { id } => state.selection(id.map(Copied::$kind)),
                    // What is selected with the mouse is not a copy.
                    $module::$device::Event::PrimarySelection { id: Some(offer) } => offer.destroy(),
                    _ => {}
                }
            }

            event_created_child!(State, $module::$device::$Device, [
                $module::$device::EVT_DATA_OFFER_OPCODE => ($module::$offer::$Offer, Mutex::<Vec<String>>::default()),
            ]);
        }

        impl Dispatch<$module::$offer::$Offer, Mutex<Vec<String>>> for State {
            fn event(
                _: &mut Self,
                _: &$module::$offer::$Offer,
                event: $module::$offer::Event,
                types: &Mutex<Vec<String>>,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let $module::$offer::Event::Offer { mime_type } = event {
                    lock(types).push(mime_type);
                }
            }
        }

        impl Dispatch<$module::$source::$Source, Arc<Types>> for State {
            fn event(
                _: &mut Self,
                source: &$module::$source::$Source,
                event: $module::$source::Event,
                types: &Arc<Types>,
                connection: &Connection,
                handle: &QueueHandle<Self>,
            ) {
                match event {
                    $module::$source::Event::Send { mime_type, fd } => send(types.clone(), mime_type, fd),
                    // Somebody else copied something. The library keeps a source and its data until the desktop says
                    // that its number is free, which may wait for the desktop's next event. So the source gets empty
                    // data. A send that already waits in the queue has its own share of the old, as has every reader.
                    $module::$source::Event::Cancelled => {
                        let empty = handle.make_data::<$module::$source::$Source, Arc<Types>>(Arc::default());
                        connection.backend().set_data(source.id(), empty).ok();
                        source.destroy();
                    }
                    _ => {}
                }
            }
        }
    };
}

data_control!(
    ext,
    Ext,
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_device_v1::ExtDataControlDeviceV1,
    ext_data_control_offer_v1::ExtDataControlOfferV1,
    ext_data_control_source_v1::ExtDataControlSourceV1
);
data_control!(
    wlr,
    Wlr,
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_device_v1::ZwlrDataControlDeviceV1,
    zwlr_data_control_offer_v1::ZwlrDataControlOfferV1,
    zwlr_data_control_source_v1::ZwlrDataControlSourceV1
);

/// On a thread of its own, as the program that pastes may read slowly, or never.
fn send(types: Arc<Types>, name: String, into: OwnedFd) {
    std::thread::spawn(move || {
        if let Some((_, bytes)) = types.iter().find(|(offered, _)| *offered == name) {
            std::io::PipeWriter::from(into).write_all(bytes).ok();
        }
    });
}

delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);
delegate_noop!(State: OrgKdeKwinFakeInput);

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            state.windows.insert(toplevel.id(), Window::default());
        }
    }

    event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::{Event, State as Is};
        let Some(window) = state.windows.get_mut(&handle.id()) else { return };
        match event {
            Event::AppId { app_id } => window.program = app_id,
            Event::State { state } => {
                let numbers = state.as_chunks().0.iter().map(|&bytes| u32::from_ne_bytes(bytes));
                window.active = numbers.into_iter().any(|number| number == Is::Activated as u32);
            }
            Event::Done => state.window_changed(),
            Event::Closed => {
                state.windows.remove(&handle.id());
                handle.destroy();
                state.window_changed();
            }
            _ => {}
        }
    }
}

/// KWin's own list of windows. It has not the one of wlroots.
impl Dispatch<OrgKdePlasmaWindowManagement, ()> for State {
    fn event(
        state: &mut Self,
        manager: &OrgKdePlasmaWindowManagement,
        event: org_kde_plasma_window_management::Event,
        _: &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        if let org_kde_plasma_window_management::Event::WindowWithUuid { uuid, .. } = event {
            state.windows.insert(manager.get_window_by_uuid(uuid, handle, ()).id(), Window::default());
        }
    }
}

impl Dispatch<OrgKdePlasmaWindow, ()> for State {
    fn event(
        state: &mut Self,
        handle: &OrgKdePlasmaWindow,
        event: org_kde_plasma_window::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use org_kde_plasma_window::Event;
        let Some(window) = state.windows.get_mut(&handle.id()) else { return };
        match event {
            Event::AppIdChanged { app_id } => window.program = app_id,
            // The first bit is the one for the window with the keyboard.
            Event::StateChanged { flags } => window.active = flags & 1 != 0,
            Event::Unmapped => {
                state.windows.remove(&handle.id());
                handle.destroy();
            }
            _ => return,
        }
        state.window_changed();
    }
}

struct Thread {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    manager: Manager,
    keyboard: Option<Keyboard>,
    commands: WakeReceiver<Command>,
    on_copy: OnCopy,
    started: Instant,
}

/// None when this is not Wayland, or a Wayland without a way for clipboard managers.
pub fn start(on_copy: OnCopy) -> Option<Clipboard> {
    let connection = Connection::connect_to_env().ok()?;
    let (globals, queue) = registry_queue_init::<State>(&connection).ok()?;
    let handle = queue.handle();
    let seat: WlSeat = globals.bind(&handle, 1..=1, ()).ok()?;
    let manager = manager(&globals, &handle, &seat)?;
    let keyboard = keyboard(&globals, &handle, &seat);
    // Not every desktop has one of them. Then nobody knows which program copied. KWin tells only a
    // program whose desktop file asks for it.
    if globals.bind::<ZwlrForeignToplevelManagerV1, _, _>(&handle, 1..=3, ()).is_err() {
        globals.bind::<OrgKdePlasmaWindowManagement, _, _>(&handle, 13..=16, ()).ok();
    }

    let (commands, received) = wake_channel().ok()?;
    let programs = Arc::<Mutex<Programs>>::default();
    let state = State { copied: None, look: None, windows: HashMap::new(), programs: programs.clone() };
    let mut thread = Thread { connection, queue, state, manager, keyboard, commands: received, on_copy, started: Instant::now() };
    std::thread::spawn(move || {
        let ended = thread.run();
        // The desktop is gone, and with it everything Clept is for.
        eprintln!("clept: the Wayland connection ended: {ended:?}");
        std::process::exit(0);
    });
    Some(Clipboard::new(commands, programs))
}

fn manager(globals: &GlobalList, handle: &QueueHandle<State>, seat: &WlSeat) -> Option<Manager> {
    if let Ok(manager) = globals.bind::<ext::ext_data_control_manager_v1::ExtDataControlManagerV1, _, _>(handle, 1..=1, ()) {
        let device = manager.get_data_device(seat, handle, ());
        return Some(Manager::Ext(manager, device));
    }
    let manager: wlr::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1 = globals.bind(handle, 1..=2, ()).ok()?;
    let device = manager.get_data_device(seat, handle, ());
    Some(Manager::Wlr(manager, device))
}

fn keyboard(globals: &GlobalList, handle: &QueueHandle<State>, seat: &WlSeat) -> Option<Keyboard> {
    if let Ok(manager) = globals.bind::<ZwpVirtualKeyboardManagerV1, _, _>(handle, 1..=1, ()) {
        let keyboard = manager.create_virtual_keyboard(seat, handle, ());
        let (file, size) = keymap()?;
        keyboard.keymap(1, file.as_fd(), size);
        return Some(Keyboard::Virtual(keyboard));
    }
    let keyboard: OrgKdeKwinFakeInput = globals.bind(handle, 4..=5, ()).ok()?;
    keyboard.authenticate("Clept".into(), "Pastes the item you pick".into());
    Some(Keyboard::Kwin(keyboard))
}

/// An ordinary keyboard. Programs that go by the place of a key and programs that go by its letter both see
/// a V. With a keymap of only the three keys that paste, GTK 3 did not take Ctrl+V as a shortcut.
fn keymap() -> Option<(OwnedFd, u32)> {
    let text = c"xkb_keymap {
xkb_keycodes { include \"evdev+aliases(qwerty)\" };
xkb_types { include \"complete\" };
xkb_compatibility { include \"complete\" };
xkb_symbols { include \"pc+us+inet(evdev)\" };
};";
    let bytes = text.to_bytes_with_nul();
    let made = unsafe { libc::memfd_create(c"clept-keymap".as_ptr(), libc::MFD_CLOEXEC) };
    if made < 0 {
        return None;
    }
    let mut file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(made) });
    file.write_all(bytes).ok()?;
    Some((file.into(), bytes.len() as u32))
}

impl Thread {
    /// Ends only with an error.
    fn run(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        loop {
            self.queue.dispatch_pending(&mut self.state)?;
            if self.state.look.is_some_and(|look| look <= Instant::now()) {
                self.state.look = None;
                self.look();
            }
            while let TryRecv::Item(command) = self.commands.try_recv() {
                self.obey(command)?;
            }
            self.queue.flush()?;
            // None when events came meanwhile.
            let Some(reading) = self.queue.prepare_read() else { continue };
            let mut sources = [PollSource::read(reading.connection_fd()), PollSource::read(self.commands.as_fd())];
            poll_until(&mut sources, self.state.look)?;
            let (heard, woken) = (sources[0].is_readable() || sources[0].is_hup_or_err(), sources[1].is_readable());
            // WouldBlock: all that came was for things that are gone already.
            if heard
                && let Err(why) = reading.read()
                && !matches!(&why, WaylandError::Io(why) if why.kind() == ErrorKind::WouldBlock)
            {
                return Err(why.into());
            }
            if woken {
                self.commands.clear_wakeup();
            }
        }
    }

    fn look(&mut self) {
        let Some(copied) = self.state.copied.clone() else { return };
        let types = copied.types();
        let connection = &self.connection;
        let mut read = |name: &str| {
            let (out, into) = std::io::pipe().ok()?;
            copied.receive(name, &into.into());
            // This end's copy of the writing side is closed by now, so the pipe ends with the program's.
            connection.flush().ok()?;
            read_all(out.into())
        };
        let mut offer = Offer { types: &types, read: &mut read };
        let front = lock(&self.state.programs).front.clone();
        (self.on_copy)(&mut offer, front);
    }

    fn obey(&mut self, command: Command) -> Result<(), Box<dyn std::error::Error>> {
        match command {
            Command::Put(types, done) => {
                self.put(types.into());
                // So the paste that follows finds it there.
                self.queue.roundtrip(&mut self.state)?;
                done.send(true).ok();
            }
            Command::Paste { terminal, done, .. } => {
                self.paste(terminal);
                self.queue.roundtrip(&mut self.state)?;
                done.send(self.keyboard.is_some()).ok();
            }
        }
        Ok(())
    }

    fn put(&self, types: Arc<Types>) {
        let handle = self.queue.handle();
        let names: Vec<String> = types.iter().map(|(name, _)| name.clone()).collect();
        match &self.manager {
            Manager::Ext(manager, device) => {
                let source = manager.create_data_source(&handle, types);
                names.into_iter().for_each(|name| source.offer(name));
                device.set_selection(Some(&source));
            }
            Manager::Wlr(manager, device) => {
                let source = manager.create_data_source(&handle, types);
                names.into_iter().for_each(|name| source.offer(name));
                device.set_selection(Some(&source));
            }
        }
    }

    fn paste(&self, terminal: bool) {
        let keys = paste_keys(terminal).into_iter();
        match &self.keyboard {
            Some(Keyboard::Virtual(keyboard)) => {
                let time = self.started.elapsed().as_millis() as u32;
                // The desktop does not work out what is held from the keys. Shift is 1 and Ctrl is 4.
                let mut mods = 0;
                for (key, down) in keys {
                    keyboard.key(time, key, down.into());
                    let modifier = match key {
                        KEY_LEFTCTRL => 4,
                        KEY_LEFTSHIFT => 1,
                        _ => continue,
                    };
                    mods = if down { mods | modifier } else { mods & !modifier };
                    keyboard.modifiers(mods, 0, 0, 0);
                }
            }
            Some(Keyboard::Kwin(keyboard)) => keys.for_each(|(key, down)| keyboard.keyboard_key(key, down.into())),
            None => {}
        }
    }
}


#[cfg(test)]
mod tests {
    use std::net::Shutdown;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;
    use std::sync::Weak;
    use std::time::Duration;

    use super::*;

    fn numbers(numbers: &[u32]) -> Vec<u8> {
        numbers.iter().flat_map(|number| number.to_ne_bytes()).collect()
    }

    fn string(text: &str) -> Vec<u8> {
        let mut bytes = [&numbers(&[text.len() as u32 + 1])[..], text.as_bytes()].concat();
        bytes.resize((bytes.len() + 1).next_multiple_of(4), 0);
        bytes
    }

    fn event(from: u32, number: u32, arguments: &[u8]) -> Vec<u8> {
        [&numbers(&[from, (8 + arguments.len() as u32) << 16 | number])[..], arguments].concat()
    }

    /// All in one message, so the client reads it in one go.
    fn tell(desktop: &UnixStream, events: &[u8], pipes: [&std::io::PipeWriter; 3]) {
        let files = pipes.map(|pipe| pipe.as_raw_fd());
        let size = size_of_val(&files) as u32;
        // Numbers of 8 bytes, as the header has to be aligned.
        let mut control = [0u64; 8];
        let mut part = libc::iovec { iov_base: events.as_ptr().cast_mut().cast(), iov_len: events.len() };
        let sent = unsafe {
            let mut message: libc::msghdr = std::mem::zeroed();
            message.msg_iov = &mut part;
            message.msg_iovlen = 1;
            message.msg_control = control.as_mut_ptr().cast();
            message.msg_controllen = libc::CMSG_SPACE(size) as usize;
            let header = libc::CMSG_FIRSTHDR(&message);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(size) as usize;
            libc::CMSG_DATA(header).cast::<[i32; 3]>().write_unaligned(files);
            libc::sendmsg(desktop.as_raw_fd(), &message, 0)
        };
        assert_eq!(sent, events.len() as isize);
    }

    /// The test is the desktop at the other end of the socket. It never says that a number is free.
    #[test]
    fn a_cancelled_source_answers_every_send_and_then_keeps_nothing() {
        // More than a pipe holds, so a send lasts until somebody reads.
        const SIZE: usize = 1 << 20;
        for protocol in ["ext_data_control_manager_v1", "zwlr_data_control_manager_v1"] {
            let (here, desktop) = UnixStream::pair().unwrap();
            // A client that waits for more than it gets here fails then, and does not wait for ever.
            let end = desktop.try_clone().unwrap();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(10));
                end.shutdown(Shutdown::Both)
            });

            // The client numbers what it asks for: 2 is the list of what the desktop has, 3 the sign that the
            // list is complete, 4 the seat, 5 the manager, 6 the device, and 7 and 8 are the two sources.
            let global = |name, what| event(2, 0, &[numbers(&[name]), string(what), numbers(&[1])].concat());
            let answers = [global(1, "wl_seat"), global(2, protocol), event(3, 0, &numbers(&[0]))].concat();
            (&desktop).write_all(&answers).unwrap();
            let connection = Connection::from_socket(here).unwrap();
            let (globals, queue) = registry_queue_init::<State>(&connection).unwrap();
            let seat: WlSeat = globals.bind(&queue.handle(), 1..=1, ()).unwrap();
            let manager = manager(&globals, &queue.handle(), &seat).unwrap();
            let state = State { copied: None, look: None, windows: HashMap::new(), programs: Arc::default() };
            let commands = wake_channel().unwrap().1;
            let mut thread =
                Thread { connection, queue, state, manager, keyboard: None, commands, on_copy: |_, _| {}, started: Instant::now() };

            let clip = |byte: u8| Arc::<Types>::new(vec![("image/png".to_owned(), Arc::new(vec![byte; SIZE]))]);
            let (older, newer) = (clip(1), clip(2));
            let shares = [Arc::downgrade(&older), Arc::downgrade(&newer)];
            thread.put(older);
            thread.put(newer);

            let send = |source| event(source, 0, &string("image/png"));
            let cancelled = |source| event(source, 1, &[]);
            let pipes = [(); 3].map(|()| std::io::pipe().unwrap());
            tell(&desktop, &[send(7), cancelled(7), send(7), send(8)].concat(), pipes.each_ref().map(|(_, into)| into));
            let readers = pipes.map(|(out, _)| out);
            thread.queue.blocking_dispatch(&mut thread.state).unwrap();
            // Two programs still read the older one. One reads the newer one, which is on the clipboard too.
            assert_eq!(shares.each_ref().map(Weak::strong_count), [2, 2], "{protocol}");

            (&desktop).write_all(&cancelled(8)).unwrap();
            thread.queue.blocking_dispatch(&mut thread.state).unwrap();
            assert_eq!(shares.each_ref().map(Weak::strong_count), [2, 1], "{protocol}");

            for (reader, byte) in readers.into_iter().zip([1, 1, 2]) {
                assert!(read_all(reader.into()) == Some(vec![byte; SIZE]), "{protocol}: {byte}");
            }
        }
    }
}
