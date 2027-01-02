//! What the tray program does on every system: the settings, the history, and what the window asks
//! for. `system` is the module of the system it runs on, which has the rest: the clipboard, the hotkey,
//! the text cursor, the icon with its menu, and questions to the user.
//!
//! The thread with the icon and the hotkey is called the tray's thread. Others keep it from waiting: one
//! has the clipboard, so a program that is slow to hand over its copy never delays the hotkey, one hears
//! the window, one writes accepted copies in order, and one makes the small pictures for the window.

use std::collections::{BTreeSet, VecDeque};
use std::collections::btree_map::{BTreeMap, Entry};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clept::ignore::CompiledIgnore;
use clept::inspect::{self, InspectRequest};
use clept::picker::{Page, Panel, Picker, PreviewRequest, ToTray, ToWindow};
use clept::settings::{Program, Settings};
use clept::store::{Change, Clip, Error, Index, Limits, Store};
use clept::{files, key, preview};

use crate::system::{self, COMPUTER, alert, ask, clipboard};

/// Settings paired with their precompiled ignore rules so copies never recompile regexes.
struct Config {
    settings: Settings,
    ignore: Arc<CompiledIgnore>,
}

impl Config {
    fn new(settings: Settings) -> Self {
        let ignore = Arc::new(CompiledIgnore::from_settings(&settings));
        Self { settings, ignore }
    }
}

/// Settings and history, both in here.
static FOLDER: OnceLock<PathBuf> = OnceLock::new();
static SETTINGS: Mutex<Option<Config>> = Mutex::new(None);
static HISTORY: Mutex<History> = Mutex::new(History {
    store: None, queue: VecDeque::new(), pending: 0, bytes: 0, closed: false,
});
static TO_WRITE: Condvar = Condvar::new();
static WRITTEN: Condvar = Condvar::new();
/// Whoever holds this may then wait for the store, and never the other way round.
static PICKER: Mutex<Picker> = Mutex::new(Picker::new(from_window));
/// Full index bytes waiting for a cold-started picker to finish painting its `ListPrefix`.
enum DeferredList {
    Pending(u64, Vec<u8>),
    Stale(u64),
}

impl DeferredList {
    fn connection(&self) -> u64 {
        match self {
            DeferredList::Pending(conn, _) | DeferredList::Stale(conn) => *conn,
        }
    }
}

static DEFERRED_LIST: Mutex<Option<DeferredList>> = Mutex::new(None);
static PREVIEWS: Mutex<Previews> = Mutex::new(Previews::new());
static PREVIEW_READY: Condvar = Condvar::new();
/// Rows sent ahead of `Show` on a cold start so Frame 1 renders without waiting on thousands of
/// off-screen rows. Enough to fill a viewport with a small scrollbar delta.
const PREFIX_ROWS: usize = 64;
static HOTKEY_TAKEN: AtomicBool = AtomicBool::new(false);
/// Connection to the window recording a new hotkey, or zero. The previous window can exit after the next starts.
static RECORDING: AtomicU64 = AtomicU64::new(0);
/// macOS has a Pause of its own, in mac/clipboard.rs.
#[cfg(not(target_os = "macos"))]
pub static PAUSED: AtomicBool = AtomicBool::new(false);
pub static SKIP_NEXT: AtomicBool = AtomicBool::new(false);
/// The files of programs that copied something since Clept started.
static COPIED_FROM: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Bigger copies are not kept.
pub const ITEM_MAX: usize = 50_000_000;
/// Between one paste and the next. A program reads the clipboard some time after the keys, and says
/// nothing when it has. Too short a wait would make it paste the next item twice.
const BETWEEN: Duration = Duration::from_millis(500);

/// A panic ends the program (Cargo.toml), so nobody ever finds a lock poisoned.
fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

struct History {
    store: Option<Arc<Store>>,
    queue: VecDeque<CopyToSave>,
    /// Includes the writer and any copy waiting for space.
    pending: usize,
    bytes: usize,
    closed: bool,
}

struct CopyToSave {
    clip: Clip,
    time: u64,
    limits: Limits,
    bytes: usize,
}

