//! The keys that open the list. No two desktops hand them out the same way, and some not at all: there
//! the user writes a line into the desktop's own settings that starts `clept`.

use std::io::{BufRead, BufReader, Error, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use clept::settings::{Hotkey, HotkeyKey};
use rune_dbus::{Connection as Bus, DbusDecode, DbusEncode, DecodeBody, Decoder, EncodeBody, Encoder, MatchRule};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{ConnectionExt, GrabMode, ModMask, Window};
use x11rb::rust_connection::RustConnection;

use super::clipboard::lock;
use super::gnome::Gnome;
use super::{ID, is_desktop};

/// Runs on a thread of this file, which must not wait for anything.
pub type OnPress = fn();

/// The hotkey in use, for when the desktop forgets it: Sway and Hyprland do when they read their
/// settings again.
type Current = Arc<Mutex<Option<Hotkey>>>;

pub struct Hotkeys {
    way: Way,
    current: Current,
}

enum Way {
    Sway(PathBuf),
    Hyprland(PathBuf),
    Kde(Kde),
    Gnome(Arc<Gnome>),
    X11(Arc<RustConnection>, Window),
    /// niri, COSMIC, and every other Wayland desktop.
    Settings,
}

impl Hotkeys {
    /// `gnome` is there when GNOME runs. `folder` is Clept's own.
    pub fn new(on_press: OnPress, gnome: Option<Arc<Gnome>>, folder: &Path) -> Hotkeys {
        let current = Current::default();
        let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let way = if let Some(gnome) = gnome {
            Some(Way::Gnome(gnome))
        } else if let Some(socket) = set("SWAYSOCK") {
            listen_to_sway(PathBuf::from(socket), on_press, current.clone()).ok().map(Way::Sway)
        } else if let (Some(name), Some(runtime)) = (set("HYPRLAND_INSTANCE_SIGNATURE"), set("XDG_RUNTIME_DIR")) {
            listen_to_hyprland(Path::new(&runtime).join("hypr").join(name), on_press, current.clone()).ok().map(Way::Hyprland)
        } else if is_desktop("KDE") {
            Kde::new(on_press, folder).ok().map(Way::Kde)
        } else if set("WAYLAND_DISPLAY").is_none() {
            listen_to_x11(on_press).ok().map(|(x, root)| Way::X11(x, root))
        } else {
            None
        };
        Hotkeys { way: way.unwrap_or(Way::Settings), current }
    }

    /// Whether Clept can set the hotkey here. If not, only the user can.
    pub fn can_set(&self) -> bool {
        !matches!(self.way, Way::Settings)
    }

    /// Takes the hotkey and lets go of the one before. False when another program has it.
    pub fn set(&mut self, hotkey: Hotkey) -> bool {
        self.release();
        let taken = match &mut self.way {
            Way::Sway(socket) => !sway_uses(socket, hotkey) && sway_bind(socket, hotkey),
            Way::Hyprland(folder) => !hyprland_uses(folder, hotkey) && hyprland_bind(folder, hotkey),
            Way::Kde(kde) => kde.take(hotkey).unwrap_or(false),
            Way::Gnome(gnome) => gnome.set_hotkey(Some(hotkey)),
            Way::X11(x, root) => x11_grab(x, *root, hotkey).unwrap_or(false),
            Way::Settings => false,
        };
        *lock(&self.current) = taken.then_some(hotkey);
        taken
    }

    /// Everything is as it was before Clept, too: called when it ends.
    pub fn release(&mut self) {
        // First, so nothing binds it again.
        let Some(old) = lock(&self.current).take() else { return };
        match &mut self.way {
            Way::Sway(socket) => _ = sway(socket, 0, &format!("unbindsym --to-code {}", sway_keys(old))),
            Way::Hyprland(folder) => _ = hyprland(folder, &format!("keyword unbind {}", hyprland_keys(old))),
            Way::Kde(kde) => kde.give_back(),
            Way::Gnome(gnome) => _ = gnome.set_hotkey(None),
            // The only one of this connection.
            Way::X11(x, root) => _ = x.ungrab_key(0, *root, ModMask::ANY).map(|_| x.flush()),
            Way::Settings => {}
        }
    }
}

pub fn key_name(key: HotkeyKey) -> String {
    match key {
        HotkeyKey::Char(char) => char.to_ascii_lowercase().to_string(),
        HotkeyKey::F(number) => format!("F{number}"),
    }
}

/// The names of the keys to hold, as a desktop calls Ctrl, Alt, Shift and Super.
pub fn held(hotkey: Hotkey, [ctrl, alt, shift, win]: [&str; 4]) -> Vec<&str> {
    let all = [(hotkey.ctrl, ctrl), (hotkey.alt, alt), (hotkey.shift, shift), (hotkey.win, win)];
    all.into_iter().filter(|(on, _)| *on).map(|(_, name)| name).collect()
}

/// Whatever the desktop's connection says ends with the desktop. Then only the hotkey is lost here, as
/// the clipboard's thread ends the program.
fn on_a_thread(run: impl FnOnce() -> Result<(), Error> + Send + 'static) {
    std::thread::spawn(move || {
        if let Err(why) = run() {
            eprintln!("clept: the hotkey is lost: {why}");
        }
    });
}

// ---- Sway ------------------------------------------------------------------------

/// Does nothing itself. Sway tells its listeners about it, and nothing is written to its settings.
const SWAY_COMMAND: &str = "nop clept";

fn sway_keys(hotkey: Hotkey) -> String {
    let mut keys = held(hotkey, ["Ctrl", "Mod1", "Shift", "Mod4"]);
    let key = key_name(hotkey.key);
    keys.push(&key);
    keys.join("+")
}

fn sway_send(stream: &mut UnixStream, kind: u32, text: &str) -> Result<(), Error> {
    let mut message = b"i3-ipc".to_vec();
    message.extend((text.len() as u32).to_ne_bytes());
    message.extend(kind.to_ne_bytes());
    message.extend(text.as_bytes());
    stream.write_all(&message)
}

/// One message: its kind and its JSON.
fn sway_receive(stream: &mut UnixStream) -> Result<(u32, String), Error> {
    let mut head = [0; 14];
    stream.read_exact(&mut head)?;
    let number = |at: usize| u32::from_ne_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let mut text = vec![0; number(6) as usize];
    stream.read_exact(&mut text)?;
    Ok((number(10), String::from_utf8_lossy(&text).into_owned()))
}

fn sway(socket: &Path, kind: u32, text: &str) -> Result<String, Error> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    sway_send(&mut stream, kind, text)?;
    Ok(sway_receive(&mut stream)?.1)
}

