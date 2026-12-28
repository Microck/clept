//! Clept on macOS: the menu bar icon, the hotkey and questions to the user. What it shares with other
//! systems is in src/tray.rs, which calls the public functions here.
//!
//! The main thread is the tray's thread. AppKit and the keyboard layouts work on no other.

pub mod caret;
pub mod clipboard;
mod formats;
mod hotkey;
mod palette;

use std::cell::{Cell, OnceCell};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};

use block2::RcBlock;
use clept::palette::CLEPT;
use clept::picker::{ToTray, WindowEvent};
use clept::settings::{Hotkey, HotkeyKey, Program};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFRunLoop, CFString, CFType, CGRect, kCFRunLoopCommonModes};
use objc2_core_graphics::*;
use objc2_foundation::*;
use objc2_service_management::{SMAppService, SMAppServiceStatus};

use crate::tray::{self, PAUSED, SKIP_NEXT, settings};

/// A second `clept` asks the running one for the window with this notification.
const SHOW: &str = "dev.micr.clept.show";

/// The process of the program that was in front when the user pressed the hotkey, or 0.
static CAME_FROM: AtomicI32 = AtomicI32::new(0);
static TO_TRAY: OnceLock<Sender<ToTray>> = OnceLock::new();

/// What the user calls it.
pub const COMPUTER: &str = "Mac";
// Aggregate allocation sizes and timestamps in one unranked disposable run.
pub mod census {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    struct Count;
    #[global_allocator]
    static ALLOCATOR: Count = Count;
    static SIZES: [AtomicUsize; 33] = [const { AtomicUsize::new(0) }; 33];

    fn bucket(size: usize) -> &'static AtomicUsize {
        &SIZES[size.ilog2().min(32) as usize]
    }

    unsafe impl GlobalAlloc for Count {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let at = unsafe { System.alloc(layout) };
            if !at.is_null() { bucket(layout.size()).fetch_add(layout.size(), Relaxed); }
            at
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let at = unsafe { System.alloc_zeroed(layout) };
            if !at.is_null() { bucket(layout.size()).fetch_add(layout.size(), Relaxed); }
            at
        }
        unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
            bucket(layout.size()).fetch_sub(layout.size(), Relaxed);
            unsafe { System.dealloc(at, layout) }
        }
        unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            let p = unsafe { System.realloc(at, layout, size) };
            if !p.is_null() {
                bucket(layout.size()).fetch_sub(layout.size(), Relaxed);
                bucket(size).fetch_add(size, Relaxed);
            }
            p
        }
    }

    pub fn sample(stage: &str) {
        let pid = std::process::id();
        let mut usage: libc::rusage_info_v0 = unsafe { std::mem::zeroed() };
        let mut stats: libc::malloc_statistics_t = unsafe { std::mem::zeroed() };
        let mut faults: libc::rusage = unsafe { std::mem::zeroed() };
        let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros();
        let bins = std::array::from_fn::<_,33,_>(|i| SIZES[i].load(Relaxed));
        let total: usize = bins.iter().sum();
        unsafe {
            let status = libc::proc_pid_rusage(pid as i32, libc::RUSAGE_INFO_V0, (&raw mut usage).cast());
            libc::malloc_zone_statistics(std::ptr::null_mut(), &mut stats);
            libc::getrusage(libc::RUSAGE_SELF, &mut faults);
            eprintln!("census {pid} {ts} {stage} {status} {} {} {} {} {} {} {} {} {total} {bins:?}", usage.ri_phys_footprint,
                stats.size_in_use, stats.size_allocated, usage.ri_pageins, faults.ru_minflt, faults.ru_majflt,
                usage.ri_user_time, usage.ri_system_time);
        }
    }
}


// ---- the main thread -------------------------------------------------------------

/// Does something on the main thread soon, also while a menu or a question is open there.
pub fn on_main(work: impl FnOnce(MainThreadMarker) + Send + 'static) {
    let work = Cell::new(Some(work));
    let block = RcBlock::new(move || {
        let main = MainThreadMarker::new().expect("its run loop calls this");
        work.take().into_iter().for_each(|work| work(main));
    });
    let main = CFRunLoop::main().expect("every program has one");
    unsafe { main.perform_block(kCFRunLoopCommonModes.map(|modes| modes.as_ref()), Some(&block)) };
    main.wake_up();
}