/// A read, clear or switch to another store must follow all earlier copies.
fn written() -> MutexGuard<'static, History> {
    WRITTEN.wait_while(lock(&HISTORY), |history| history.pending != 0).unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn store() -> Arc<Store> {
    written().store.clone().expect("start opens it first")
}

pub fn finish() {
    lock(&HISTORY).closed = true;
    drop(written());
}

pub fn settings() -> Settings {
    lock(&SETTINGS).as_ref().expect("start loads them first").settings.clone()
}

fn limits() -> Limits {
    lock(&SETTINGS).as_ref().expect("start loads them first").settings.limits()
}

fn ignore() -> Arc<CompiledIgnore> {
    lock(&SETTINGS).as_ref().expect("start loads them first").ignore.clone()
}

/// The hotkey needs one bit, without copying the list of ignored programs.
pub fn at_cursor() -> bool {
    lock(&SETTINGS).as_ref().expect("start loads them first").settings.at_cursor
}

/// Clept's own. The settings and the history are in it.
pub fn folder() -> &'static Path {
    FOLDER.get().expect("start finds it first")
}

fn settings_file() -> PathBuf {
    folder().join("settings.txt")
}

fn history() -> PathBuf {
    folder().join("history")
}

/// Reads the settings and opens the history, in `local_data` or in CLEPT_DIR when that is set.
/// Answers whether Clept runs for the first time, or None when it cannot start and has said why.
pub fn start(local_data: Option<PathBuf>) -> Option<bool> {
    let folder = std::env::var_os("CLEPT_DIR").map(PathBuf::from).or_else(|| Some(local_data?.join("Clept")));
    let Some(folder) = folder else {
        alert("Clept cannot find your local data folder.");
        return None;
    };
    let folder = FOLDER.get_or_init(|| folder);
    let found = std::fs::create_dir_all(folder).and_then(|()| Settings::load(&settings_file()));
    let (settings, first_run) = match found {
        Ok(Some(settings)) => (settings, false),
        Ok(None) => (Settings::default(), true),
        // Going on with other settings could save to disk what the user wanted kept off it.
        Err(why) => {
            alert(&format!("Clept cannot read {}. Correct it or delete it.\n\n{why}", settings_file().display()));
            return None;
        }
    };
    // What the user decided there is saved below, like the settings of a first run.
    #[cfg(target_os = "linux")]
    let (settings, first_run) = {
        let wanted = system::settings_for_keyring(settings.clone())?;
        let changed = wanted != settings;
        (wanted, first_run || changed)
    };
    let store = open_store(settings.memory_only)?;
    if first_run && let Err(why) = settings.save(&settings_file()) {
        alert(&format!("Clept cannot save its settings.\n\n{why}"));
        return None;
    }
    lock(&HISTORY).store = Some(store.into());
    *lock(&SETTINGS) = Some(Config::new(settings));
    std::thread::spawn(write_history);
    std::thread::spawn(make_previews);
    Some(first_run)
}

#[cfg(target_os = "macos")]
pub fn picker_process() -> Option<u32> {
    lock(&PICKER).process()
}

/// See Picker::openings_if_closed().
#[cfg(target_os = "macos")]
pub fn openings_if_closed() -> Option<u64> {
    Picker::openings_if_closed(&PICKER)
}

/// See Picker::unless_opened_since().
#[cfg(target_os = "macos")]
pub fn unless_opened_since(openings: u64, press: impl FnOnce() -> bool) -> Option<bool> {
    Picker::unless_opened_since(&PICKER, openings, press)
}

/// Leave the picker alone if a shortcut already opened it.
#[cfg(target_os = "macos")]
pub fn prepare_picker() {
    let mut picker = lock(&PICKER);
    if picker.process().is_none() && let Err(why) = load_window(&mut picker) {
        eprintln!("Clept could not prepare its window: {why}");
    }
}

/// Takes the hotkey and loads the window. False when the window does not start, and the user has been
/// told. Only from the tray's thread, like all below that say so: the hotkey belongs to it.
#[cfg(not(target_os = "macos"))]
pub fn load() -> bool {
    // Before the window's process starts, as that one gets to know whether it worked.
    set_hotkey();
    let loaded = {
        let mut picker = lock(&PICKER);
        load_window(&mut picker).and_then(|_| picker.send(ToWindow::Prepare))
    };
    if let Err(why) = &loaded {
        alert(&format!("Clept cannot start its window.\n\n{why}"));
    }
    loaded.is_ok()
}

