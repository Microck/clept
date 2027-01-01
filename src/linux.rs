//! Clept on Linux: the tray icon, the hotkey and the menu. What it shares with other systems is in
//! src/tray.rs, which calls the public functions here.
//!
//! The main thread is the tray's thread. It waits for what the others send it: the icon, the hotkey and
//! the window.

mod caret;
pub mod clipboard;
mod formats;
mod gnome;
mod hotkey;
mod icon;
mod programs;
mod wayland;
mod x11;

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

use clept::ID;
use clept::picker::{Page, ToTray};
use clept::settings::{Hotkey, Program, Settings};
use rune_dbus::{MatchRule, Message};

pub use programs::{alert, ask};

use crate::tray::{self, PAUSED, SKIP_NEXT, settings};
use caret::Caret;
use clipboard::{Clipboard, lock};
use gnome::Gnome;
use hotkey::Hotkeys;
use icon::{Answers, Tray, Wish};

/// What the user calls it.
pub const COMPUTER: &str = "computer";

enum Event {
    Hotkey,
    Wish(Wish),
    /// The window sent something that this thread has to do.
    FromWindow(u64, ToTray),
}

static EVENTS: OnceLock<Sender<Event>> = OnceLock::new();
static DESKTOP: OnceLock<Desktop> = OnceLock::new();

/// Clept's connections to the desktop.
struct Desktop {
    clipboard: Clipboard,
    hotkeys: Mutex<Hotkeys>,
    /// Whether Clept can set the hotkey here. If not, only the user can.
    sets_hotkey: bool,
    /// Only on GNOME, and only on X11.
    gnome: Option<Arc<Gnome>>,
    caret: Option<Caret>,
    icon: Tray,
}

fn desktop() -> &'static Desktop {
    DESKTOP.get().expect("run makes it before the window's process")
}

/// Whether this desktop, or one that it is made from, calls itself this.
fn is_desktop(wanted: &str) -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|names| names.split(':').any(|name| name == wanted))
}

/// The signals of the bus that say when this name gets an owner, or loses it.
fn owner_changes(name: &str) -> MatchRule {
    MatchRule::signal().sender("org.freedesktop.DBus").member("NameOwnerChanged").arg(0, name)
}

/// Whether such a signal says that the program with the name has started.
fn has_started(change: &Message) -> bool {
    change.decode_body::<(String, String, String)>().is_ok_and(|(_, _, new)| !new.is_empty())
}

fn send(event: Event) {
    EVENTS.get().expect("run makes it first").send(event).ok();
}

pub fn run() {
    let mut words = std::env::args_os().skip(1);
    let word = words.next().unwrap_or_default();
    if word == "--give-back" {
        return hotkey::give_back(Path::new(&words.next().unwrap_or_default()));
    }
    // These two are in the menu of Clept's desktop file, for desktops without a tray.
    let wants_settings = word == "settings";
    if wants_settings && icon::tell_running("Settings") {
        return;
    }
    if word == "quit" {
        icon::tell_running("Quit");
        return;
    }
    let (event, events) = channel();
    EVENTS.get_or_init(|| event);
    let hotkey = || DESKTOP.get().filter(|desktop| desktop.sets_hotkey).map(|_| settings().hotkey);
    let icon = match icon::start(Answers { wish: |wish| send(Event::Wish(wish)), ticked, hotkey }) {
        Ok(Some(icon)) => icon,
        // It already runs, and shows its list now.
        Ok(None) => return,
        Err(why) => return alert(&format!("Clept cannot reach the session bus (D-Bus), which it needs.\n\n{why}")),
    };
    let Some(first_run) = tray::start(programs::local_data()) else { return };
    let Some(connected) = connect(icon) else {
        return alert("This desktop lets no program see the clipboard. Clept needs X11, or Wayland with ext-data-control or wlr-data-control.");
    };
    DESKTOP.get_or_init(|| connected);
    if !tray::load() {
        return lock(&desktop().hotkeys).release();
    }
    let hotkey_works = tray::hotkey_works();
    if first_run && let Some(missing) = missing() {
        alert(missing);
    }
    if wants_settings {
        tray::show_settings();
    } else if hotkey_works && first_run {
        open_list(None);
    }
    for event in events {
        match event {
            Event::Hotkey if tray::records_hotkey() => {}
            Event::Hotkey | Event::Wish(Wish::Show) => open_list(Some(desktop().clipboard.programs().front.clone())),
            Event::Wish(Wish::Quit) => break,
            Event::Wish(wish) => obey(wish),
            Event::FromWindow(connection, message) => tray::answer(connection, message),
        }
    }
    // Some desktops keep the keys of a program that has ended.
    lock(&desktop().hotkeys).release();
}

/// None when there is no way to the clipboard.
fn connect(icon: Tray) -> Option<Desktop> {
    let on_press = || send(Event::Hotkey);
    let gnome = Gnome::start(on_press);
    let clipboard = match &gnome {
        Some(gnome) => x11::start(clipboard::copied, Some(gnome.programs.clone())),
        None => wayland::start(clipboard::copied).or_else(|| x11::start(clipboard::copied, None)),
    }?;
    let hotkeys = Hotkeys::new(on_press, gnome.clone(), tray::folder());
    let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());
    // On Wayland its X server knows neither the pointer nor the places of windows.
    let caret = if is_wayland { None } else { Caret::start() };
    Some(Desktop { clipboard, sets_hotkey: hotkeys.can_set(), hotkeys: hotkeys.into(), gnome, caret, icon })
}