/// The same, and waits for the answer.
fn from_main<T: Send + 'static>(work: impl FnOnce(MainThreadMarker) -> T + Send + 'static) -> T {
    if let Some(main) = MainThreadMarker::new() {
        return work(main);
    }
    let (say, answer) = channel();
    on_main(move |main| _ = say.send(work(main)));
    answer.recv().expect("the main thread only stops with the program")
}

/// Answers whether the user chose the first button. The text before an empty line is the title. No lock
/// may be held, as the main thread may be waiting for it.
fn question(text: &str, buttons: &'static [&'static str]) -> bool {
    let (title, rest) = text.split_once("\n\n").unwrap_or((text, ""));
    let (title, rest) = (title.to_owned(), rest.to_owned());
    from_main(move |main| {
        let alert = NSAlert::new(main);
        alert.setMessageText(&NSString::from_str(&title));
        alert.setInformativeText(&NSString::from_str(&rest));
        for button in buttons {
            alert.addButtonWithTitle(&NSString::from_str(button));
        }
        // macOS puts a program without a Dock icon in front only when it likes to. Like this the question gets
        // the keys without that, and the program in front gets them back afterwards.
        alert.window().setStyleMask(alert.window().styleMask() | NSWindowStyleMask::NonactivatingPanel);
        alert.runModal() == NSAlertFirstButtonReturn
    })
}

pub fn alert(text: &str) {
    question(text, &["OK"]);
}

/// Asks whether to delete something.
pub fn ask(text: &str) -> bool {
    // The first button is the one that Return presses.
    !question(text, &["Cancel", "Delete"])
}

pub fn run(start: impl FnOnce(), prepare: Prepare) {
    let main = MainThreadMarker::new().expect("main calls this");
    let mut arguments = std::env::args().skip(1);
    if arguments.next().as_deref() == Some(palette::ARGUMENT) {
        let done = arguments.next().is_some_and(|what| palette::work(&what));
        std::process::exit(if done { 0 } else { 1 });
    }
    // Held until the process ends.
    let lock = std::fs::File::create(std::env::temp_dir().join("dev.micr.clept.lock"));
    if lock.as_ref().is_ok_and(|lock| lock.try_lock().is_err()) {
        return show_running();
    }
    let tray = Tray::new(main, prepare);
    // Rune installs its own application delegate. Observe launch to set up the menu.
    let center = NSNotificationCenter::defaultCenter();
    unsafe {
        center.addObserver_selector_name_object(
            &tray, sel!(started:), Some(NSApplicationDidFinishLaunchingNotification), None,
        );
    }
    start();
    unsafe { center.removeObserver(&tray) };
}

pub fn connect(post: impl Fn(WindowEvent) + Send + 'static) {
    TO_TRAY.set(tray::connect(post)).unwrap();
}

pub fn tell(message: ToTray) {
    // A standalone view can request previews without a running tray.
    if let Some(tray) = TO_TRAY.get() {
        tray.send(message).ok();
    }
}

pub fn quit() {
    tray::finish();
    palette::turn(false);
}

fn show_running() {
    let center = NSDistributedNotificationCenter::defaultCenter();
    // At once, as this process ends right after.
    unsafe {
        center.postNotificationName_object_userInfo_deliverImmediately(&NSString::from_str(SHOW), None, None, true);
    }
}

// ---- for tray.rs -----------------------------------------------------------------

/// Keep App Nap from deferring a shortcut or the reads in a burst of copies.
/// The Mac can still sleep, and the token ends when the user stops.
struct Activity(Retained<ProtocolObject<dyn NSObjectProtocol>>);

impl Activity {
    fn begin(reason: &NSString) -> Activity {
        let options = NSActivityOptions::UserInitiatedAllowingIdleSystemSleep;
        Activity(NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, reason))
    }
}

impl Drop for Activity {
    fn drop(&mut self) {
        // This is the token returned by beginActivity, and each token ends once.
        unsafe { NSProcessInfo::processInfo().endActivity(&self.0) };
    }
}

/// A menu bar app stays at utility priority even while its nonactivating panel
/// has the keyboard. Give the main thread interactive priority only for the list.
pub struct Interaction {
    _active: Activity,
    previous: Option<(libc::qos_class_t, i32)>,
}