/// Says so and opens the settings when another program has the hotkey.
pub fn hotkey_works() -> bool {
    let taken = HOTKEY_TAKEN.load(Relaxed);
    if taken {
        // Only this window at first, as the other one would open over it.
        alert(&format!("Another program already uses {}. Choose another hotkey in the next window.", settings().hotkey.shown()));
        show_settings();
    }
    !taken
}

/// Asks before it deletes anything. None when the user said no, or has been told why not.
fn open_store(memory_only: bool) -> Option<Store> {
    if memory_only {
        return Some(Store::memory());
    }
    let secret = match key::load() {
        Ok(Some(secret)) => Ok(secret),
        Ok(None) => {
            let left = files::count_in(&history());
            let question = format!(
                "Clept has no key to the history saved on this {COMPUTER}, so it cannot read it.\n\n\
                 Delete all of it (items: {left}) and start a new one?"
            );
            if left > 0 && !ask(&question) {
                return None;
            }
            // Files of the old history would only be in the way of the new one.
            files::delete_all_in(&history()).and_then(|()| key::create())
        }
        Err(why) => Err(why),
    };
    let opened = secret.map_err(|why| why.to_string());
    let opened = opened.and_then(|secret| Store::open(&history(), &secret).map_err(|why| format!("{why:?}")));
    opened.map_err(|why| alert(&format!("Clept cannot open its history in {}.\n\n{why}", history().display()))).ok()
}

// ---- the window ------------------------------------------------------------------

/// Runs on the thread that hears the window.
fn from_window(connection: u64, message: ToTray) {
    match message {
        ToTray::Ready => {
            let deferred = lock(&DEFERRED_LIST).take_if(|entry| entry.connection() == connection);
            if let Some(deferred) = deferred {
                let mut picker = lock(&PICKER);
                if picker.connection() == Some(connection) {
                    match deferred {
                        DeferredList::Pending(_, full) if picker.list_matches(&store()) => {
                            picker.send(ToWindow::List(full, 0)).inspect_err(|_| picker.reset_list()).ok();
                        }
                        _ => {
                            drop(deferred);
                            picker.refresh_list(&store());
                        }
                    }
                }
                #[cfg(target_os = "macos")]
                system::release_picker_memory();
            }
        }
        ToTray::Idle(shows) => {
            let retired = lock(&PICKER).retire(connection, shows);
            if let Some(mut child) = retired {
                let _ = lock(&DEFERRED_LIST).take_if(|entry| entry.connection() == connection);
                // wait closes stdin. The tray can already start the next window.
                child.wait().ok();
                #[cfg(target_os = "macos")]
                system::release_picker_memory();
            }
        }
        ToTray::Closed(shows) => lock(&PICKER).closed(connection, shows),
        ToTray::Pick { hashes, plain, into } => clipboard::put_back(Picked { hashes, plain, into }),
        ToTray::Change { hashes, change } => {
            // A clip that is already gone is what a delete wanted, and the list shows the truth next.
            let _ = store().change(&hashes, change);
            let removed = if change == Change::Remove { hashes.len() } else { 0 };
            *lock(&DEFERRED_LIST) = None;
            lock(&PICKER).answer_change(connection, removed, &store());
        }
        ToTray::Preview(request) => {
            if let Some(mut previews) = previews_for(connection) {
                previews.ask(request, false);
                PREVIEW_READY.notify_one();
            }
        }
        ToTray::CancelPreviews(hashes) => {
            if let Some(mut previews) = previews_for(connection) {
                previews.cancel(&hashes);
            }
        }
        ToTray::Inspect(request) => {
            if let Some(mut previews) = previews_for(connection) {
                previews.ask_inspect(request);
                PREVIEW_READY.notify_one();
            }
        }
        ToTray::OpenSettings => show_settings(),
        ToTray::OpenSettingsFile => system::open_file(&settings_file()),
        for_tray => system::pass_on(connection, for_tray),
    }
}