/// What the user has to do before the hotkey opens the list.
fn missing() -> Option<&'static str> {
    let desktop = desktop();
    if !desktop.sets_hotkey {
        return Some(
            "This desktop lets no program choose a hotkey. In the desktop's own settings, let Super+V start the command \
             clept, which opens the list.",
        );
    }
    let has_extension = desktop.gnome.as_ref().is_none_or(|gnome| gnome.is_installed());
    (!has_extension).then_some(
        "On GNOME, Clept needs its extension for the hotkey and to paste. Turn on Clept in the Extensions app. If it is not in \
         the list yet, sign out and in again first.",
    )
}

// ---- the icon --------------------------------------------------------------------

fn ticked(wish: Wish) -> Option<bool> {
    match wish {
        Wish::Pause => Some(PAUSED.load(Relaxed)),
        Wish::SkipNext => Some(SKIP_NEXT.load(Relaxed)),
        Wish::SignIn => Some(programs::starts_at_sign_in()),
        _ => None,
    }
}

fn obey(wish: Wish) {
    match wish {
        Wish::Open => open_list(None),
        Wish::Settings => tray::show_settings(),
        Wish::Pause => _ = PAUSED.fetch_not(Relaxed),
        Wish::SkipNext => _ = SKIP_NEXT.fetch_not(Relaxed),
        Wish::ClearRecent => tray::clear_recent(),
        Wish::Clear => tray::clear(),
        Wish::SignIn => {
            if let Err(why) = programs::toggle_sign_in() {
                alert(&format!("Clept could not change whether it starts when you sign in.\n\n{why}"));
            }
        }
        Wish::Show | Wish::Quit => unreachable!("run does them itself"),
    }
    desktop().icon.changed();
}

/// `came_from` is the program the user types in, as far as the desktop says so. None when they came
/// another way: then nobody can say where they were, so a picked item is only put on the clipboard.
fn open_list(came_from: clipboard::Target) {
    let into = clipboard::came_from(came_from);
    let desktop = desktop();
    let at_cursor = tray::at_cursor();
    if let Some(gnome) = &desktop.gnome {
        gnome.place(at_cursor);
    }
    // On Wayland the window or GNOME's extension finds the place.
    tray::show(|_| Page::List { spot: desktop.caret.as_ref().and_then(|caret| caret.spot(at_cursor)), into });
}

// ---- for tray.rs -----------------------------------------------------------------

/// Brings a message from the window to this thread, which hands it to tray::answer().
pub fn pass_on(connection: u64, message: ToTray) {
    send(Event::FromWindow(connection, message));
}

/// False on desktops where only the user can set one, in the desktop's own settings.
pub fn sets_hotkey() -> bool {
    desktop().sets_hotkey
}

/// False when another program has it.
pub fn take_hotkey(hotkey: Hotkey) -> bool {
    let desktop = desktop();
    let taken = lock(&desktop.hotkeys).set(hotkey);
    desktop.icon.changed();
    // Where Clept cannot set one, or GNOME's extension is not there yet, no other program is to blame.
    // missing() tells the user about that.
    taken || !desktop.sets_hotkey || desktop.gnome.as_ref().is_some_and(|gnome| !gnome.is_installed())
}

/// The window hears every hotkey but Super+V where the desktop has a use for that itself, so that one is
/// taken while the user records a new one.
pub fn record_hotkey() {
    lock(&desktop().hotkeys).set(Hotkey::WIN_V);
}

/// Nothing to do: the list asks for the keyboard itself, or GNOME's extension gives it.
pub fn hand_over_keyboard(_: u32) {}

pub fn open_file(file: &Path) {
    let opened = Command::new("xdg-open").arg(file).spawn();
    match opened {
        // Somebody has to wait for it, or it stays in the list of processes when it has ended.
        Ok(mut opener) => _ = std::thread::spawn(move || opener.wait()),
        Err(why) => alert(&format!("Clept could not open {}.\n\n{why}", file.display())),
    }
}

/// Programs with a window the user can see. Here a program goes by the name of its desktop file, so
/// that name stands for the path that other systems have.
pub fn open_programs() -> BTreeSet<PathBuf> {
    desktop().clipboard.programs().open.iter().map(PathBuf::from).collect()
}

/// This is how the settings know a program.
pub fn file_name(program: &Path) -> String {
    program.to_string_lossy().into_owned()
}

pub fn program(program: &Path) -> Program {
    programs::program(&file_name(program))
}

/// Not every desktop has a keyring, and beside the history the key would protect nothing. So without one
/// the user decides whether to go on without files. None when they do not want to.
pub fn settings_for_keyring(settings: Settings) -> Option<Settings> {
    let missing = || clept::key::load().is_err_and(|why| why.kind() == ErrorKind::Unsupported);
    if settings.memory_only || !missing() {
        return Some(settings);
    }
    ask("Clept encrypts the history it saves, but found no keyring for the key. GNOME Keyring, KWallet and KeePassXC are such \
         keyrings.\n\n\
         Go on without one? Clept then forgets the history each time it ends. Once there is a keyring, you can change this in \
         the settings.")
    .then_some(Settings { memory_only: true, ..settings })
}
