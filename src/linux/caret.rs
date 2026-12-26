//! Where the user types on X11. Programs tell IBus where their text cursor is, so that its list of
//! suggestions opens there. Clept listens to that and to nothing else, and changes nothing for IBus. On
//! Wayland the window itself finds the place (window/src/linux.rs), or GNOME's extension does.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Error, Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use clept::picker::Spot;
use rune_dbus::{Connection as Bus, Message, MessageFlags};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, Window};
use x11rb::rust_connection::RustConnection;

use super::clipboard::lock;
use super::{has_started, owner_changes};

const CONTEXT: &str = "org.freedesktop.IBus.InputContext";
const DBUS: &str = "org.freedesktop.DBus";

/// In pixels of the desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

/// What the programs have told IBus. Each text field, or each program, has a path of its own there.
#[derive(Default)]
struct Cursors {
    at: HashMap<String, Rect>,
    /// The one with the keyboard.
    focused: Option<String>,
}

impl Cursors {
    fn hear(&mut self, path: &str, method: &str, rect: Option<Rect>) {
        match (method, rect) {
            ("SetCursorLocation", Some(rect)) => {
                // Programs that closed say nothing, so now and then all is forgotten. The one in use
                // speaks again with the next key.
                if self.at.len() > 200 {
                    self.at.clear();
                }
                self.at.insert(path.to_owned(), rect);
            }
            ("FocusIn", _) => self.focused = Some(path.to_owned()),
            ("FocusOut", _) if self.focused.as_deref() == Some(path) => self.focused = None,
            _ => {}
        }
    }

    fn now(&self) -> Option<Rect> {
        let rect = *self.at.get(self.focused.as_ref()?)?;
        // Some say this when they have no text cursor.
        (rect != Rect { x: 0, y: 0, width: 0, height: 0 }).then_some(rect)
    }
}

pub struct Caret {
    x: RustConnection,
    root: Window,
    cursors: Arc<Mutex<Cursors>>,
}

impl Caret {
    pub fn start() -> Option<Caret> {
        let (x, screen) = x11rb::connect(None).ok()?;
        let root = x.setup().roots[screen].root;
        let cursors = Arc::<Mutex<Cursors>>::default();
        let heard = cursors.clone();
        std::thread::spawn(move || listen(&heard));
        Some(Caret { x, root, cursors })
    }

    /// The text cursor, or else the pointer. None when the X server does not even know that.
    pub fn spot(&self, at_cursor: bool) -> Option<Spot> {
        if let Some(cursor) = lock(&self.cursors).now().filter(|_| at_cursor) {
            return Some(Spot { x: cursor.x, top: cursor.y, bottom: cursor.y + cursor.height });
        }
        let pointer = self.x.query_pointer(self.root).ok()?.reply().ok()?;
        Some(Spot { x: pointer.root_x.into(), top: pointer.root_y.into(), bottom: pointer.root_y.into() })
    }
}

/// IBus may start after Clept, or again. Without it the pointer is the place.
fn listen(cursors: &Mutex<Cursors>) {
    const REPLY: Duration = Duration::from_secs(5);
    let Ok(bus) = Bus::session_timeout(REPLY) else { return };
    let Ok(started) = bus.subscribe(owner_changes("org.freedesktop.IBus"), REPLY) else { return };
    loop {
        if let Err(why) = listen_to_ibus(cursors)
            && why.kind() == std::io::ErrorKind::InvalidData
        {
            eprintln!("clept: IBus says something unknown: {why}");
        }
        *lock(cursors) = Cursors::default();
        loop {
            let Ok(message) = bus.wait_signal(started, None, None) else { return };
            if has_started(&message) {
                break;
            }
        }
    }
}

/// IBus has a bus of its own, and writes down where.
fn ibus_address() -> Option<String> {
    if let Ok(address) = std::env::var("IBUS_ADDRESS")
        && !address.is_empty()
    {
        return Some(address);
    }
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| Some(std::env::home_dir()?.join(".config")))?;
    let machine = ["/etc/machine-id", "/var/lib/dbus/machine-id"].into_iter().find_map(|file| std::fs::read_to_string(file).ok())?;
    let display = std::env::var("DISPLAY").ok()?;
    let (host, number) = display.split_once(':')?;
    let host = if host.is_empty() { "unix" } else { host };
    let file = format!("{}-{host}-{}", machine.trim(), number.split('.').next()?);
    let text = std::fs::read_to_string(config.join("ibus/bus").join(file)).ok()?;
    text.lines().find_map(|line| line.strip_prefix("IBUS_ADDRESS=")).map(str::to_owned)
}

fn unescape_dbus(value: &str) -> Option<String> {
    let mut bytes = value.bytes();
    let mut out = Vec::with_capacity(value.len());
    while let Some(byte) = bytes.next() {
        out.push(match byte {
            b'%' => {
                let digit = |byte: Option<u8>| (byte? as char).to_digit(16);
                (digit(bytes.next())? * 16 + digit(bytes.next())?) as u8
            }
            other => other,
        });
    }
    String::from_utf8(out).ok()
}