/// What system::pass_on() brought to the tray's thread.
pub fn answer(connection: u64, message: ToTray) {
    match message {
        ToTray::Settings(new) => change_settings(new),
        // The old hotkey has to reach the window too.
        ToTray::Recording(true) if lock(&PICKER).connection() == Some(connection) => {
            RECORDING.store(connection, Relaxed);
            system::record_hotkey();
        }
        ToTray::Recording(false) if RECORDING.load(Relaxed) == connection => {
            RECORDING.store(0, Relaxed);
            set_hotkey();
            tell(&mut lock(&PICKER), panel);
        }
        ToTray::Recording(_) => {}
        ToTray::DeleteFromDisk => delete_from_disk(),
        _ => unreachable!("from_window does the others itself"),
    }
}

/// Makes the message while nobody else can send, so an older one cannot arrive after it. When the
/// window's process has just ended, the next show() starts another and tells it everything.
fn tell(picker: &mut Picker, message: fn() -> ToWindow) {
    picker.send(message()).ok();
}

pub fn refresh_list() {
    let mut picker = lock(&PICKER);
    let mut deferred = lock(&DEFERRED_LIST);
    if let Some(entry) = deferred.as_ref()
        && picker.connection() == Some(entry.connection())
    {
        *deferred = Some(DeferredList::Stale(entry.connection()));
        picker.reset_list();
        return;
    }
    *deferred = None;
    drop(deferred);
    picker.refresh_list(&store());
}

#[cfg(target_os = "macos")]
pub fn update_list() {
    let mut picker = lock(&PICKER);
    if lock(&DEFERRED_LIST).as_ref().is_some_and(|entry| picker.connection() == Some(entry.connection())) {
        return;
    }
    picker.update_list(&store()).ok();
}

fn preferences() -> Panel {
    #[cfg(target_os = "linux")]
    let hotkey_by_desktop = !system::sets_hotkey();
    #[cfg(not(target_os = "linux"))]
    let hotkey_by_desktop = false;
    Panel { settings: settings(), hotkey_taken: HOTKEY_TAKEN.load(Relaxed), hotkey_by_desktop, ..Panel::default() }
}

fn panel() -> ToWindow {
    let mut panel = preferences();
    let mut paths = lock(&COPIED_FROM).clone();
    paths.extend(system::open_programs());
    let mut programs = BTreeMap::<String, Program>::new();
    for program in paths.iter().map(|path| system::program(path)) {
        match programs.entry(program.file.to_lowercase()) {
            // Google Chrome and Helium are both chrome.exe. Ignoring one ignores the other, so the row
            // names both.
            Entry::Occupied(mut same) if !same.get().name.split(", ").any(|name| name == program.name) => {
                same.get_mut().name += &format!(", {}", program.name);
            }
            entry => _ = entry.or_insert(program),
        }
    }
    // Last, as their names may be old.
    for program in &panel.settings.ignored {
        programs.entry(program.file.to_lowercase()).or_insert(program.clone());
    }
    panel.programs = programs.into_values().collect();
    panel.programs.sort_by_cached_key(|program| program.name.to_lowercase());
    if panel.settings.memory_only {
        panel.left_on_disk = files::count_in(&history());
    }
    ToWindow::Settings(panel)
}

/// Answers the id of the window's process.
fn load_window(picker: &mut Picker) -> Result<u32, std::io::Error> {
    let (process, is_new) = picker.load()?;
    if is_new {
        *lock(&DEFERRED_LIST) = None;
        // Looking up every open program's name and counting files is only needed for settings.
        picker.send(ToWindow::Settings(preferences()))?;
    }
    // Load the list while the new window is hidden. Later presses need only check for changes.
    picker.update_list(&store())?;
    #[cfg(target_os = "macos")]
    system::release_picker_memory();
    Ok(process)
}

fn preload_first_page_previews(connection: u64, index_bytes: &[u8], size: (u16, u16), pins_on_top: bool) {
    let images = Index::first_page_images(index_bytes, f32::from(size.1), pins_on_top);
    if images.is_empty() {
        return;
    }
    #[cfg(target_os = "macos")]
    let scale = system::display_scale();
    #[cfg(not(target_os = "macos"))]
    let scale = 1.0_f32;
    let side_by_side = (f32::from(size.0) / 560.0).floor().max(1.0);
    let fit = ((160.0 * side_by_side * scale) as u32, (56.0 * scale) as u32);
    if let Some(mut previews) = previews_for(connection) {
        // Queue in reverse so `make_previews` (LIFO) decodes the top-most visible image first.
        for (hash, time, pinned) in images.into_iter().rev() {
            previews.ask(PreviewRequest { hash, time, pinned, fit }, true);
        }
        PREVIEW_READY.notify_one();
    }
}