impl Interaction {
    pub fn begin() -> Interaction {
        use libc::qos_class_t::*;
        let mut class = QOS_CLASS_UNSPECIFIED;
        let mut priority = 0;
        // Never change a priority that cannot be restored when the panel closes.
        let raised = unsafe {
            libc::pthread_get_qos_class_np(libc::pthread_self(), &mut class, &mut priority) == 0
                && !matches!(class, QOS_CLASS_UNSPECIFIED | QOS_CLASS_USER_INTERACTIVE)
                && libc::pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) == 0
        };
        Interaction {
            _active: Activity::begin(ns_string!("Browse clipboard history")),
            previous: raised.then_some((class, priority)),
        }
    }
}

impl Drop for Interaction {
    fn drop(&mut self) {
        if let Some((class, priority)) = self.previous {
            unsafe { libc::pthread_set_qos_class_self_np(class, priority) };
        }
    }
}

/// Opens the list for the program in front, also from the menu: a click up there leaves it in front.
pub fn open_list() {
    census::sample("shortcut");
    let _opening = Activity::begin(ns_string!("Open clipboard history"));
    census::sample("activity");
    let front = front().filter(|front| !is_clept(front));
    CAME_FROM.store(front.map_or(0, |front| front.processIdentifier()), Relaxed);
    let caret = tray::at_cursor().then(caret::ask);
    census::sample("caret");
    tray::show_list(|_| Some(caret.map_or_else(caret::pointer, caret::Asked::spot)));
    census::sample("sent");
    // After the list, as nothing may delay that.
    clipboard::look();
}

/// Brings a message from the window to this thread.
pub fn pass_on(message: ToTray) {
    on_main(move |_| {
        let before = tray::at_cursor();
        tray::answer(message);
        let after = tray::at_cursor();
        if before != after {
            if after { palette::enable() } else { palette::turn(false) }
        }
    });
}

/// False when another program has it.
pub fn take_hotkey(hotkey: Hotkey) -> bool {
    hotkey::set(hotkey)
}

/// The window hears every key itself once nobody has taken it.
pub fn record_hotkey() {
    hotkey::release();
}

pub fn open_file(file: &Path) {
    NSWorkspace::sharedWorkspace().openURL(&url(file));
}

// ---- other programs --------------------------------------------------------------

fn url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

fn front() -> Option<Retained<NSRunningApplication>> {
    NSWorkspace::sharedWorkspace().frontmostApplication()
}

fn is_clept(program: &NSRunningApplication) -> bool {
    program.processIdentifier() as u32 == std::process::id()
}

/// The bundle identifier of a process.
fn identifier(process: i32) -> Option<String> {
    Some(NSRunningApplication::runningApplicationWithProcessIdentifier(process)?.bundleIdentifier()?.to_string())
}

/// Whether one of the windows on the screen is `wanted`, by its process, its layer and its place. The
/// layer is 0 for ordinary windows.
fn is_open(wanted: impl Fn(i32, i64, CGRect) -> bool) -> bool {
    let which = CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(windows) = CGWindowListCopyWindowInfo(which, kCGNullWindowID) else { return false };
    // What Apple says is in it.
    let windows = unsafe { CFRetained::cast_unchecked::<CFArray<CFDictionary<CFString, CFType>>>(windows) };
    windows.iter().any(|window| {
        let number = |name| window.get(name)?.downcast_ref::<CFNumber>()?.as_i64();
        let mut place = CGRect::default();
        let bounds = window.get(unsafe { kCGWindowBounds });
        unsafe { CGRectMakeWithDictionaryRepresentation(bounds.as_deref().and_then(|bounds| bounds.downcast_ref()), &mut place) };
        let (process, layer) = unsafe { (number(kCGWindowOwnerPID), number(kCGWindowLayer)) };
        process.zip(layer).is_some_and(|(process, layer)| wanted(process as i32, layer, place))
    })
}

/// Its bundle, or its file when it has none.
fn path_of(program: &NSRunningApplication) -> Option<PathBuf> {
    let path = program.bundleURL().or_else(|| program.executableURL())?.path()?;
    Some(path.to_string().into())
}

/// The bundle identifier, or the name of the file of a program that has none. This is how the settings
/// know a program.
pub fn file_name(path: &Path) -> String {
    let identifier = NSBundle::bundleWithURL(&url(path)).and_then(|bundle| bundle.bundleIdentifier());
    identifier.map_or_else(|| path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), |id| id.to_string())
}

