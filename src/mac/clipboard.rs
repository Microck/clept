//! The clipboard's thread: saves what other programs copy, puts picked clips back and pastes them.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use block2::RcBlock;
use clept::palette::{Answer, Request, ask as ask_palette};
use clept::settings::Settings;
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
use crate::tray::{
    Picked, SKIP_NEXT, openings_if_closed, picker_process, restore, save, settings, unless_opened_since, update_list,
    wants_from, within,
};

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
/// How long the user may hold on to Return and the keys pressed with it, or leave a list open that came since.
const RELEASE: Duration = Duration::from_secs(1);
/// From when the list is gone and the keys are up until the program has the keyboard again.
const KEYBOARD: Duration = Duration::from_millis(30);
/// For a program to take a text from the input method.
const INSERT: Duration = Duration::from_secs(1);

enum Wish {
    PutBack(Picked),
    Look,
    /// Only to wake this thread, which finds Pause::Ending.
    Resume,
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

/// Whoever uses the pasteboard holds this, as Apple does not say that two threads may do so at once.
static SEEN: Mutex<Seen> = Mutex::new(Seen { count: 0, wanted: false });

struct Seen {
    /// How many changes macOS had counted at the last look.
    count: isize,
    /// Whether the look at that copy may go on.
    wanted: bool,
}

fn seen() -> MutexGuard<'static, Seen> {
    SEEN.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pause {
    Off,
    On,
    /// The user has ended it, but this thread is using the pasteboard and has yet to skip what is there. Until then
    /// copies stay out, and the menu says so.
    Ending,
}

/// Whoever wants SEEN too takes that first, or only tries to. The menu waits for this one, so nobody may read or
/// write the pasteboard while holding it. Counting is fine, as no other program has a part in that.
static PAUSE: Mutex<Pause> = Mutex::new(Pause::Off);

fn lock_pause() -> MutexGuard<'static, Pause> {
    PAUSE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn pause() -> Pause {
    *lock_pause()
}

/// For the menu, on the main thread. Pause ends with what is on the pasteboard now, not at the next look: the user
/// may have copied something else by then.
pub fn toggle_pause(pasteboard: impl FnOnce() -> Retained<NSPasteboard>) {
    let mut pause = lock_pause();
    *pause = if *pause != Pause::On {
        Pause::On
    // Never waits, as a program can take minutes to hand over what it promised.
    } else if let Ok(mut seen) = SEEN.try_lock() {
        *seen = Seen { count: pasteboard().changeCount(), wanted: false };
        Pause::Off
    } else {
        wish(Wish::Resume);
        Pause::Ending
    };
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
    // Before anything else, as the menu may already be there and use the pasteboard.
    let mut first = seen();
    let pasteboard = NSPasteboard::generalPasteboard();
    let clipboard = Clipboard { pasteboard, timer };
    // What was there before Clept is not new.
    clipboard.skip(&mut first);
    drop(first);
    let mut next = Instant::now() + EVERY;
    let mut burst = None;
    loop {
        let wish = clipboard.timer.poll(&wishes, next, burst.is_some());
        // Reading an image and saving it can take a whole interval. Count that time too.
        let start = Instant::now();
        // AppKit leaves objects behind that only this throws away.
        autoreleasepool(|_| {
            if clipboard.new_copy() {
                let (_, last) = burst.get_or_insert_with(|| (Activity::begin(ns_string!("Record clipboard changes")), start));
                *last = start;
                clipboard.look();
            } else if burst.as_ref().is_some_and(|(_, last)| start.duration_since(*last) >= Duration::from_secs(1)) {
                burst = None;
            }
            match wish {
                Some(Wish::PutBack(picked)) => restore(picked, |clip, plain| clipboard.put(clip, plain), paste),
                // The hotkey can arrive while a previous look is saving. Check what the
                // picker actually received, even when this look found nothing new.
                Some(Wish::Look) => update_list(),
                Some(Wish::Resume) | None => {}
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

/// The only test that uses PAUSE. It has a pasteboard of its own and leaves the one of the user alone.
#[test]
fn what_was_there_when_pause_ended_stays_out_and_the_next_copy_goes_in() {
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{AnyThread, Message, define_class, msg_send};
    use objc2_app_kit::{NSPasteboardItem, NSPasteboardItemDataProvider, NSPasteboardType};
    use objc2_foundation::NSArray;

    define_class!(
        /// Promises a text. When Clept asks for it, the user switches Pause on and off.
        #[unsafe(super(NSObject))]
        #[name = "CleptPauseDuringRead"]
        #[ivars = ()]
        struct PauseDuringRead;

        unsafe impl NSObjectProtocol for PauseDuringRead {}

        unsafe impl NSPasteboardItemDataProvider for PauseDuringRead {
            #[unsafe(method(pasteboard:item:provideDataForType:))]
            fn provide(&self, pasteboard: Option<&NSPasteboard>, item: &NSPasteboardItem, kind: &NSPasteboardType) {
                if let Some(pasteboard) = pasteboard {
                    toggle_pause(|| pasteboard.retain());
                    toggle_pause(|| pasteboard.retain());
                }
                item.setString_forType(ns_string!("read during Pause"), kind);
            }
        }
    );

    let kind = ns_string!("public.utf8-plain-text");
    let own = NSPasteboard::pasteboardWithUniqueName();
    let clipboard = Clipboard { pasteboard: own.clone(), timer: ClipboardTimer::new() };
    clipboard.skip(&mut seen());
    let fill = |text| assert!(own.setString_forType(&NSString::from_str(text), kind));
    let copy = |text| {
        own.clearContents();
        fill(text);
    };
    let toggle = || toggle_pause(|| own.clone());
    let look = || clipboard.settled(Settings::default)?.0.clip.map(|clip| clip.text);
    let saved = || if clipboard.new_copy() { look() } else { None };

    copy("before");
    assert_eq!(saved().as_deref(), Some("before"));

    // A copy during the last try to read an empty pasteboard is for the next look.
    own.clearContents();
    assert!(clipboard.new_copy());
    let tries = std::cell::Cell::new(0);
    let late = || {
        tries.set(tries.get() + 1);
        if tries.get() == RETRIES {
            copy("late");
        }
        Settings::default()
    };
    assert!(clipboard.settled(late).is_none());
    assert_eq!(saved().as_deref(), Some("late"));

    toggle();
    copy("paused");
    assert_eq!(saved(), None);
    copy("not even read");
    assert!(clipboard.new_copy());
    assert!(clipboard.settled(|| panic!("read during Pause")).is_none());
    copy("looked at late");
    toggle();
    assert_eq!(saved(), None);
    // The same text again is still a new copy.
    copy("looked at late");
    assert_eq!(saved().as_deref(), Some("looked at late"));

    // Its program had only emptied the pasteboard when Pause ended.
    toggle();
    let count = own.clearContents();
    toggle();
    fill("half written");
    assert_eq!(own.changeCount(), count);
    assert_eq!(saved(), None);

    toggle();
    copy("paused");
    toggle();
    copy("first after it");
    assert_eq!(saved().as_deref(), Some("first after it"));

    // Nobody can tell this one from a copy made during Pause.
    copy("just before");
    toggle();
    toggle();
    assert_eq!(saved(), None);

    // Pause comes and goes while a look waits.
    copy("being looked at");
    assert!(clipboard.new_copy());
    toggle();
    toggle();
    assert_eq!(look(), None);
    copy("being looked at");
    assert!(clipboard.new_copy());
    toggle();
    copy("paused");
    toggle();
    assert_eq!(look(), None);

    let promise: Retained<PauseDuringRead> =
        unsafe { msg_send![super(PauseDuringRead::alloc().set_ivars(())), init] };
    let item = NSPasteboardItem::new();
    assert!(item.setDataProvider_forTypes(ProtocolObject::from_ref(&*promise), &NSArray::from_slice(&[kind])));
    own.clearContents();
    assert!(own.writeObjects(&NSArray::from_retained_slice(&[ProtocolObject::from_retained(item)])));
    assert_eq!(saved(), None);
    // Or the promise was never asked for, and this showed nothing.
    assert!(!seen().wanted);
    assert_eq!(pause(), Pause::Off);

    // Pause ends while the pasteboard is in use.
    let in_use = seen();
    toggle();
    toggle();
    assert_eq!(pause(), Pause::Ending);
    drop(in_use);
    copy("before the count");
    assert!(!clipboard.new_copy());
    assert_eq!(pause(), Pause::Off);
    copy("after the count");
    assert_eq!(saved().as_deref(), Some("after the count"));

    // The user thinks better of it.
    let in_use = seen();
    toggle();
    toggle();
    toggle();
    drop(in_use);
    copy("paused again");
    assert_eq!(saved(), None);
    assert_eq!(pause(), Pause::On);
    toggle();

    copy("last");
    assert_eq!(saved().as_deref(), Some("last"));
    let _: () = unsafe { msg_send![&*own, releaseGlobally] };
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
    timer: ClipboardTimer,
}

struct Reading {
    clip: Option<Clip>,
    source: Option<Retained<NSString>>,
}

impl Clipboard {
    /// What is there now is not to be saved.
    fn skip(&self, seen: &mut Seen) {
        // Held for the count, or it could miss the last copy before a Resume that comes in between.
        let mut pause = lock_pause();
        *seen = Seen { count: self.pasteboard.changeCount(), wanted: false };
        if *pause == Pause::Ending {
            *pause = Pause::Off;
        }
    }

    fn new_copy(&self) -> bool {
        let mut seen = seen();
        if pause() == Pause::Ending {
            self.skip(&mut seen);
            return false;
        }
        let count = self.pasteboard.changeCount();
        let new = count != seen.count;
        *seen = Seen { count, wanted: new };
        new
    }

    /// Saves a new copy, unless the user wants it left out.
    fn look(&self) {
        let Some((Reading { clip, source }, mut sources, settings)) = self.settled(settings) else { return };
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
    }

    /// Reads a new copy only after the pasteboard and its privacy marks have settled. With it come the programs it
    /// can be from and the settings it was read with. None for what was there during Pause.
    fn settled(&self, settings: impl Fn() -> Settings) -> Option<(Reading, Vec<PathBuf>, Settings)> {
        // A delayed write can outlast the foreground lookback. Keep the same
        // candidates until the pasteboard changes hands.
        let mut sources = Self::in_front();
        // Marked as seen only when a try begins, or nobody would look at a copy that comes during the last one.
        let mut count = seen().count;
        for _ in 0..RETRIES {
            self.timer.settle();
            let mut seen = seen();
            if pause() != Pause::Off || !seen.wanted {
                return None;
            }
            seen.count = count;
            let settings = settings();
            let reading = self.read(settings.skip_private);
            // Pause can have come during the read, and may end with it.
            if pause() != Pause::Off {
                self.skip(&mut seen);
                return None;
            }
            count = self.pasteboard.changeCount();
            if count != seen.count {
                sources = Self::in_front();
                continue;
            }
            let Ok(reading) = reading else { continue };
            return Some((reading, sources, settings));
        }
        None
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

    /// Answers the whole first format of a text, for the input method. Nothing else of the clip is needed after this.
    fn put(&self, clip: Clip, plain: bool) -> Result<Option<Vec<u8>>, &'static str> {
        let mut seen = seen();
        let written = write(&self.pasteboard, &clip, plain);
        // It is already in the history.
        self.skip(&mut seen);
        if !written {
            return Err("Clept could not put this item on the clipboard.");
        }
        Ok(clip.formats.into_iter().next().filter(|_| clip.kind == Kind::Text).map(|(_, text)| text))
    }
}

/// Pastes into the program that the list was opened for. Not when another one is in front or the list was opened
/// for another one since, which would get the item instead, not while the list is open or on its way, and not
/// while a key is held that would make it another key press.
fn paste(text: Option<Vec<u8>>, into: i32) -> bool {
    let same = || CAME_FROM.load(Relaxed) == into;
    let is_front = || front().is_some_and(|front| front.processIdentifier() == into);
    // The settings are an ordinary window, and only the list lies over all others.
    let on_screen = || picker_process().is_some_and(|picker| is_open(|process, layer, bounds| {
        process as u32 == picker && layer != 0 && bounds.size.height >= f64::from(clept::settings::SIZE_MIN.1)
    }));
    let gone = || openings_if_closed().is_some() && !on_screen() && same() && is_front();
    if into == 0 || !within(FRONT, gone) {
        return false;
    }
    let mut pressed = None;
    // Every look begins anew, so that the program has the whole wait after the keys and the list, also when the user
    // opened that again and closed it. It never waits for the lock of the list: the looks before would be old then.
    let ready = || {
        if !released() {
            return false;
        }
        let Some(openings) = openings_if_closed() else { return false };
        // Before the wait, as macOS can take a while to answer.
        let trusted = unsafe { AXIsProcessTrusted() } != 0;
        std::thread::sleep(KEYBOARD);
        if !(same() && is_front()) {
            pressed = Some(false);
            return true;
        }
        // The user can have begun another shortcut meanwhile.
        if !released() {
            return false;
        }
        if trusted {
            pressed = unless_opened_since(openings, || same() && press_paste());
            return pressed.is_some();
        }
        true
    };
    if !within(RELEASE, ready) {
        return false;
    }
    if let Some(pressed) = pressed {
        return pressed;
    }
    // The input method only knows the name of a program, which two processes can share. So this looks at the process
    // before each try. No lock may be held here, as it all waits for the main thread.
    let ready = || openings_if_closed().is_some() && is_front();
    if insert(text, into, same, ready) {
        return true;
    }
    // The user has gone on, and a question would only be in the way.
    if !(same() && ready()) {
        return false;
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
    let state = CGEventSourceStateID::CombinedSessionState;
    // macOS takes the flags of a posted key for what is held from then on. So V goes up with those from before, or
    // Cmd would stay held and `released` would not let the next item through.
    let before = CGEventSource::flags_state(state);
    let source = CGEventSource::new(state);
    // The keyboard layout can change between the two.
    let key = PASTE_KEY.load(Relaxed);
    let event = |down, held| {
        let event = CGEvent::new_keyboard_event(source.as_deref(), key, down);
        CGEvent::set_flags(event.as_deref(), held);
        event
    };
    // Both are there before V goes down, or it could stay down.
    let (Some(down), Some(up)) = (event(true, CGEventFlags::MaskCommand), event(false, before)) else { return false };
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&down));
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&up));
    true
}

/// Has the input method type the text, for which it needs no permission. Only a single line: a terminal
/// would run each one, and code editors would change how they are indented. It ends once `same` says no, and tries
/// only while `ready` says yes.
fn insert(text: Option<Vec<u8>>, into: i32, same: impl Fn() -> bool, ready: impl Fn() -> bool) -> bool {
    let (Some(program), Some(text)) = (identifier(into), text) else { return false };
    let text = String::from_utf8_lossy_owned(text);
    // In the middle of a Japanese or Chinese word it would take the place of that word, and nobody can say
    // whether there is one.
    if text.contains(char::is_control) || !from_main(|_| palette::keys_type_at_once()) {
        return false;
    }
    let request = Request::Insert { program, text };
    // It refuses while macOS still has it at work for the list. After an error the text may be there, so only
    // a refusal is a reason to ask again.
    let mut inserted = false;
    within(FRONT, || {
        !same() || ready() && match ask_palette(&request, INSERT) {
            Ok(Answer::No) => false,
            answer => {
                inserted = answer.is_ok();
                true
            }
        }
    });
    inserted
}