pub fn show_settings() {
    show(|_| Page::Settings);
}

/// Asks for the page while the list is on its way to the window, whose process it tells.
pub fn show(page: impl FnOnce(u32) -> Page) {
    let try_show = || {
        let mut picker = lock(&PICKER);
        let (process, is_new) = picker.load()?;
        if is_new {
            *lock(&DEFERRED_LIST) = None;
            // Looking up every open program's name and counting files is only needed for settings.
            picker.send(ToWindow::Settings(preferences()))?;
        }
        let page = page(process);
        if is_new {
            let full = picker.take_list_update(&store()).unwrap_or_default();
            let current = settings();
            if matches!(page, Page::List { .. }) && let Some(connection) = picker.connection() {
                preload_first_page_previews(connection, &full, current.size, current.pins_on_top);
            }
            if matches!(page, Page::List { .. })
                && let Some(prefix) = Index::prefix_bytes(&full, PREFIX_ROWS, current.pins_on_top)
                && let Some(connection) = picker.connection()
            {
                picker.send(ToWindow::ListPrefix(prefix)).inspect_err(|_| picker.reset_list())?;
                *lock(&DEFERRED_LIST) = Some(DeferredList::Pending(connection, full));
            } else {
                picker.send(ToWindow::List(full, 0)).inspect_err(|_| picker.reset_list())?;
                #[cfg(target_os = "macos")]
                system::release_picker_memory();
            }
        }
        if page == Page::Settings {
            if !is_new {
                picker.update_list(&store())?;
            }
            picker.send(panel())?;
        }
        // When the running picker already matches this process's latest store generation, send
        // Show first so warm opens avoid disk lock/stat latency before revealing, then check for
        // external on-disk changes right after.
        let defer_refresh = !is_new && matches!(page, Page::List { .. }) && picker.list_matches(&store());
        if !is_new && !defer_refresh && page != Page::Settings {
            picker.update_list(&store())?;
        }
        #[cfg(not(target_os = "macos"))]
        system::hand_over_keyboard(process);
        #[cfg(windows)]
        if defer_refresh
            && picker.fast_show_ok()
            && let Some(connection) = picker.connection()
            && let Page::List { spot, .. } = page
        {
            system::fast_show_picker(connection, process, spot);
        }
        picker.send(ToWindow::Show(page))?;
        if defer_refresh {
            picker.update_list(&store())?;
        }
        Ok::<(), std::io::Error>(())
    };
    if let Err(why) = try_show() {
        alert(&format!("Clept cannot open its window.\n\n{why}"));
    }
}

/// At most one request per cached picture, plus at most one active on-demand inspect request,
/// scoped to the latest window connection. The boolean marks proactive cold-start preloads.
struct Previews {
    thumbnails: Vec<(PreviewRequest, bool)>,
    inspect: Option<InspectRequest>,
    connection: u64,
}

enum PreviewJob {
    Thumbnail(PreviewRequest),
    Inspect(InspectRequest),
}

/// The requests, for a message from this window. None when a newer one has asked: what the old one said last can
/// come later, and both show the same pictures. Nobody waits for the requests of the old one any more. It answers
/// the lock itself, or the next window could ask between this look and the change.
fn previews_for(connection: u64) -> Option<MutexGuard<'static, Previews>> {
    let mut previews = lock(&PREVIEWS);
    if connection > previews.connection {
        *previews = Previews { thumbnails: Vec::new(), inspect: None, connection };
    }
    (connection == previews.connection).then_some(previews)
}

impl Previews {
    const fn new() -> Self {
        Self { thumbnails: Vec::new(), inspect: None, connection: 0 }
    }

    fn ask(&mut self, request: PreviewRequest, preloaded: bool) {
        self.cancel(&[request.hash]);
        self.thumbnails.push((request, preloaded));
    }

