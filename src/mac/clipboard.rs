//! The clipboard's thread: saves what other programs copy, puts picked clips back and pastes them.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use block2::RcBlock;
use clept::palette::{Answer, Request, ask as ask_palette};
use clept::store::{Clip, Kind};
use dispatch2::{
    DispatchObject, DispatchRetained, DispatchSemaphore, DispatchSource, DispatchTime,
    _dispatch_source_type_timer, dispatch_source_timer_flags_t,
};
use objc2::rc::{Retained, autoreleasepool};
use objc2_app_kit::{NSPasteboard, NSWorkspace};
use objc2_core_graphics::*;
use objc2_foundation::{NSString, NSURL, ns_string};

use super::formats::{is_private, read, types, write};
use super::hotkey::PASTE_KEY;
use super::{Activity, CAME_FROM, from_main, front, identifier, is_open, on_main, palette, path_of, question};
use crate::tray::{PAUSED, Picked, SKIP_NEXT, restore, save, settings, update_list, wants_from, within};

/// macOS tells nobody about a copy. It only counts them, so this thread compares the number this often.
const EVERY: Duration = Duration::from_millis(150);
/// Keep the previous program in the privacy check even when a copy takes time to read.
const RECENT: Duration = Duration::from_millis(500);
/// While the user is making a series of copies, check again sooner.
const ACTIVE: Duration = Duration::from_millis(60);
/// How long after a copy it is read. Programs empty the pasteboard first and then put one type after the
/// other on it, and some are marked as private last.
const SETTLE: Duration = Duration::from_millis(30);
/// While the program still writes. Over half a second in all.
const RETRIES: u32 = 20;
/// How long the list may take to be gone.
const FRONT: Duration = Duration::from_millis(500);
/// How long the user may hold on to Return and the keys pressed with it.
const RELEASE: Duration = Duration::from_secs(1);
/// From when the list is gone until the program has the keyboard again.
const KEYBOARD: Duration = Duration::from_millis(30);
/// For a program to take a text from the input method.
const INSERT: Duration = Duration::from_secs(1);

enum Wish {
    PutBack(Picked),
    Look,
}

static WISHES: OnceLock<Inbox> = OnceLock::new();

struct Inbox {
    sender: Sender<Wish>,
    ready: DispatchRetained<DispatchSemaphore>,
}

impl Inbox {
    fn post(&self, wish: Wish) {
        self.sender.send(wish).ok();
        self.ready.signal();
    }
}

/// The user may switch programs between a copy and the next poll.
static IN_FRONT: Mutex<InFront> = Mutex::new(InFront { now: None, before: None });

struct InFront {
    now: Option<PathBuf>,
    /// And until when.
    before: Option<(PathBuf, Instant)>,
}

/// Asks this thread to put clips on the clipboard, one after the other, and to paste them.
pub fn put_back(picked: Picked) {
    wish(Wish::PutBack(picked));
}

/// Asks it to look for a new copy now, and to send that to the list.
pub fn look() {
    wish(Wish::Look);
}

fn wish(wish: Wish) {
    if let Some(wishes) = WISHES.get() {
        wishes.post(wish);
    }
}

/// The main thread hears when another program comes to the front.
pub fn front_changed() {
    let mut in_front = IN_FRONT.lock().unwrap_or_else(PoisonError::into_inner);
    let now = front().and_then(|program| path_of(&program));
    in_front.before = std::mem::replace(&mut in_front.now, now).map(|before| (before, Instant::now()));
}

pub fn run() {
    let (sender, wishes) = channel();
    let timer = ClipboardTimer::new();
    WISHES.get_or_init(|| Inbox { sender, ready: timer.ready.clone() });
    let pasteboard = NSPasteboard::generalPasteboard();
    // What was there before Clept is not new.
    let seen = Cell::new(pasteboard.changeCount());
    let clipboard = Clipboard { pasteboard, seen, timer };
    let mut next = Instant::now() + EVERY;
    let mut burst = None;
    loop {
        let wish = clipboard.timer.poll(&wishes, next, burst.is_some());
        // Reading an image and saving it can take a whole interval. Count that time too.
        let start = Instant::now();
        // AppKit leaves objects behind that only this throws away.
        autoreleasepool(|_| {
            let generation = clipboard.pasteboard.changeCount();
            if generation != clipboard.seen.get() {
                let (_, last) = burst.get_or_insert_with(|| (Activity::begin(ns_string!("Record clipboard changes")), start));
                *last = start;
                clipboard.look(generation);
            } else if burst.as_ref().is_some_and(|(_, last)| start.duration_since(*last) >= Duration::from_secs(1)) {
                burst = None;
            }
            match wish {
                Some(Wish::PutBack(picked)) => restore(picked, |clip, plain| clipboard.put(clip, plain), |clip, _| paste(clip)),
                // The hotkey can arrive while a previous look is saving. Check what the
                // picker actually received, even when this look found nothing new.
                Some(Wish::Look) => update_list(),
                None => {}
            }
        });
        next = start + if burst.is_some() { ACTIVE } else { EVERY };
    }
}

