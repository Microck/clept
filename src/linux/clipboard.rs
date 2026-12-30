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
    save(clip);
}

/// Puts clips on the clipboard, one after the other, and pastes them.
pub fn put_back(picked: Picked) {
    static PICKS: OnceLock<Sender<(Picked, Target)>> = OnceLock::new();
    let picks = PICKS.get_or_init(|| {
        let (pick, picks) = channel::<(Picked, Target)>();
        std::thread::spawn(move || {
            for (picked, target) in picks {
                restore(picked, put, |_, _| paste(&target));
            }
        });
        pick
    });
    // Now, as the user can open the list over another program while this one waits.
    let target = lock(&CAME_FROM).of(picked.into);
    picks.send((picked, target)).ok();
}

fn put(clip: &Clip, plain: bool) -> Result<(), &'static str> {
    let done = desktop().clipboard.put(for_linux(clip, plain));
    if done { Ok(()) } else { Err("Clept could not put this item on the clipboard.") }
}

/// See open_list().
pub type Target = Option<Option<String>>;

/// The program that the list last opened over. Its number goes to the window and comes back with a pick. It
/// changes with the program only, so a second hotkey in the same one changes nothing for a pick.
struct CameFrom {
    number: i32,
    target: Target,
}

static CAME_FROM: Mutex<CameFrom> = Mutex::new(CameFrom { number: 0, target: None });

impl CameFrom {
    fn set(&mut self, target: Target) -> i32 {
        if self.target != target {
            self.number = self.number.wrapping_add(1);
            self.target = target;
        }
        self.number
    }

    /// None when the list has opened over another program since. Then nothing is pasted.
    fn of(&self, number: i32) -> Target {
        if self.number == number { self.target.clone() } else { None }
    }
}

/// Gives the number that a pick from this list has.
pub fn came_from(target: Target) -> i32 {
    lock(&CAME_FROM).set(target)
}

/// Pastes into the program that the list opened over. Not when another one is in front, which would get the
/// item instead. Where the desktop does not say which one is in front, both are None.
fn paste(target: &Target) -> bool {
    let Some(came_from) = target else { return false };
    let desktop = desktop();
    if !within(FRONT, || desktop.clipboard.programs().active == *came_from) {
        return false;
    }
    let terminal = came_from.as_deref().is_some_and(programs::is_terminal);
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

#[test]
fn a_pick_knows_only_the_program_of_its_own_list() {
    let program = |name: &str| Some(Some(name.to_owned()));
    let mut came_from = CameFrom { number: 0, target: None };
    assert_eq!(came_from.of(0), None);
    let editor = came_from.set(program("editor"));
    // The hotkey again, over the same program or over the list itself.
    assert_eq!(came_from.set(program("editor")), editor);
    assert_eq!(came_from.of(editor), program("editor"));

    let browser = came_from.set(program("browser"));
    assert_eq!((came_from.of(editor), came_from.of(browser)), (None, program("browser")));
    // Back in the first program, but from another list.
    let again = came_from.set(program("editor"));
    assert_eq!((came_from.of(editor), came_from.of(again)), (None, program("editor")));

    // A desktop that does not say which program is in front is not the same as a list opened from the menu.
    let unknown = came_from.set(Some(None));
    assert_eq!(came_from.of(unknown), Some(None));
    let menu = came_from.set(None);
    assert_eq!((came_from.of(unknown), came_from.of(menu)), (None, None));

    let mut last = CameFrom { number: i32::MAX, target: None };
    assert_eq!(last.set(program("editor")), i32::MIN);
    assert_eq!(last.of(i32::MIN), program("editor"));
}