    fn cancel(&mut self, hashes: &[u64]) {
        self.thumbnails.retain(|(other, _)| !hashes.contains(&other.hash));
    }

    fn finish(&mut self, request: PreviewRequest) -> Option<bool> {
        let at = self.thumbnails.iter().position(|&(pending, _)| pending == request)?;
        Some(self.thumbnails.remove(at).1)
    }

    fn ask_inspect(&mut self, request: InspectRequest) {
        self.inspect = Some(request);
    }

    fn finish_inspect(&mut self, request: InspectRequest) -> Option<u64> {
        if self.inspect == Some(request) {
            self.inspect = None;
            Some(self.connection)
        } else {
            None
        }
    }
}

fn make_previews() {
    loop {
        // On-demand inspect takes priority over background thumbnails; newest thumbnail comes next.
        let job = {
            let waiting = PREVIEW_READY
                .wait_while(lock(&PREVIEWS), |jobs| jobs.inspect.is_none() && jobs.thumbnails.is_empty())
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(request) = waiting.inspect {
                PreviewJob::Inspect(request)
            } else {
                PreviewJob::Thumbnail(waiting.thumbnails.last().unwrap().0)
            }
        };
        match job {
            PreviewJob::Inspect(request) => {
                let inspected = inspect::inspect_store(&store(), request, || {
                    lock(&PREVIEWS).inspect != Some(request)
                });
                if let Some(inspected) = inspected {
                    // Drop the PREVIEWS guard before locking PICKER to match show()'s PICKER -> PREVIEWS order.
                    let connection = lock(&PREVIEWS).finish_inspect(request);
                    if let Some(connection) = connection {
                        let mut picker = lock(&PICKER);
                        if picker.connection() == Some(connection) {
                            picker.send(ToWindow::Inspected(inspected)).ok();
                        }
                    }
                }
            }
            PreviewJob::Thumbnail(request) => {
                let mut cancelled = false;
                let preview = store()
                    .with_image(request.hash, request.time, request.pinned, |png| {
                        preview::preview(png, request.fit, || {
                            cancelled = !lock(&PREVIEWS).thumbnails.iter().any(|&(pending, _)| pending == request);
                            cancelled
                        })
                    })
                    .ok()
                    .flatten();
                // An identical request may have arrived after we stopped decoding the old one.
                if !cancelled {
                    // Drop the PREVIEWS guard before locking PICKER to match show()'s PICKER -> PREVIEWS order.
                    let preloaded = lock(&PREVIEWS).finish(request);
                    if let Some(preloaded) = preloaded {
                        let message = if preloaded {
                            ToWindow::PreloadPreview { request, preview }
                        } else {
                            ToWindow::Preview { request, preview }
                        };
                        lock(&PICKER).send(message).ok();
                    }
                }
            }
        }
    }
}

// ---- settings --------------------------------------------------------------------

pub fn change_settings(new: Settings) {
    let old = settings();
    let moves = new.memory_only != old.memory_only;
    let replacement = if moves { open_store(new.memory_only) } else { None };
    if !moves || replacement.is_some() {
        if let Err(why) = save_settings(new, replacement) {
            alert(&format!("Clept could not save its settings.\n\n{why}"));
        } else if RECORDING.load(Relaxed) == 0 {
            set_hotkey();
        }
    }
    // Also when nothing changed, as the window already shows what the user wanted.
    let mut picker = lock(&PICKER);
    tell(&mut picker, panel);
    if moves {
        picker.refresh_list(&store());
    }
}

fn save_settings(new: Settings, replacement: Option<Store>) -> std::io::Result<()> {
    let config = Config::new(new);
    // Keep copies on their original side of a switch to or from memory-only mode.
    let switch = replacement.map(|store| (written(), store));
    config.settings.save(&settings_file())?;
    *lock(&SETTINGS) = Some(config);
    if let Some((mut history, store)) = switch {
        history.store = Some(store.into());
    }
    Ok(())
}

/// On the same thread as change_settings(), so it never meets a history that is in use again.
fn delete_from_disk() {
    if settings().memory_only && let Err(why) = files::delete_all_in(&history()) {
        alert(&format!("Clept could not delete them all.\n\n{why}"));
    }
    tell(&mut lock(&PICKER), panel);
}

