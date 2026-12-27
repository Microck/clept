//! The clipboard's thread, whichever way the desktop offers: wayland.rs or x11.rs. It hears every copy,
//! puts picked clips back, knows which program is in front, and presses the keys that paste. Another
//! thread here tells it what to put back, as it cannot wait for itself.

use std::collections::BTreeSet;
use std::io::Read;
use std::os::fd::{AsFd, OwnedFd};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use clept::store::Clip;
use rune_dbus::{PollSource, WakeSender, poll_until};

use super::formats::{Offer, for_linux};
use super::{desktop, programs};
use crate::tray::{ITEM_MAX, PAUSED, Picked, SKIP_NEXT, restore, save, settings, wants_from, within};

/// How long after a copy to look at it. Some programs offer it again right away with more types, and
/// this turns the two into one.
pub const SETTLE: Duration = Duration::from_millis(30);
/// A program that has not sent anything for so long will not.
pub const SILENCE: Duration = Duration::from_secs(2);

/// How long the program the user came from may take to have the keyboard again.
const FRONT: Duration = Duration::from_millis(500);

/// Evdev's numbers of the keys, which are the same on every keyboard.
pub const KEY_LEFTCTRL: u32 = 29;
pub const KEY_LEFTSHIFT: u32 = 42;
const KEY_V: u32 = 47;

/// Ctrl+V, or Ctrl+Shift+V for a terminal: each key in its turn, and whether it goes down.
pub fn paste_keys(terminal: bool) -> Vec<(u32, bool)> {
    let mut held = vec![KEY_LEFTCTRL];
    held.extend(terminal.then_some(KEY_LEFTSHIFT));
    let down = held.iter().chain(&[KEY_V]).map(|&key| (key, true));
    let up = [KEY_V].iter().chain(held.iter().rev()).map(|&key| (key, false));
    down.chain(up).collect()
}

/// Types with their bytes, which several types may share.
pub type Types = Vec<(String, Arc<Vec<u8>>)>;

pub enum Command {
    Put(Types, Sender<bool>),
    /// Ctrl+V, or Ctrl+Shift+V for a terminal.
    Paste { terminal: bool, done: Sender<bool> },
}

/// What the thread knows of the other programs, by the names their desktop files have.
#[derive(Default)]
pub struct Programs {
    /// The last one that had the keyboard.
    pub front: Option<String>,
    /// The one that has it now. None while Clept's own window has it, or nobody.
    pub active: Option<String>,
    pub open: BTreeSet<String>,
}

impl Programs {
    /// The windows have changed. One without a name, or one of Clept's own, counts for nothing.
    pub fn see(&mut self, active: Option<String>, open: impl IntoIterator<Item = String>) {
        let counts = |name: &String| !name.is_empty() && !is_clept(name);
        self.active = active.filter(counts);
        if self.active.is_some() {
            self.front.clone_from(&self.active);
        }
        self.open = open.into_iter().filter(counts).collect();
    }
}

/// The tray's end of the thread.
pub struct Clipboard {
    commands: WakeSender<Command>,
    programs: Arc<Mutex<Programs>>,
}

/// Hears a copy, and the program it probably came from: the clipboard itself does not say.
pub type OnCopy = fn(&mut Offer, Option<String>);

impl Clipboard {
    pub fn new(commands: WakeSender<Command>, programs: Arc<Mutex<Programs>>) -> Clipboard {
        Clipboard { commands, programs }
    }

    pub fn put(&self, types: Types) -> bool {
        self.ask(|done| Command::Put(types, done))
    }

    pub fn paste(&self, terminal: bool) -> bool {
        self.ask(|done| Command::Paste { terminal, done })
    }

    fn ask(&self, command: impl FnOnce(Sender<bool>) -> Command) -> bool {
        let (done, answer) = channel();
        // Fails only when the thread is gone, and then so is the desktop.
        self.commands.send(command(done)).is_ok() && answer.recv().unwrap_or(false)
    }

    pub fn programs(&self) -> MutexGuard<'_, Programs> {
        lock(&self.programs)
    }
}

/// Saves what another program copied. Runs on the clipboard's thread.
pub fn copied(offer: &mut Offer, from: Option<String>) {
    // What put() offers is already in the history.
    if PAUSED.load(Relaxed) || offer.is_own() || !wants_from(from.map(PathBuf::from)) {
        return;
    }
    if settings().skip_private && offer.is_private() {
        return;
    }
    let Some(clip) = offer.clip() else {
        return;
    };
    if SKIP_NEXT.swap(false, Relaxed) {
        // Its tick in the menu goes.
        return desktop().icon.changed();
    }
    clept::stamp(if clip.kind == clept::store::Kind::Image { "image" } else { "copy" });
    save(&clip);
}

/// Puts clips on the clipboard, one after the other, and pastes them.
pub fn put_back(picked: Picked) {
    static PICKS: OnceLock<Sender<Picked>> = OnceLock::new();
    let picks = PICKS.get_or_init(|| {
        let (pick, picks) = channel();
        std::thread::spawn(move || picks.into_iter().for_each(|picked| restore(picked, put, |_| paste())));
        pick
    });
    picks.send(picked).ok();
}

fn put(clip: &Clip, plain: bool) -> Result<(), &'static str> {
    let done = desktop().clipboard.put(for_linux(clip, plain));
    if done { Ok(()) } else { Err("Clept could not put this item on the clipboard.") }
}

/// See open_list().
static CAME_FROM: Mutex<Option<Option<String>>> = Mutex::new(None);

pub fn came_from(program: Option<Option<String>>) {
    *lock(&CAME_FROM) = program;
}

/// Pastes into the program the user came from. Not when another one is in front, which would get the item
/// instead. Where the desktop does not say which one is in front, both are None.
fn paste() -> bool {
    let Some(came_from) = lock(&CAME_FROM).clone() else { return false };
    let desktop = desktop();
    if !within(FRONT, || desktop.clipboard.programs().active == came_from) {
        return false;
    }
    let terminal = came_from.is_some_and(|program| programs::is_terminal(&program));
    desktop.gnome.as_ref().map_or_else(|| desktop.clipboard.paste(terminal), |gnome| gnome.paste(terminal))
}

/// Whether a window is Clept's own, which is never where a copy comes from or a paste goes to.
pub fn is_clept(program: &str) -> bool {
    program.starts_with(super::ID)
}

/// A panic ends the program (Cargo.toml), so nobody ever finds a lock poisoned.
pub fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// All that a program writes into the pipe, unless it stops in the middle or sends too much.
pub fn read_all(pipe: OwnedFd) -> Option<Vec<u8>> {
    let mut pipe = std::io::PipeReader::from(pipe);
    let (mut bytes, mut part) = (Vec::new(), vec![0; 64 * 1024]);
    loop {
        if !poll_until(&mut [PollSource::read(pipe.as_fd())], Some(Instant::now() + SILENCE)).ok()? {
            return None;
        }
        match pipe.read(&mut part).ok()? {
            0 => return Some(bytes),
            count => bytes.extend_from_slice(&part[..count]),
        }
        if bytes.len() > ITEM_MAX {
            return None;
        }
    }
}