fn connect(address: &str) -> Result<UnixStream, Error> {
    let mut last_error = None;
    for entry in address.split(';') {
        let Some(options) = entry.strip_prefix("unix:") else { continue };
        for option in options.split(',') {
            let result = match option.split_once('=') {
                Some(("path", path)) => {
                    let Some(path) = unescape_dbus(path) else { continue };
                    UnixStream::connect(path)
                }
                Some(("abstract", name)) => {
                    let Some(name) = unescape_dbus(name) else { continue };
                    SocketAddr::from_abstract_name(name).and_then(|addr| UnixStream::connect_addr(&addr))
                }
                _ => continue,
            };
            match result {
                Ok(stream) => return Ok(stream),
                Err(why) => last_error = Some(why),
            }
        }
    }
    Err(last_error.unwrap_or_else(|| Error::other("no socket in the address")))
}

/// Not with rune_dbus' connection: that one answers every call it gets, and these are calls to IBus of
/// which Clept only gets a copy.
fn listen_to_ibus(cursors: &Mutex<Cursors>) -> Result<(), Error> {
    let wrong = |why: rune_dbus::Error| Error::new(std::io::ErrorKind::InvalidData, why.to_string());
    let mut stream = BufReader::new(connect(&ibus_address().ok_or(Error::other("no IBus"))?)?);
    let user: String = unsafe { libc::geteuid() }.to_string().bytes().map(|digit| format!("{digit:02x}")).collect();
    write!(stream.get_mut(), "\0AUTH EXTERNAL {user}\r\n")?;
    let mut answer = String::new();
    stream.read_line(&mut answer)?;
    if !answer.starts_with("OK") {
        return Err(Error::other("IBus refused"));
    }
    stream.get_mut().write_all(b"BEGIN\r\n")?;
    let mut serial = 0;
    let mut call = |method: &str, rule: Option<String>| {
        serial += 1;
        let path = "/org/freedesktop/DBus";
        let message = match rule {
            Some(rule) => Message::method_call(serial, Some(DBUS), path, Some(DBUS), method, MessageFlags::NO_REPLY_EXPECTED, &(rule,)),
            None => Message::method_call(serial, Some(DBUS), path, Some(DBUS), method, MessageFlags(0), &()),
        };
        message.and_then(|message| message.to_wire_bytes()).map_err(wrong)
    };
    let mut hello = call("Hello", None)?;
    for method in ["SetCursorLocation", "FocusIn", "FocusOut"] {
        hello.extend(call("AddMatch", Some(format!("eavesdrop='true',type='method_call',interface='{CONTEXT}',member='{method}'")))?);
    }
    stream.get_mut().write_all(&hello)?;
    loop {
        let mut head = [0; 16];
        stream.read_exact(&mut head)?;
        let (_, length) = Message::parse_frame_lengths(&head).map_err(wrong)?;
        if !(16..=16 * 1024 * 1024).contains(&length) {
            return Err(Error::new(std::io::ErrorKind::InvalidData, "invalid IBus message length"));
        }
        let mut whole = head.to_vec();
        whole.resize(length, 0);
        stream.read_exact(&mut whole[16..])?;
        let message = Message::from_wire(&whole, Vec::new(), false).map_err(wrong)?;
        if message.header.interface.as_deref() == Some(CONTEXT)
            && let (Some(path), Some(method)) = (&message.header.path, &message.header.member)
        {
            let rect = message.decode_body::<(i32, i32, i32, i32)>().ok().map(|(x, y, width, height)| Rect { x, y, width, height });
            lock(cursors).hear(path.as_str(), method, rect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_field_with_the_keyboard_counts() {
        let rect = Rect { x: 5, y: 6, width: 1, height: 9 };
        let mut cursors = Cursors::default();
        cursors.hear("/1", "SetCursorLocation", Some(rect));
        assert_eq!(cursors.now(), None);
        cursors.hear("/1", "FocusIn", None);
        assert_eq!(cursors.now(), Some(rect));
        // The next one may speak before the last one has finished.
        cursors.hear("/2", "FocusIn", None);
        cursors.hear("/1", "FocusOut", None);
        assert_eq!(cursors.now(), None);
        cursors.hear("/2", "SetCursorLocation", Some(Rect { x: 0, y: 0, width: 0, height: 0 }));
        assert_eq!(cursors.now(), None);
    }

    #[test]
    fn dbus_address_percent_unescape_works() {
        assert_eq!(unescape_dbus("/tmp/my%20bus%2F1"), Some("/tmp/my bus/1".into()));
        assert_eq!(unescape_dbus("/tmp/bad%2"), None);
    }
}