/// Only from the tray's thread.
pub fn set_hotkey() {
    HOTKEY_TAKEN.store(!system::take_hotkey(settings().hotkey), Relaxed);
}

/// True when the settings wait for a new hotkey, and they have been told about this press of the old one.
/// On macOS the window hears it itself, once nobody has the hotkey.
#[cfg(not(target_os = "macos"))]
pub fn records_hotkey() -> bool {
    let recording = RECORDING.load(Relaxed) != 0;
    if recording {
        tell(&mut lock(&PICKER), || ToWindow::WinV);
    }
    recording
}

const RECENT_MS: u64 = 15 * 60 * 1000;

fn clear_with(question: &str, run: impl FnOnce(&Store) -> Result<(), Error>) {
    if ask(question) {
        match run(&store()) {
            Ok(()) => refresh_list(),
            Err(why) => alert(&format!("Clept could not delete the history.\n\n{why:?}")),
        }
    }
}

pub fn clear() {
    clear_with("Delete everything in the history except pinned items?", Store::clear);
}

pub fn clear_recent() {
    clear_with("Delete items copied in the last 15 minutes, except pinned items?", |store| {
        store.clear_since(now().saturating_sub(RECENT_MS))
    });
}

// ---- the clipboard's thread --------------------------------------------------------

/// The clips the user picked, in order.
pub struct Picked {
    hashes: Vec<u64>,
    /// Without HTML and RTF.
    plain: bool,
    into: i32,
}