/// With the name that Finder shows, in the user's language.
pub fn program(path: &Path) -> Program {
    let name = NSFileManager::defaultManager().displayNameAtPath(&NSString::from_str(&path.to_string_lossy()));
    let name = name.to_string();
    Program { file: file_name(path), name: name.strip_suffix(".app").unwrap_or(&name).to_owned() }
}

/// Programs with an icon in the Dock.
pub fn open_programs() -> BTreeSet<PathBuf> {
    let running = NSWorkspace::sharedWorkspace().runningApplications();
    let seen = running.iter().filter(|program| program.activationPolicy() == NSApplicationActivationPolicy::Regular);
    seen.filter(|program| !is_clept(program)).filter_map(|program| path_of(&program)).collect()
}

// ---- the menu bar icon -----------------------------------------------------------

type Prepare = fn(Vec<u8>, (u16, u16));

struct Parts {
    item: OnceCell<Retained<NSStatusItem>>,
    prepare: Prepare,
}

define_class!(
    /// Hears the menu, and what macOS says to the program.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "CleptTray"]
    #[ivars = Parts]
    struct Tray;

    unsafe impl NSObjectProtocol for Tray {}

    unsafe impl NSMenuDelegate for Tray {
        #[unsafe(method(menuNeedsUpdate:))]
        fn fill(&self, menu: &NSMenu) {
            menu.removeAllItems();
            let Hotkey { ctrl, alt, shift, win, key } = settings().hotkey;
            let open = self.add(menu, "Open Clept", sel!(open:), false);
            let held = [
                (ctrl, NSEventModifierFlags::Control), (alt, NSEventModifierFlags::Option),
                (shift, NSEventModifierFlags::Shift), (win, NSEventModifierFlags::Command),
            ];
            open.setKeyEquivalent(&NSString::from_str(&match key {
                HotkeyKey::Char(char) => char.to_ascii_lowercase(),
                // AppKit's own characters for the function keys start here.
                HotkeyKey::F(number) => char::from_u32(NSF1FunctionKey - 1 + number as u32).unwrap_or_default(),
            }.to_string()));
            open.setKeyEquivalentModifierMask(held.iter().filter(|(on, _)| *on).map(|(_, flag)| *flag).collect());
            menu.addItem(&NSMenuItem::separatorItem(self.mtm()));
            self.add(menu, "Pause", sel!(pause:), PAUSED.load(Relaxed));
            self.add(menu, "Ignore Next Copy", sel!(skip:), SKIP_NEXT.load(Relaxed));
            self.add(menu, "Clear History…", sel!(clear:), false);
            menu.addItem(&NSMenuItem::separatorItem(self.mtm()));
            self.add(menu, "Open at Login", sel!(login:), opens_at_login());
            self.add(menu, "Settings…", sel!(settings:), false);
            self.add(menu, "Quit Clept", sel!(quit:), false);
        }
    }

    impl Tray {
        #[unsafe(method(started:))]
        fn started(&self, _note: &NSNotification) {
            if !self.start() {
                NSApplication::sharedApplication(self.mtm()).terminate(None);
            }
        }

        #[unsafe(method(open:))]
        fn open(&self, _sender: &NSObject) {
            open_list();
        }

        #[unsafe(method(pause:))]
        fn pause(&self, _sender: &NSObject) {
            PAUSED.fetch_not(Relaxed);
        }

        #[unsafe(method(skip:))]
        fn skip(&self, _sender: &NSObject) {
            SKIP_NEXT.fetch_not(Relaxed);
        }

        #[unsafe(method(clear:))]
        fn clear(&self, _sender: &NSObject) {
            tray::clear();
        }

        #[unsafe(method(login:))]
        fn login(&self, _sender: &NSObject) {
            toggle_login();
        }

        #[unsafe(method(settings:))]
        fn settings(&self, _sender: &NSObject) {
            tray::show_settings();
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: &NSObject) {
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }

        /// Another keyboard layout is in use.
        #[unsafe(method(layout:))]
        fn layout(&self, _note: &NSNotification) {
            hotkey::layout_changed();
        }

        #[unsafe(method(front:))]
        fn front(&self, _note: &NSNotification) {
            clipboard::front_changed();
            palette::look();
        }
    }
);

impl Tray {
    fn new(main: MainThreadMarker, prepare: Prepare) -> Retained<Tray> {
        let parts = Parts { item: OnceCell::new(), prepare };
        unsafe { msg_send![super(Tray::alloc(main).set_ivars(parts)), init] }
    }