#[test]
fn a_request_during_the_privacy_wait_stays_queued_and_cannot_end_it() {
    let timer = ClipboardTimer::new();
    let (sender, wishes) = channel();
    let inbox = Inbox { sender, ready: timer.ready.clone() };
    inbox.post(Wish::Look);
    let start = Instant::now();
    timer.settle();
    assert!(start.elapsed() >= SETTLE);
    assert!(matches!(timer.poll(&wishes, Instant::now(), false), Some(Wish::Look)));
    assert!(timer.poll(&wishes, Instant::now(), false).is_none());
}

/// macOS can defer a background sleep by over 150 ms. Use one deadline for
/// each poll or privacy wait. A request can wake the thread during either.
struct ClipboardTimer {
    timer: DispatchRetained<DispatchSource>,
    ready: DispatchRetained<DispatchSemaphore>,
}

impl ClipboardTimer {
    fn new() -> Self {
        let ready = DispatchSemaphore::new(0);
        let signal = ready.clone();
        let fire = RcBlock::new(move || { signal.signal(); });
        let strict = dispatch_source_timer_flags_t::DISPATCH_TIMER_STRICT.0;
        // Dispatch copies the block, which owns only a thread-safe semaphore.
        let timer = unsafe {
            let timer = DispatchSource::new((&raw const _dispatch_source_type_timer).cast_mut(), 0, strict as usize, None);
            timer.set_event_handler_with_block(RcBlock::as_ptr(&fire));
            timer
        };
        timer.activate();
        Self { timer, ready }
    }

    fn wait(&self, left: Duration, leeway_ns: u64) {
        self.timer.set_timer(left.try_into().unwrap(), DispatchTime::FOREVER.0, leeway_ns);
        self.ready.wait(DispatchTime::FOREVER);
    }

    fn poll(&self, wishes: &Receiver<Wish>, next: Instant, active: bool) -> Option<Wish> {
        // Check the queue first. A privacy wait may have consumed the wakeup.
        loop {
            if let Ok(wish) = wishes.try_recv() {
                return Some(wish);
            }
            // While idle, let macOS group this wakeup with other work for up to 50 ms.
            self.wait(next.checked_duration_since(Instant::now())?, if active { 0 } else { 50_000_000 });
        }
    }

    fn settle(&self) {
        let deadline = Instant::now() + SETTLE;
        // Dispatch can fire early. Never shorten the time allowed for a private mark.
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            self.wait(left, 0);
        }
    }
}

struct Clipboard {
    pasteboard: Retained<NSPasteboard>,
    /// How many changes macOS had counted at the last look.
    seen: Cell<isize>,
    timer: ClipboardTimer,
}

struct Reading {
    clip: Option<Clip>,
    source: Option<Retained<NSString>>,
}

impl Clipboard {
    /// Saves a new copy only after the pasteboard and its privacy marks have settled.
    fn look(&self, mut generation: isize) {
        // A delayed write can outlast the foreground lookback. Keep the same
        // candidates until the pasteboard changes hands.
        let mut sources = Self::in_front();
        for _ in 0..RETRIES {
            self.seen.set(generation);
            self.timer.settle();
            if PAUSED.load(Relaxed) {
                return;
            }
            let settings = settings();
            let reading = self.read(settings.skip_private);
            generation = self.pasteboard.changeCount();
            if generation != self.seen.get() {
                sources = Self::in_front();
                continue;
            }
            let Ok(Reading { clip, source }) = reading else { continue };
            if let Some(id) = source {
                // A relay can name an ignored app even when Launch Services cannot find it.
                if settings.ignore_programs && settings.chose(&id.to_string()) {
                    return;
                }
                if let Some(bundle) = NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&id)
                    && let Some(path) = bundle.path()
                {
                    sources.clear();
                    sources.push(path.to_string().into());
                }
            }
            if !wants_from(sources) {
                return;
            }
            let Some(clip) = clip else { return };
            if SKIP_NEXT.swap(false, Relaxed) {
                return;
            }
            save(clip);
            return;
        }
    }

    fn read(&self, skip_private: bool) -> Result<Reading, ()> {
        const SOURCE: &str = "org.nspasteboard.source";
        let before = types(&self.pasteboard);
        if before.is_empty() {
            return Err(());
        }
        let clip = if skip_private && is_private(&before) { None } else { read(&self.pasteboard, &before) };
        // A privacy mark or the source can arrive after the text without another count.
        let after = types(&self.pasteboard);
        if after.is_empty() {
            return Err(());
        }
        let source = if after.iter().any(|name| name == SOURCE) {
            Some(self.pasteboard.stringForType(ns_string!(SOURCE)).ok_or(())?)
        } else {
            None
        };
        let clip = clip.filter(|_| !(skip_private && is_private(&after)));
        Ok(Reading { clip, source })
    }

    fn in_front() -> Vec<PathBuf> {
        let in_front = IN_FRONT.lock().unwrap_or_else(PoisonError::into_inner);
        let before = in_front.before.iter().filter(|(_, until)| until.elapsed() < RECENT).map(|(path, _)| path);
        in_front.now.iter().chain(before).cloned().collect()
    }

    fn put(&self, clip: &Clip, plain: bool) -> Result<(), &'static str> {
        let written = write(&self.pasteboard, clip, plain);
        // It is already in the history.
        self.seen.set(self.pasteboard.changeCount());
        if written { Ok(()) } else { Err("Clept could not put this item on the clipboard.") }
    }
}