fn sway_bind(socket: &Path, hotkey: Hotkey) -> bool {
    // To the key's place, so it also works while the user types in an alphabet without a V.
    let command = format!("bindsym --to-code --no-repeat --no-warn {} {SWAY_COMMAND}", sway_keys(hotkey));
    sway(socket, 0, &command).is_ok_and(|answer| answer.contains(r#""success": true"#) || answer.contains(r#""success":true"#))
}

/// Whether the user's own settings bind these keys. Binding them would replace that until Sway reads
/// its settings again, without a word. Files that they include are not looked at, as Sway does not
/// hand them out.
fn sway_uses(socket: &Path, hotkey: Hotkey) -> bool {
    const GET_CONFIG: u32 = 9;
    let answer = sway(socket, GET_CONFIG, "").unwrap_or_default();
    config_uses(&answer.replace("\\n", "\n").replace("\\t", " "), hotkey)
}

fn expand_sway_vars(text: &str, variables: &[(&str, String)]) -> String {
    let mut ordered: Vec<&(&str, String)> = variables.iter().collect();
    ordered.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        if let Some((_, value, len)) = ordered.iter().find_map(|(name, value)| {
            let tail = rest.strip_prefix(*name)?;
            let boundary = tail.chars().next().is_none_or(|ch| !ch.is_ascii_alphanumeric() && ch != '_');
            boundary.then_some((*name, value.as_str(), name.len()))
        }) {
            out.push_str(value);
            rest = &rest[len..];
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out
}

fn config_uses(config: &str, hotkey: Hotkey) -> bool {
    let sorted = |keys: &str| {
        let mut keys: Vec<String> = keys.split('+').map(|key| key.to_lowercase()).collect();
        for key in &mut keys {
            match key.as_str() {
                "control" => *key = "ctrl".into(),
                "alt" => *key = "mod1".into(),
                "super" => *key = "mod4".into(),
                _ => {}
            }
        }
        keys.sort();
        keys
    };
    let wanted = sorted(&sway_keys(hotkey));
    let mut variables: Vec<(&str, String)> = Vec::new();
    let mut mode_depth = 0usize;
    for line in config.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut words = trimmed.split_whitespace();
        let first = words.next();
        if mode_depth > 0 {
            if trimmed.contains('{') {
                mode_depth += trimmed.matches('{').count();
            }
            if trimmed.contains('}') {
                mode_depth = mode_depth.saturating_sub(trimmed.matches('}').count());
            }
            continue;
        }
        match first {
            Some("mode") if trimmed.contains('{') => {
                mode_depth = trimmed.matches('{').count().saturating_sub(trimmed.matches('}').count());
            }
            Some("set") => {
                if let (Some(name), Some(value)) = (words.next(), words.next()) {
                    let value = expand_sway_vars(value, &variables);
                    if let Some(existing) = variables.iter_mut().find(|(other, _)| *other == name) {
                        existing.1 = value;
                    } else {
                        variables.push((name, value));
                    }
                }
            }
            Some("bindsym") => {
                let keys = words.find(|word| !word.starts_with("--")).unwrap_or_default();
                if sorted(&expand_sway_vars(keys, &variables)) == wanted {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn listen_to_sway(socket: PathBuf, on_press: OnPress, current: Current) -> Result<PathBuf, Error> {
    const SUBSCRIBE: u32 = 2;
    const WORKSPACE: u32 = 0x8000_0000;
    const BINDING: u32 = 0x8000_0005;
    let mut stream = UnixStream::connect(&socket)?;
    sway_send(&mut stream, SUBSCRIBE, r#"["binding", "workspace"]"#)?;
    let path = socket.clone();
    on_a_thread(move || {
        loop {
            let (kind, text) = sway_receive(&mut stream)?;
            let says = |name: &str, value: &str| text.contains(&format!("\"{name}\": \"{value}\"")) || text.contains(&format!("\"{name}\":\"{value}\""));
            if kind == BINDING && says("command", SWAY_COMMAND) {
                on_press();
            } else if kind == WORKSPACE
                && says("change", "reload")
                && let Some(hotkey) = *lock(&current)
                && !sway_uses(&path, hotkey)
            {
                sway_bind(&path, hotkey);
            }
        }
    });
    Ok(socket)
}

// ---- Hyprland --------------------------------------------------------------------

fn hyprland_keys(hotkey: Hotkey) -> String {
    format!("{},{}", held(hotkey, ["CTRL", "ALT", "SHIFT", "SUPER"]).join(" "), key_name(hotkey.key).to_uppercase())
}

fn hyprland(folder: &Path, command: &str) -> Result<String, Error> {
    let mut stream = UnixStream::connect(folder.join(".socket.sock"))?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(command.as_bytes())?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    Ok(answer)
}

/// It only says "clept" to whoever listens, and is not written to the user's settings.
fn hyprland_bind(folder: &Path, hotkey: Hotkey) -> bool {
    hyprland(folder, &format!("keyword bind {},event,clept", hyprland_keys(hotkey))).is_ok_and(|answer| answer.trim() == "ok")
}

/// Hyprland would do both, and letting go of the keys later would take the user's away too.
fn hyprland_uses(folder: &Path, hotkey: Hotkey) -> bool {
    let binds = hyprland(folder, "j/binds").unwrap_or_default();
    hyprland_binds_use(&binds, hotkey)
}

fn hyprland_binds_use(binds: &str, hotkey: Hotkey) -> bool {
    let numbers = [(hotkey.shift, 1), (hotkey.ctrl, 4), (hotkey.alt, 8), (hotkey.win, 64)];
    let held: u32 = numbers.iter().filter(|(on, _)| *on).map(|(_, number)| number).sum();
    let key = key_name(hotkey.key);
    let value = |bind: &str, name: &str| {
        let rest = bind.split_once(&format!("\"{name}\":"))?.1;
        Some(rest.split([',', '\n', '}']).next()?.trim().trim_matches('"').to_owned())
    };
    binds.split('{').any(|bind| {
        let global = value(bind, "submap").is_none_or(|submap| submap.is_empty());
        let same = global
            && value(bind, "modmask") == Some(held.to_string())
            && value(bind, "key").is_some_and(|bound| bound.eq_ignore_ascii_case(&key));
        // Clept's own from before, if it crashed.
        same && value(bind, "arg").as_deref() != Some("clept")
    })
}

fn listen_to_hyprland(folder: PathBuf, on_press: OnPress, current: Current) -> Result<PathBuf, Error> {
    let events = BufReader::new(UnixStream::connect(folder.join(".socket2.sock"))?);
    let path = folder.clone();
    on_a_thread(move || {
        for line in events.lines() {
            match line?.as_str() {
                "custom>>clept" => on_press(),
                "configreloaded>>" => {
                    if let Some(hotkey) = *lock(&current)
                        && !hyprland_uses(&path, hotkey)
                    {
                        hyprland_bind(&path, hotkey);
                    }
                }
                _ => {}
            }
        }
        Err(Error::other("Hyprland ended"))
    });
    Ok(folder)
}

// ---- X11 -------------------------------------------------------------------------

fn listen_to_x11(on_press: OnPress) -> Result<(Arc<RustConnection>, Window), Box<dyn std::error::Error>> {
    let (x, screen) = x11rb::connect(None)?;
    let root = x.setup().roots[screen].root;
    let x = Arc::new(x);
    let events = x.clone();
    on_a_thread(move || {
        // A key that stays down goes up and down again at the same moment.
        let mut released = 0;
        loop {
            match events.wait_for_event().map_err(Error::other)? {
                Event::KeyPress(press) if press.time != released => on_press(),
                Event::KeyRelease(release) => released = release.time,
                _ => {}
            }
        }
    });
    Ok((x, root))
}

fn x11_grab(x: &RustConnection, root: Window, hotkey: Hotkey) -> Result<bool, Box<dyn std::error::Error>> {
    // The number X11 has for what a key writes. Letters are their Latin-1 codes.
    let wanted = match hotkey.key {
        HotkeyKey::Char(char) => char.to_ascii_lowercase() as u32,
        HotkeyKey::F(number) => 0xffbd + number as u32,
    };
    let (first, last) = (x.setup().min_keycode, x.setup().max_keycode);
    let map = x.get_keyboard_mapping(first, last - first + 1)?.reply()?;
    let per_key = map.keysyms_per_keycode as usize;
    // Any of a key's letters, so it also works with a second alphabet on the keyboard.
    let Some(at) = map.keysyms.chunks(per_key.max(1)).position(|key| key.contains(&wanted)) else { return Ok(false) };
    let keys = [(hotkey.ctrl, ModMask::CONTROL), (hotkey.alt, ModMask::M1), (hotkey.shift, ModMask::SHIFT), (hotkey.win, ModMask::M4)];
    let held = keys.into_iter().filter(|(on, _)| *on).fold(ModMask::from(0u16), |all, (_, one)| all | one);
    // Caps Lock and Num Lock count as held keys here.
    for locks in [ModMask::from(0u16), ModMask::LOCK, ModMask::M2, ModMask::LOCK | ModMask::M2] {
        let grabbed = x.grab_key(false, root, held | locks, first + at as u8, GrabMode::ASYNC, GrabMode::ASYNC)?;
        // An error means that another program has it.
        if grabbed.check().is_err() {
            x.ungrab_key(0, root, ModMask::ANY)?.check()?;
            return Ok(false);
        }
    }
    Ok(true)
}

// ---- KDE -------------------------------------------------------------------------

const ACCEL: &str = "org.kde.kglobalaccel";
const REPLY: Duration = Duration::from_secs(5);
/// What the user reads in KDE's settings.
const ACTION: [&str; 4] = [ID, "open", "Clept", "Open the clipboard history"];
/// KDE's own clipboard list, which has Meta+V.
const CLIPBOARD_ACTION: &str = "show-on-mouse-pos";

/// KDE sends a key to the program that asked for it first, so its own clipboard has to let go of Meta+V
/// while Clept uses it. KDE saves that change. So Clept writes down what to put back, and a second
/// small process waits to do so, should this one crash.
struct Kde {
    bus: Bus,
    /// The action that had the key, and the keys it had. There while they are not given back.
    note: PathBuf,
    guard: Option<Child>,
}

/// One combination of keys, as the bus has it: Qt's numbers, up to four pressed one after the other.
type Keys = One<Vec<i32>>;
/// An action's name, its title, then the same of its program and of its group, its keys and its first keys.
type Info = (String, String, String, String, String, String, Vec<i32>, Vec<i32>);

fn qt_key(hotkey: Hotkey) -> i32 {
    let held = [(hotkey.shift, 0x0200_0000), (hotkey.ctrl, 0x0400_0000), (hotkey.alt, 0x0800_0000), (hotkey.win, 0x1000_0000)];
    let key = match hotkey.key {
        HotkeyKey::Char(char) => char as i32,
        HotkeyKey::F(number) => 0x0100_002f + number as i32,
    };
    held.iter().filter(|(on, _)| *on).fold(key, |all, (_, one)| all | one)
}

/// A D-Bus structure with one field, which is how Qt sends keys. Rune has them from two fields up.
#[derive(Clone, PartialEq)]
struct One<T>(T);

impl<T: DbusEncode> DbusEncode for One<T> {
    fn write_signature(out: &mut String) {
        out.push('(');
        T::write_signature(out);
        out.push(')');
    }

    fn alignment() -> usize {
        8
    }

    fn encode(&self, out: &mut Encoder) -> rune_dbus::Result<()> {
        out.write_struct(|out| self.0.encode(out))
    }
}

impl<T: DbusDecode> DbusDecode for One<T> {
    fn expected_signature(out: &mut String) {
        out.push('(');
        T::expected_signature(out);
        out.push(')');
    }

    fn alignment() -> usize {
        8
    }

    fn decode(from: &mut Decoder<'_>) -> rune_dbus::Result<One<T>> {
        from.read_struct(|from| T::decode(from).map(One))
    }
}

fn accel<Reply: DecodeBody>(bus: &Bus, method: &str, args: &impl EncodeBody) -> Result<Reply, rune_dbus::Error> {
    bus.call(Some(ACCEL), "/kglobalaccel", Some("org.kde.KGlobalAccel"), method, args, REPLY)
}

impl Kde {
    fn new(on_press: OnPress, folder: &Path) -> Result<Kde, rune_dbus::Error> {
        let note = folder.join("kde-shortcut.txt");
        let bus = Bus::session_timeout(REPLY)?;
        // One that crashed together with its guard, as in a power cut.
        put_back(&bus, &note);
        accel::<()>(&bus, "doRegister", &(ACTION.to_vec(),))?;
        let events = Bus::session_timeout(REPLY)?;
        let path = format!("/component/{}", ID.replace('.', "_"));
        let pressed = MatchRule::signal().path(path).interface("org.kde.kglobalaccel.Component").member("globalShortcutPressed");
        let pressed = events.subscribe(pressed, REPLY)?;
        on_a_thread(move || {
            loop {
                events.wait_signal(pressed, None, None).map_err(|why| Error::other(why.to_string()))?;
                on_press();
            }
        });
        Ok(Kde { bus, note, guard: None })
    }

    fn take(&mut self, hotkey: Hotkey) -> Result<bool, rune_dbus::Error> {
        let key: Keys = One(vec![qt_key(hotkey), 0, 0, 0]);
        // 0 asks for these keys alone, and not for those that start with them.
        let users: Vec<Info> = accel(&self.bus, "globalShortcutsByKey", &(key.clone(), One(0)))?;
        let mut others = users.into_iter().filter(|user| user.2 != ID);
        if let Some(other) = others.next() {
            if other.1.is_empty() || other.0 != CLIPBOARD_ACTION || others.next().is_some() {
                return Ok(false);
            }
            self.borrow([other.2, other.0, other.3, other.1], &key)?;
        }
        // 2 says that the program runs, and 4 that these keys count and not saved ones.
        if let Err(why) = accel::<Vec<Keys>>(&self.bus, "setShortcutKeys", &(ACTION.to_vec(), vec![key], 6u32)) {
            self.give_back();
            return Err(why);
        }
        Ok(true)
    }

    /// Takes a key from another action.
    fn borrow(&mut self, action: [String; 4], key: &Keys) -> Result<(), rune_dbus::Error> {
        let had: Vec<Keys> = accel(&self.bus, "shortcutKeys", &(action.to_vec(),))?;
        let line = |keys: &Keys| keys.0.iter().map(|key| key.to_string()).collect::<Vec<_>>().join(" ");
        let note = action.iter().cloned().chain(had.iter().map(line)).collect::<Vec<_>>().join("\n");
        // In this order: at every moment somebody knows what to put back.
        std::fs::write(&self.note, note)?;
        let guard = Command::new(std::env::current_exe()?).arg("--give-back").arg(&self.note).stdin(Stdio::piped()).spawn()?;
        self.guard = Some(guard);
        let left: Vec<Keys> = had.into_iter().filter(|keys| keys.0.first() != key.0.first()).collect();
        if let Err(why) = accel::<()>(&self.bus, "setForeignShortcutKeys", &(action.to_vec(), left)) {
            self.give_back();
            return Err(why);
        }
        Ok(())
    }

    fn give_back(&mut self) {
        accel::<bool>(&self.bus, "unregister", &(ACTION[0], ACTION[1])).ok();
        if let Some(mut guard) = self.guard.take() {
            // Its input ends here, as it would in a crash.
            drop(guard.stdin.take());
            guard.wait().ok();
        }
        // For the next hotkey, and after the guard, which unregisters it too.
        accel::<()>(&self.bus, "doRegister", &(ACTION.to_vec(),)).ok();
    }
}

/// Gives an action the keys that the note says, unless the user has changed them since.
fn put_back(bus: &Bus, note: &Path) {
    let Ok(text) = std::fs::read_to_string(note) else { return };
    let mut lines = text.lines();
    let action: Vec<&str> = lines.by_ref().take(4).collect();
    // KDE keeps the keys of a program that crashed, and gives nobody a key that another one has.
    accel::<bool>(bus, "unregister", &(ACTION[0], ACTION[1])).ok();
    let had: Vec<Keys> = lines.map(|line| One(line.split(' ').filter_map(|key| key.parse().ok()).collect())).collect();
    let Ok(now) = accel::<Vec<Keys>>(bus, "shortcutKeys", &(action.clone(),)) else { return };
    // An action without a key has one of only zeros.
    let untouched = now.iter().all(|keys| keys.0.iter().all(|key| *key == 0) || had.contains(keys));
    let done = !untouched || accel::<()>(bus, "setForeignShortcutKeys", &(action, had)).is_ok();
    if done {
        std::fs::remove_file(note).ok();
    }
}

/// The second process: `clept --give-back FILE`. It waits until the first one is gone.
pub fn give_back(note: &Path) {
    // At the end of the session everybody is asked to end at once, and this one has something to do then.
    unsafe {
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(signal, libc::SIG_IGN);
        }
    }
    std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).ok();
    if let Ok(bus) = Bus::session_timeout(REPLY) {
        put_back(&bus, note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_users_own_sway_binding_is_seen() {
        let uses = |config: &str| config_uses(config, Hotkey::WIN_V);
        assert!(uses("set $mod Mod4\nbindsym $mod+v splitv"));
        assert!(uses("  bindsym --release Super+V exec x"));
        assert!(!uses("set $mod Mod1\nbindsym $mod+v splitv\nbindsym Mod4+Shift+v x\n# bindsym Mod4+v x"));
        // Prefix variable names must not corrupt longer variables.
        assert!(!uses("set $mod Mod4\nset $mod_alt Mod1\nbindsym $mod_alt+v splitv"));
        // Redefined variables use the latest value.
        assert!(uses("set $mod Mod1\nset $mod Mod4\nbindsym $mod+v splitv"));
        assert!(!uses("set $mod Mod4\nset $mod Mod1\nbindsym $mod+v splitv"));
        // Mode blocks do not conflict with global bindings.
        assert!(!uses("mode \"resize\" {\n  bindsym Mod4+v resize grow\n}"));
        assert!(uses("mode \"resize\" {\n  bindsym Mod4+h resize shrink\n}\nbindsym Mod4+v splitv"));
    }

    #[test]
    fn hyprland_submap_bindings_do_not_conflict_with_global() {
        let submap_only = r#"[{"submap": "resize", "modmask": 64, "key": "v", "arg": "something"}]"#;
        assert!(!hyprland_binds_use(submap_only, Hotkey::WIN_V));
        let global = r#"[{"submap": "", "modmask": 64, "key": "v", "arg": "something"}]"#;
        assert!(hyprland_binds_use(global, Hotkey::WIN_V));
        let own = r#"[{"submap": "", "modmask": 64, "key": "v", "arg": "clept"}]"#;
        assert!(!hyprland_binds_use(own, Hotkey::WIN_V));
    }

    #[test]
    fn hotkeys_have_the_names_of_each_desktop() {
        let all = Hotkey::parse("Ctrl+Alt+Shift+Super+F12").unwrap();
        assert_eq!((sway_keys(Hotkey::WIN_V), sway_keys(all)), ("Mod4+v".into(), "Ctrl+Mod1+Shift+Mod4+F12".into()));
        assert_eq!((hyprland_keys(Hotkey::WIN_V), hyprland_keys(all)), ("SUPER,V".into(), "CTRL ALT SHIFT SUPER,F12".into()));
        assert_eq!((qt_key(Hotkey::WIN_V), qt_key(all)), (0x1000_0056, 0x1e00_0000 | 0x0100_003b));
    }
}