    /// False when Clept cannot start, and the user has been told why.
    fn start(&self) -> bool {
        // Where macOS wants a program's data.
        let data = std::env::home_dir().map(|home| home.join("Library/Application Support"));
        let Some(first_run) = tray::start(data) else { return false };
        // A copy lasts only until the next one. Set the priority before starting:
        // changing it on an already running Rust thread left it at the default.
        // The block captures no state and runs entirely on the clipboard thread.
        let worker = unsafe { NSThread::initWithBlock(NSThread::alloc(), &RcBlock::new(clipboard::run)) };
        worker.setQualityOfService(NSQualityOfService::UserInitiated);
        worker.start();
        hotkey::listen();
        // The menu already owns the event loop. Open a picker session only on demand.
        tray::set_hotkey();
        self.show_icon();
        census::sample("icon");
        self.watch();
        if tray::hotkey_works() && first_run {
            // It names the hotkey, so the list would only say the same again.
            if !palette::offer() {
                open_list();
            }
        } else {
            palette::turn(tray::at_cursor());
            // A worker can lay out the first page without opening an AppKit panel.
            let prepare = self.ivars().prepare;
            std::thread::spawn(move || {
                if let Ok(bytes) = tray::store().list() {
                    autoreleasepool(|_| prepare(bytes, settings().size));
                    census::sample("prepared");
                }
            });
        }
        true
    }

    fn show_icon(&self) {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSSquareStatusItemLength);
        if let Some(button) = item.button(self.mtm()) {
            let drawing = NSData::with_bytes(include_bytes!("../assets/mark-small.svg"));
            let image = NSImage::initWithData(NSImage::alloc(), &drawing).expect("macOS reads SVG");
            image.setSize(NSSize::new(18.0, 18.0));
            // Black on a light menu bar and white on a dark one.
            image.setTemplate(true);
            image.setAccessibilityDescription(Some(ns_string!("Clept")));
            button.setImage(Some(&image));
        }
        let menu = NSMenu::new(self.mtm());
        menu.setDelegate(Some(ProtocolObject::from_ref(self)));
        item.setMenu(Some(&menu));
        self.ivars().item.get_or_init(|| item);
    }

    fn add(&self, menu: &NSMenu, title: &str, action: objc2::runtime::Sel, on: bool) -> Retained<NSMenuItem> {
        let item = unsafe { menu.addItemWithTitle_action_keyEquivalent(&NSString::from_str(title), Some(action), ns_string!("")) };
        unsafe { item.setTarget(Some(self)) };
        item.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
        item
    }

    /// Hears from other programs and from macOS.
    fn watch(&self) {
        let everywhere = NSDistributedNotificationCenter::defaultCenter();
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        unsafe {
            let hear = |action, name: &NSString| {
                everywhere.addObserver_selector_name_object_suspensionBehavior(
                    self, action, Some(name), None, NSNotificationSuspensionBehavior::DeliverImmediately,
                );
            };
            hear(sel!(open:), &NSString::from_str(SHOW));
            hear(sel!(layout:), hotkey::layout_notification());
            workspace.addObserver_selector_name_object(self, sel!(front:), Some(NSWorkspaceDidActivateApplicationNotification), None);
        }
        clipboard::front_changed();
    }
}

// ---- start at sign-in --------------------------------------------------------------

/// macOS keeps the list itself, by the bundle, and the user can also change it in System Settings.
fn opens_at_login() -> bool {
    unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::Enabled }
}

fn toggle_login() {
    let service = unsafe { SMAppService::mainAppService() };
    let changed = unsafe {
        if opens_at_login() { service.unregisterAndReturnError() } else { service.registerAndReturnError() }
    };
    if let Err(why) = changed {
        alert(&format!("Clept could not change whether it opens at login.\n\n{}", why.localizedDescription()));
    }
}

/// The folder Clept.app/Contents, or None when Clept runs without its bundle.
fn contents() -> Option<&'static Path> {
    static CONTENTS: OnceLock<Option<PathBuf>> = OnceLock::new();
    let find = || {
        NSBundle::mainBundle().bundleIdentifier().filter(|id| id.to_string() == CLEPT)?;
        Some(std::env::current_exe().ok()?.ancestors().nth(2)?.to_owned())
    };
    CONTENTS.get_or_init(find).as_deref()
}
