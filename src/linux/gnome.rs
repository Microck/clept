//! Clept's extension of GNOME Shell (gnome/ in the repository). GNOME lets no other program have a
//! hotkey, place a window, press keys or know which program is in front.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use clept::settings::Hotkey;
use rune_dbus::{Connection, DecodeBody, EncodeBody, MatchRule};

use super::clipboard::{Programs, lock};
use super::hotkey::{held, key_name};
use super::{has_started, is_desktop, owner_changes};

const NAME: &str = "io.github.microck.clept.Shell";
const PATH: &str = "/io/github/microck/clept/Shell";
const REPLY: Duration = Duration::from_secs(2);

pub struct Gnome {
    bus: Connection,
    pub programs: Arc<Mutex<Programs>>,
    /// What the extension is asked for each time it starts. GNOME ends it while the screen is locked.
    hotkey: Mutex<Option<Hotkey>>,
}

impl Gnome {
    /// None when this is not GNOME on Wayland. The extension may be missing all the same.
    pub fn start(on_press: fn()) -> Option<Arc<Gnome>> {
        if !is_desktop("GNOME") || std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return None;
        }
        let events = Connection::session_timeout(REPLY).ok()?;
        let of = |member: &str| MatchRule::signal().path(PATH).interface(NAME).member(member);
        let pressed = events.subscribe(of("Pressed"), REPLY).ok()?;
        let windows = events.subscribe(of("Windows"), REPLY).ok()?;
        let started = events.subscribe(owner_changes(NAME), REPLY).ok()?;
        // Another connection than the one that waits, so an answer never reaches the wrong thread.
        let bus = Connection::session_timeout(REPLY).ok()?;
        let gnome = Arc::new(Gnome { bus, programs: Arc::default(), hotkey: Mutex::default() });
        let same = gnome.clone();
        gnome.ask_windows();
        std::thread::spawn(move || {
            let wait = || rune_dbus::poll_until(&mut [rune_dbus::PollSource::read(events.as_fd())], None).is_ok() && events.pump_incoming().is_ok();
            // Ends with the desktop.
            while wait() {
                while events.try_next_signal(pressed).is_some() {
                    on_press();
                }
                while let Some(message) = events.try_next_signal(windows) {
                    if let Ok((front, open)) = message.decode_body() {
                        same.see(front, open);
                    }
                }
                while let Some(message) = events.try_next_signal(started) {
                    if has_started(&message) {
                        same.bind();
                        same.ask_windows();
                    }
                }
            }
        });
        Some(gnome)
    }

    fn call<Reply: DecodeBody>(&self, method: &str, args: &impl EncodeBody) -> Option<Reply> {
        self.bus.call(Some(NAME), PATH, Some(NAME), method, args, REPLY).ok()
    }

    pub fn is_installed(&self) -> bool {
        self.bus.name_has_owner(NAME, REPLY).unwrap_or(false)
    }

    /// False when GNOME uses these keys for something else than its list of messages, which the
    /// extension takes them from.
    pub fn set_hotkey(&self, hotkey: Option<Hotkey>) -> bool {
        *lock(&self.hotkey) = hotkey;
        self.bind()
    }

    fn bind(&self) -> bool {
        // An empty text lets go of the keys.
        let keys = lock(&self.hotkey).map(accelerator).unwrap_or_default();
        self.call("SetHotkey", &(keys,)).unwrap_or(false)
    }

    /// The list is about to open: at the text cursor or else at the pointer, or near the top if the user
    /// does not want that.
    pub fn place(&self, at_cursor: bool) {
        self.call::<()>("Place", &(at_cursor,));
    }

    pub fn paste(&self, terminal: bool) -> bool {
        self.call("Paste", &(terminal,)).unwrap_or(false)
    }

    fn ask_windows(&self) {
        if let Some((front, open)) = self.call("GetWindows", &()) {
            self.see(front, open);
        }
    }

    fn see(&self, front: String, open: Vec<String>) {
        lock(&self.programs).see(Some(front), open);
    }
}

/// As GTK writes it: "<Super>v".
fn accelerator(hotkey: Hotkey) -> String {
    held(hotkey, ["<Control>", "<Alt>", "<Shift>", "<Super>"]).concat() + &key_name(hotkey.key)
}