/// Pastes into the program the user came from. Not when another one is in front, which would get the item
/// instead, and not while a key is held that would make it another key press.
fn paste(clip: &Clip) -> bool {
    let came_from = CAME_FROM.load(Relaxed);
    let in_front = || {
        // The settings are an ordinary window, and only the list lies over all others.
        let list_open = || crate::tray::picker_process().is_some_and(|picker| is_open(|process, layer, bounds| {
            process as u32 == picker && layer != 0 && bounds.size.height >= f64::from(clept::settings::SIZE_MIN.1)
        }));
        front().is_some_and(|front| front.processIdentifier() == came_from) && !list_open()
    };
    if came_from == 0 || !(within(FRONT, in_front) && within(RELEASE, released) && in_front()) {
        return false;
    }
    std::thread::sleep(KEYBOARD);
    if unsafe { AXIsProcessTrusted() } != 0 {
        return press_paste();
    }
    if insert(clip, came_from) {
        return true;
    }
    static ASKED: AtomicBool = AtomicBool::new(false);
    // Once is enough, as the item is on the clipboard.
    if !ASKED.swap(true, Relaxed) {
        // This thread goes on, or it would miss what the user copies meanwhile.
        on_main(|_| {
            let page = ns_string!("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility");
            if question(PERMISSION, &["Open System Settings", "Not Now"]) {
                NSURL::URLWithString(page).map(|page| NSWorkspace::sharedWorkspace().openURL(&page));
            }
        });
    }
    false
}

/// macOS has a question of its own, but it does not say what the permission is for. No name for the list, as
/// macOS 27 has renamed it.
const PERMISSION: &str = "Press ⌘V to paste this\n\n\
    macOS lets Clept paste only a single line of text by itself. To have it paste everything, turn on Clept in the \
    list in System Settings.";

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    /// Whether the user lets Clept press keys in other programs, which macOS calls Accessibility. The first
    /// call also puts Clept in the list in System Settings.
    fn AXIsProcessTrusted() -> u8;
}

fn released() -> bool {
    /// Return, and Enter on the number pad.
    const RETURN: [u16; 2] = [36, 76];
    let state = CGEventSourceStateID::CombinedSessionState;
    let held = CGEventFlags::MaskCommand | CGEventFlags::MaskShift | CGEventFlags::MaskAlternate | CGEventFlags::MaskControl;
    !CGEventSource::flags_state(state).intersects(held) && !RETURN.iter().any(|&key| CGEventSource::key_state(state, key))
}

/// Cmd+V.
fn press_paste() -> bool {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState);
    [true, false].into_iter().all(|down| {
        let press = CGEvent::new_keyboard_event(source.as_deref(), PASTE_KEY.load(Relaxed), down);
        CGEvent::set_flags(press.as_deref(), CGEventFlags::MaskCommand);
        CGEvent::post(CGEventTapLocation::HIDEventTap, press.as_deref());
        press.is_some()
    })
}

/// Has the input method type the text, for which it needs no permission. Only a single line: a terminal
/// would run each one, and code editors would change how they are indented.
fn insert(clip: &Clip, into: i32) -> bool {
    let Some(program) = identifier(into).filter(|_| clip.kind == Kind::Text) else { return false };
    let text = String::from_utf8_lossy(&clip.formats[0].1);
    // In the middle of a Japanese or Chinese word it would take the place of that word, and nobody can say
    // whether there is one.
    if text.contains(char::is_control) || !from_main(|_| palette::keys_type_at_once()) {
        return false;
    }
    let request = Request::Insert { program, text: text.into_owned() };
    // It refuses while macOS still has it at work for the list. After an error the text may be there, so only
    // a refusal is a reason to ask again.
    let mut inserted = false;
    within(FRONT, || match ask_palette(&request, INSERT) {
        Ok(Answer::No) => false,
        answer => {
            inserted = answer.is_ok();
            true
        }
    });
    inserted
}