/// Whether the user wants to keep what these programs copied. More than one when it is not sure which of
/// them it was.
pub fn wants_from(programs: impl IntoIterator<Item = PathBuf>) -> bool {
    let settings = settings();
    let programs: Vec<PathBuf> = programs.into_iter().collect();
    if settings.ignore_programs && programs.iter().any(|program| settings.chose(&system::file_name(program))) {
        return false;
    }
    lock(&COPIED_FROM).extend(programs);
    true
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

/// The clipboard can change again while a slow disk or another process holds the
/// history lock. Queue only copies that have already passed the privacy checks.
pub fn save(clip: Clip) {
    if clip.formats.iter().map(|(_, bytes)| bytes.len()).sum::<usize>() > ITEM_MAX {
        return;
    }
    if ignore().ignores_clip(&clip) {
        return;
    }
    let bytes = clip.text.capacity() + clip.formats.iter().map(|(_, bytes)| bytes.capacity()).sum::<usize>();
    let mut history = lock(&HISTORY);
    if history.closed {
        return;
    }
    let copy = CopyToSave { clip, time: now(), limits: limits(), bytes };
    history.pending += 1;
    // Bound a burst of tiny items as well as images. A single large copy
    // can reserve more space than it uses, so always admit the first.
    let full = |h: &mut History| h.queue.len() >= 32 || (h.bytes != 0 && h.bytes + bytes > ITEM_MAX);
    let mut history = WRITTEN.wait_while(history, full).unwrap_or_else(PoisonError::into_inner);
    history.bytes += bytes;
    history.queue.push_back(copy);
    TO_WRITE.notify_one();
}

fn write_history() {
    loop {
        let (store, copy) = {
            let mut history = TO_WRITE.wait_while(lock(&HISTORY), |h| h.queue.is_empty()).unwrap_or_else(PoisonError::into_inner);
            (history.store.clone().unwrap(), history.queue.pop_front().unwrap())
        };
        let result = store.save(copy.clip, copy.time, copy.limits);
        let mut history = lock(&HISTORY);
        history.bytes -= copy.bytes;
        history.pending -= 1;
        WRITTEN.notify_all();
        drop(history);
        report_write(result);
    }
}

fn report_write(result: Result<(), Error>) {
    // A full disk would fail every copy, and one message about it is enough.
    static FAILED: AtomicBool = AtomicBool::new(false);
    if FAILED.swap(result.is_err(), Relaxed) {
        return;
    }
    if let Err(why) = result {
        // The main thread can be waiting for the next write while the alert is open.
        std::thread::spawn(move || alert(&format!("Clept could not save what you copied.\n\n{why:?}")));
    }
}

/// Puts clips on the clipboard, pastes them, and moves them to the top of the history. When it cannot
/// paste, the first stays on the clipboard for the user to paste. `put` gets each clip to keep, as a picture
/// may be big, and answers what `paste` needs of it.
pub fn restore<T>(
    Picked { hashes, plain, into }: Picked, put: impl Fn(Clip, bool) -> Result<T, &'static str>,
    paste: impl Fn(T, i32) -> bool,
) {
    let clips = match hashes.iter().map(|&hash| store().read(hash)).collect() {
        Ok(clips) => Clip::joined(clips),
        Err(why) => return alert(&format!("Clept could not read this item.\n\n{why:?}")),
    };
    for (at, clip) in clips.into_iter().enumerate() {
        if at > 0 {
            std::thread::sleep(BETWEEN);
        }
        let needed = match put(clip, plain) {
            Ok(needed) => needed,
            Err(why) => return alert(why),
        };
        if !settings().paste || !paste(needed, into) {
            break;
        }
    }
    // Move the original items, preserving their formats even when the paste joined them.
    for hash in hashes {
        report_write(store().promote(hash, now(), limits()));
    }
}

/// Whether it became true in time.
pub fn within(limit: Duration, mut ready: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if ready() {
            return true;
        }
        if start.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn only_the_latest_size_of_a_cached_picture_is_sent() {
    let mut jobs = Previews::new();
    let first = PreviewRequest { hash: 7, time: 12, pinned: false, fit: (120, 56) };
    let second = PreviewRequest { hash: 8, ..first };
    let resized = PreviewRequest { fit: (240, 56), ..first };
    jobs.ask(first, false);
    jobs.ask(second, false);
    jobs.ask(resized, true);
    assert_eq!(jobs.thumbnails, [(second, false), (resized, true)]);
    assert_eq!(jobs.finish(first), None);
    assert_eq!(jobs.finish(resized), Some(true));
    jobs.ask(first, false);
    jobs.cancel(&[7, 8]);
    assert!(jobs.thumbnails.is_empty());
    assert_eq!(jobs.finish(second), None);

    // Inspect requests keep only the newest request and are unaffected by thumbnail cancellation.
    let inspect_a = InspectRequest { hash: 7, fit: (480, 300) };
    let inspect_b = InspectRequest { hash: 9, fit: (480, 300) };
    jobs.ask_inspect(inspect_a);
    jobs.cancel(&[7]);
    assert_eq!(jobs.inspect, Some(inspect_a));
    jobs.ask_inspect(inspect_b);
    assert_eq!(jobs.finish_inspect(inspect_a), None);
    assert_eq!(jobs.finish_inspect(inspect_b), Some(0));
    assert_eq!(jobs.inspect, None);
}

/// Only this test uses PREVIEWS, and nothing decodes here.
#[test]
fn an_older_window_leaves_the_previews_of_the_next_one_alone() {
    let waiting = || lock(&PREVIEWS).thumbnails.iter().map(|&(request, _)| request).collect::<Vec<_>>();
    let old = PreviewRequest { hash: 7, time: 12, pinned: false, fit: (120, 56) };
    let new = PreviewRequest { fit: (240, 56), ..old };
    let other = PreviewRequest { hash: 8, ..new };
    from_window(1, ToTray::Preview(old));
    from_window(2, ToTray::Preview(new));
    // Still in the pipe of the first.
    from_window(1, ToTray::CancelPreviews(vec![7]));
    assert_eq!(waiting(), [new]);
    from_window(1, ToTray::Preview(old));
    assert_eq!(waiting(), [new]);
    from_window(2, ToTray::Preview(other));
    from_window(2, ToTray::CancelPreviews(vec![7]));
    assert_eq!(waiting(), [other]);
    // Inspect requests obey the same window-connection isolation.
    let old_inspect = InspectRequest { hash: 1, fit: (400, 300) };
    let new_inspect = InspectRequest { hash: 2, fit: (400, 300) };
    from_window(2, ToTray::Inspect(new_inspect));
    from_window(1, ToTray::Inspect(old_inspect));
    assert_eq!(lock(&PREVIEWS).inspect, Some(new_inspect));
    // Nobody waits for that one any more.
    from_window(3, ToTray::Preview(new));
    assert_eq!(waiting(), [new]);
    assert_eq!(lock(&PREVIEWS).inspect, None);
}
