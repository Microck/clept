//! The history window: a search field over the list of clips. settings.rs is the other window.
//!
//! The tray starts it and sends updates (src/picker.rs). The window only shows
//! what the tray sends. The tray has the history, and it alone touches the clipboard: on Linux a copy
//! lives only as long as the program that made it.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;
mod preview;
mod settings;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clept::inspect::{self, InspectRequest};
use clept::picker::{Page, Panel, PreviewRequest, Spot, ToTray, ToWindow};
use clept::preview::Preview;
use clept::quick_paste;
use clept::settings::{Hotkey, Program, SIZE_MIN, Settings};
use clept::store::{Change, Index, Kind, Row};
use rune::tok::TextStyle;
use rune::{
    App, AppHandle, AppSpec, Chord, ChordKey, ChordMod, Color, CpuFirst, Cursor, Cx, Display, Drag, El, GrowthSpec, HelpLook, Icon, Key, KeyEvent,
    KeyboardDispatch, Mods, Phase, Pixels, PointerDispatch, PointerEvent, ResizeEdge, RunOptions, ScrollAnchor, ScrollSpec, Shadow, Spring, TextEdit,
    Tx, WindowHandle, WindowOptions, WindowSpec, col, el, icon, row, text, text_input,
};
use rune_kit_core::{ScrollBar, ScrollBarStyle};

/// Between the text the user types and the list.
const GAP: f64 = 4.0;
/// Above the list when it does not open where the user types.
const MARGIN: f64 = 160.0;
/// How far from its edges the list can be dragged to another size. The scroll bar starts there.
const GRIP: f32 = 4.0;
/// The same along both edges at a corner.
const CORNER: f32 = 12.0;
const FIELD_HEIGHT: f32 = 51.0;
const ROW_HEIGHT: f32 = 34.0;
const PICTURE_ROW_HEIGHT: f32 = 64.0;
/// The fraction of a page Rune lays out beyond either end of the viewport.
const OVERSCAN: f32 = 0.25;
/// A preview is no larger than this, or than some of them side by side when the list is wide.
const PREVIEW: (f32, f32) = (160.0, 56.0);
/// The width of the list that goes with each of them.
const PREVIEW_ROOM: f32 = 560.0;
const FIELD: TextStyle = TextStyle::new(16.0, 400.0).lh(24.0);
const TEXT: TextStyle = TextStyle::new(14.0, 400.0).lh(20.0);
// Rune would pick PingFang for Chinese, which takes longer to draw and more memory. It still takes the
// characters this one lacks, such as 𠮶, from PingFang. The font worker and the list share this face.
#[cfg(target_os = "macos")]
const HAN_FONT: &str = "Hiragino Sans GB";
const SMALL: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
/// Every digit as wide as the others, so ages line up.
const NUMBERS: TextStyle = SMALL.features("'tnum' 1");
/// "365 days" sticks out of it, into the gap before it.
const AGE_WIDTH: f32 = 44.0;
const PANEL: TextStyle = TextStyle::new(13.0, 400.0).lh(20.0);
/// The keys in the tooltips and in the list of shortcuts.
const KEYS: TextStyle = TextStyle::new(11.0, 400.0).lh(16.0);

/// What the user finds on the keyboard, as each system writes it.
struct Keys {
    pick: &'static str,
    pick_plain: &'static str,
    quick_pick: &'static str,
    quick_pick_plain: &'static str,
    preview: &'static str,
    mark: &'static str,
    pin: &'static str,
    delete: &'static str,
    settings: &'static str,
}

const KEY: Keys = if cfg!(target_os = "macos") {
    // Few Macs have a Delete key.
    Keys {
        pick: "↩",
        pick_plain: "⇧↩",
        quick_pick: "⌘1–9",
        quick_pick_plain: "⇧⌘1–9",
        preview: "Space / F3",
        mark: "⇥",
        pin: "⌘P",
        delete: "⇧⌫",
        settings: "⌘,",
    }
} else {
    Keys {
        pick: "Enter",
        pick_plain: "Shift+Enter",
        quick_pick: "Ctrl+1–9",
        quick_pick_plain: "Ctrl+Shift+1–9",
        preview: "Space / F3",
        mark: "Tab",
        pin: "Ctrl+P",
        delete: "Del",
        settings: "Ctrl+,",
    }
};

static DELETE_ICON: Icon = Icon::svg("delete", include_str!("../../assets/icons/delete.svg"));
static KEYBOARD_ICON: Icon = Icon::svg("keyboard", include_str!("../../assets/icons/keyboard.svg"));
static PIN_ICON: Icon = Icon::svg("pin", include_str!("../../assets/icons/pin.svg"));
static PLAIN_TEXT_ICON: Icon = Icon::svg("plain-text", include_str!("../../assets/icons/plain-text.svg"));
static SETTINGS_ICON: Icon = Icon::svg("settings", include_str!("../../assets/icons/settings.svg"));
static TICK_ICON: Icon = Icon::svg(
    "tick",
    r#"<svg viewBox="0 0 16 16" fill="none"><path d="M4.5 6.7L6.6 8.8L11.5 3.9" stroke="currentColor" stroke-width="2"/></svg>"#,
);

/// The colours of both windows, from docs/design/palette.md and windows.html.
struct Colours {
    ground: Color,
    ground_srgb: [u8; 3],
    /// Every second row.
    stripe: Color,
    /// Key caps.
    raised: Color,
    /// Around the list, its panels and the key caps.
    edge: Color,
    line: Color,
    text: Color,
    subtle: Color,
    quiet: Color,
    /// Subtle 1–9 quick-paste digits beside rows 1–9.
    hint: Color,
    problem: Color,
    /// The text cursor, the ground of selected text when it is faint, the focus ring, and a switch that is on.
    accent: Color,
    off: Color,
    knob_on: Color,
    knob_off: Color,
    hover: Color,
    /// The highlighted row, and what is written on it.
    picked: Color,
    on_picked: Color,
    on_picked_quiet: Color,
    on_picked_hint: Color,
}

fn colours(dark: bool) -> Colours {
    let of = |on_dark: u32, on_light: u32| Color::srgb(if dark { on_dark } else { on_light });
    let ground_srgb = if dark { [0x17, 0x17, 0x19] } else { [0xff, 0xff, 0xff] };
    Colours {
        ground: Color::srgb_u8(ground_srgb[0], ground_srgb[1], ground_srgb[2]),
        ground_srgb,
        stripe: of(0x1e1e21, 0xf6f5f7),
        raised: of(0x2a2a2e, 0xf1eff2),
        edge: Color::srgb(0x80808a).alpha(0.2),
        line: of(0x2a2a2e, 0xe4e1e5),
        text: of(0xfafafa, 0x18181b),
        subtle: of(0xababb4, 0x45454d),
        quiet: of(0x9696a0, 0x5c5c66),
        hint: of(0x9696a0, 0x5c5c66).alpha(0.6),
        problem: of(0xff8a8a, 0xc42b1c),
        accent: of(0x5dcbd1, 0x02787d),
        off: of(0x3b3b40, 0xc9c6cc),
        knob_on: of(0x202023, 0xffffff),
        knob_off: of(0xababb4, 0xffffff),
        hover: Color::srgb(0x80808a).alpha(0.15),
        picked: Color::srgb(0x02787d),
        on_picked: Color::WHITE,
        // Any fainter and small text has a contrast under 4.5 to 1.
        on_picked_quiet: Color::WHITE.alpha(0.9),
        on_picked_hint: Color::WHITE.alpha(0.65),
    }
}

/// A preview the tray was asked for. It has no picture until the tray answers, or when it has none.
struct Asked {
    request: PreviewRequest,
    picture: Option<(Pixels, (u32, u32))>,
}

/// What lies over the list, which is dimmed meanwhile.
enum Over {
    Shortcuts,
    Delete {
        hashes: Vec<u64>,
        /// The text of the clip, when it is only one.
        preview: Option<String>,
        /// The user does not want to be asked again for a while.
        pause: bool,
    },
    Preview(preview::PreviewOverlay),
}

/// While it runs, deletes need no question. Only this process knows of it.
#[derive(Default)]
struct Pause(Option<Instant>);

impl Pause {
    const LENGTH: Duration = Duration::from_secs(10 * 60);

    fn start(&mut self, now: Instant) {
        self.0 = Some(now + Pause::LENGTH);
    }

    fn runs(&self, now: Instant) -> bool {
        self.0.is_some_and(|end| now < end)
    }
}

/// One sleeping timer covers a burst of opens. The tray checks the count
/// against the requests it has sent, including any still in the pipe.
struct Idle {
    shows: u64,
    timer: Sender<(u64, Duration)>,
}

impl Idle {
    const KEEP: Duration = Duration::from_secs(15);

    fn start() -> Option<Idle> {
        // The Wayland input method must stay connected between uses.
        #[cfg(target_os = "linux")]
        if *linux::WAYLAND {
            return None;
        }
        let (timer, ticks) = mpsc::channel();
        std::thread::spawn(move || {
            let mut next = Ok((0, Idle::KEEP));
            while let Ok((shows, delay)) = next {
                next = match ticks.recv_timeout(delay) {
                    Ok(reset) => Ok(reset),
                    Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => {
                        tell(ToTray::Idle(shows));
                        ticks.recv()
                    }
                };
            }
        });
        Some(Idle { shows: 0, timer })
    }
}

/// What both windows show.
struct History {
    index: Index,
    query: TextEdit,
    /// Goes up whenever the set of matching rows changes.
    found_version: u64,
    /// The highlighted one of them.
    picked: usize,
    /// Clips marked to be pasted together, in this order. They stay marked when the query hides them.
    marked: Vec<u64>,
    /// Clips deleted here that no list has answered yet, oldest first. The tray can have made a list before it
    /// heard of them.
    removing: Vec<u64>,
    /// Rows ask for theirs while they are drawn, oldest first.
    previews: RefCell<Vec<Asked>>,
    /// The row under the pointer. It shows its buttons while `pointing`.
    under: Option<u64>,
    /// The user moves the pointer. Not so when the window opens under it or a key moves the rows.
    pointing: bool,
    /// Where the pointer was, as Windows also reports it when it did not move.
    pointer: Option<(f32, f32)>,
    over: Option<Over>,
    /// The saved size until the first layout, then the size Rune drew.
    size: Cell<(f32, f32)>,
    /// The size before the user first dragged an edge since the list opened. macOS moves an edge without
    /// telling the grips, so there it is the size that the list opened with.
    dragged_from: Option<(f32, f32)>,
    /// When the user last took hold of an edge.
    edge_taken: Option<Instant>,
    pause: Pause,
    panel: Panel,
    settings_window: Option<WindowHandle>,
    /// The next key press is the new hotkey.
    recording: bool,
    /// Panel::programs in the order in which the settings show them.
    programs: Vec<Program>,
    /// The user has to press once more to delete what is on disk.
    confirming: bool,
    open: bool,
    /// From the Show that opened the list until it hides, for `deliver` on another thread.
    shown: Option<Arc<()>>,
    into: i32,
    /// True after a cold-start `ListPrefix` until Frame 1 asks the tray for the full index.
    needs_full_list: Cell<bool>,
    #[cfg(target_os = "macos")]
    interaction: RefCell<Option<clept::mac::Interaction>>,
    #[cfg(target_os = "macos")]
    last_pos: Cell<Option<(i32, i32)>>,
    #[cfg(windows)]
    focus_after_paint: Cell<bool>,
    /// Snapshot of the last clean default frame held in the retained window surface.
    #[cfg(any(windows, target_os = "macos"))]
    clean_surface: RefCell<Option<CleanSurface>>,
    idle: Option<Idle>,
    /// Takes the list off the screen.
    close: Box<dyn Fn()>,
}

/// Exact state of the clean default frame held in the retained surface (Windows `WS_EX_LAYERED`
/// or macOS launcher `CALayer`). When every field still matches on the next shortcut, the window
/// reveals without waiting for a redraw.
#[cfg(any(windows, target_os = "macos"))]
struct CleanSurface {
    #[cfg(windows)]
    rect: [i32; 4],
    #[cfg(target_os = "macos")]
    pos: Option<(i32, i32)>,
    #[cfg(target_os = "macos")]
    size: (f32, f32),
    scale_bits: u32,
    dark: bool,
    found_version: u64,
    stripes: bool,
    pins_on_top: bool,
    ages: Vec<(u64, u64)>,
}

impl History {
    fn new(close: Box<dyn Fn()>) -> History {
        let mut query = TextEdit::new("");
        query.focused = true;
        History {
            index: Index::default(),
            query,
            found_version: 0,
            picked: 0,
            marked: Vec::new(),
            removing: Vec::new(),
            previews: RefCell::default(),
            under: None,
            pointing: false,
            pointer: None,
            over: None,
            size: Cell::default(),
            dragged_from: None,
            edge_taken: None,
            pause: Pause::default(),
            panel: Panel::default(),
            settings_window: None,
            recording: false,
            programs: Vec::new(),
            confirming: false,
            open: false,
            shown: None,
            into: 0,
            needs_full_list: Cell::new(false),
            #[cfg(target_os = "macos")]
            interaction: RefCell::new(None),
            #[cfg(target_os = "macos")]
            last_pos: Cell::new(None),
            #[cfg(windows)]
            focus_after_paint: Cell::new(false),
            #[cfg(any(windows, target_os = "macos"))]
            clean_surface: RefCell::new(None),
            idle: None,
            close,
        }
    }

    fn replace_list(&mut self, mut index: Index) {
        if !self.open {
            self.query.clear();
        }
        if !self.removing.is_empty() {
            // Sorted once, so each row can look up its hash.
            let mut removing = self.removing.clone();
            removing.sort_unstable();
            index.retain(|hash| removing.binary_search(&hash).is_err());
        }
        index.set_pins_on_top(self.panel.settings.pins_on_top);
        index.filter(&self.query.text);
        self.index = index;
        self.rows_changed();
    }

    fn tracked_highlight(&self) -> Option<u64> {
        match &self.over {
            Some(Over::Preview(overlay)) => Some(overlay.hash),
            _ => (self.open && self.picked > 0 && self.picked < self.index.matches().len())
                .then(|| self.hash(self.picked)),
        }
    }

    pub(crate) fn apply_pins_on_top(&mut self) {
        let pins_on_top = self.panel.settings.pins_on_top;
        if self.index.pins_on_top() == pins_on_top {
            return;
        }
        #[cfg(any(windows, target_os = "macos"))]
        {
            *self.clean_surface.get_mut() = None;
            #[cfg(windows)]
            windows::disarm_fast_reveal();
        }
        let clip = self.tracked_highlight();
        if !self.index.set_pins_on_top(pins_on_top) {
            return;
        }
        self.rows_changed();
        if let Some(clip) = clip
            && let Some(at) = (0..self.index.matches().len()).find(|&at| self.hash(at) == clip)
        {
            self.picked = at;
        } else {
            self.picked = 0;
        }
    }

    /// False when a late reply no longer affects anything on screen.
    fn receive(&mut self, message: ToWindow, tx: &mut Tx) -> bool {
        if matches!(message, ToWindow::Show(_)) && let Some(idle) = &mut self.idle {
            idle.shows += 1;
        }
        match message {
            ToWindow::List(index, removed) => {
                self.needs_full_list.set(false);
                #[cfg(any(windows, target_os = "macos"))]
                {
                    *self.clean_surface.get_mut() = None;
                    #[cfg(windows)]
                    windows::disarm_fast_reveal();
                    if !self.open {
                        self.drop_previews();
                    }
                }
                // The tray is done with these. One that is still in the list could not be deleted.
                self.removing.drain(..removed);
                // Clips can arrive above the highlighted one while the user looks at it. Keep it
                // highlighted, except on the first row (unless the preview overlay is inspecting
                // it), where the newest clip is the choice.
                let clip = self.tracked_highlight();
                let (old, picked) = (std::mem::take(&mut self.index), self.picked);
                self.replace_list(Index::from_bytes(index));
                let row = clip.and_then(|clip| (0..self.index.matches().len()).find(|&at| self.hash(at) == clip));
                match row {
                    // It was copied again, so it is above the rows in view.
                    Some(0) => self.move_to(0, tx),
                    Some(at) => {
                        self.picked = at;
                        // Rune holds the first row in view that is still there, and goes on with a
                        // scroll that is under way. Hold the highlighted clip instead only if it was
                        // in view and would move, as when it, or one above it, was copied again.
                        tx.read_anchors("rows", usize::MAX, |s: &mut History, seen, tx| {
                            // The same update may have emptied the list since.
                            let Some(&clip) = s.index.matches().get(s.picked) else { return };
                            let key = row_key(s.index.hash(clip), s.index.time(clip));
                            // Rune answers from the last view, although several lists can have arrived
                            // since. The row there has the key of the copy that it showed.
                            let Some(below) = seen.iter().position(|row| row.key.starts_with(&key[..CLIP])) else { return };
                            if !s.picked.checked_sub(below).is_some_and(|first| s.row_key(first) == seen[0].key) {
                                tx.scroll_to_anchor(ScrollAnchor::new(key, seen[below].local_offset));
                            }
                        });
                    }
                    None if clip.is_some() => self.highlight_neighbour(&old, picked, tx),
                    None => {}
                }
                tx.instant();
                #[cfg(windows)]
                windows::prepare_emoji(self, tx);
            }
            ToWindow::ListPrefix(index) => {
                self.needs_full_list.set(true);
                #[cfg(any(windows, target_os = "macos"))]
                {
                    *self.clean_surface.get_mut() = None;
                    #[cfg(windows)]
                    windows::disarm_fast_reveal();
                }
                self.replace_list(Index::from_bytes(index));
                tx.instant();
                #[cfg(windows)]
                windows::prepare_emoji(self, tx);
            }
            ToWindow::Prepare => {
                prepare_fonts(font_sample(&self.index, self.panel.settings.size.1.into()));
                return false;
            }
            ToWindow::Preview { request, preview } => {
                // The window may have closed since, or shown so many others that this one is gone.
                let Some(asked) = self.previews.get_mut().iter_mut().find(|asked| asked.request == request) else { return false };
                asked.picture = preview.map(|Preview { size, rgba }| (Pixels::from_rgba(size.0, size.1, rgba), size));
            }
            ToWindow::PreloadPreview { request, preview } => {
                let picture = preview.map(|Preview { size, rgba }| (Pixels::from_rgba(size.0, size.1, rgba), size));
                let height = self.size.get().1.max(f32::from(self.panel.settings.size.1));
                let previews = self.previews.get_mut();
                if let Some(asked) = previews.iter_mut().find(|asked| asked.request == request) {
                    asked.picture = picture;
                    return self.open;
                }
                if picture.is_none() || previews.iter().any(|asked| asked.request.hash == request.hash) {
                    return false;
                }
                if previews.len() >= previews_max(height) {
                    previews.remove(0);
                }
                previews.push(Asked { request, picture });
                return self.open;
            }
            ToWindow::Inspected(inspected) => {
                let Some(Over::Preview(overlay)) = &mut self.over else { return false };
                if overlay.hash != inspected.hash {
                    return false;
                }
                preview::apply(overlay, inspected.content);
            }
            ToWindow::Settings(panel) => {
                if self.size.get() == (0.0, 0.0) {
                    self.size.set(window_points(panel.settings.size));
                }
                for program in &panel.programs {
                    if !self.programs.iter().any(|existing| existing.file.eq_ignore_ascii_case(&program.file)) {
                        self.programs.push(program.clone());
                    }
                }
                self.panel = panel;
                self.apply_pins_on_top();
            }
            ToWindow::WinV if self.recording => self.new_hotkey(Hotkey::WIN_V),
            ToWindow::WinV => return false,
            ToWindow::Show(Page::List { into, .. }) => {
                self.into = into;
                #[cfg(target_os = "macos")]
                self.interaction.borrow_mut().get_or_insert_with(clept::mac::Interaction::begin);
                self.open = true;
                let filtered = !self.query.text.is_empty();
                self.query.clear();
                self.query.focused = true;
                self.marked.clear();
                self.pointing = false;
                self.pointer = None;
                self.over = None;
                if filtered {
                    self.search();
                }
                self.move_to(0, tx);
                // Start decoding the visible images while the OS places and focuses
                // the window. Layout reuses these requests and adjusts for scale.
                for (at, kind) in first_page(&self.index, self.size.get().1) {
                    if kind == Kind::Image {
                        self.preview(self.index.row(at), tx.scale());
                    }
                }
            }
            ToWindow::Show(Page::Settings) => self.open_settings(tx),
        }
        true
    }

    /// The highlighted clip is gone from the list. As after a delete here, the next clip takes its place, or else
    /// the one before. That is one that stayed as it was: a clip that was copied again went to the top. If
    /// none did, the highlight keeps its row number.
    fn highlight_neighbour(&mut self, old: &Index, picked: usize, tx: &mut Tx) {
        // The time alone does not say what came next. Two clips can share one after the list was rebuilt from
        // the files, and a new clip can be older than the one that is gone if the clock went back.
        let id = |index: &Index, row: u32| (index.hash(row), index.time(row));
        let stayed: HashMap<_, _> = self.index.matches().iter().enumerate().map(|(at, &row)| (id(&self.index, row), at)).collect();
        let (above, below) = old.matches().split_at(picked);
        if let Some(&at) = below.iter().chain(above.iter().rev()).find_map(|&row| stayed.get(&id(old, row))) {
            self.picked = at;
        }
        let gone = row_key(old.hash(below[0]), old.time(below[0]));
        tx.read_anchors("rows", usize::MAX, move |s: &mut History, seen, tx| {
            // If the user had scrolled away from it, the view stays where it is.
            if s.index.matches().is_empty() || !seen.iter().any(|row| row.key.starts_with(&gone[..CLIP])) {
                return;
            }
            // Asking for a row stops a scroll even if all of the row is in view. Rune holds the first row in view
            // that is still there, so a row under it only moves up. Ask only if this one may not fit.
            let room = f64::from(s.size.get().1 - FIELD_HEIGHT - 1.0 - s.height(s.picked));
            let top = |at: usize| {
                let key = s.row_key(at);
                seen.iter().find(|row| row.key == key).map(ScrollAnchor::viewport_relative_start)
            };
            let fits = top(s.picked).is_some_and(|y| y <= room)
                || s.picked.checked_sub(1).is_some_and(|at| top(at).is_some_and(|y| y + f64::from(s.height(at)) <= room));
            if !fits {
                s.move_to(s.picked, tx);
            }
        });
    }

    fn hide(&mut self) {
        self.open = false;
        // A closed list asks nothing. Rune would still build the question and give it the next key.
        self.over = None;
        self.shown = None;
        if self.needs_full_list.replace(false) {
            tell(ToTray::Ready);
        }
        #[cfg(target_os = "macos")]
        self.interaction.borrow_mut().take();
        #[cfg(windows)]
        let retained = self.clean_surface.get_mut().as_ref().map(|clean| (clean.rect, clean.scale_bits));
        #[cfg(windows)]
        if let Some((rect, scale_bits)) = retained
            && windows::hide_retained()
        {
            if self.query.text.is_empty()
                && self.picked == 0
                && self.marked.is_empty()
                && !self.pointing
                && self.dragged_from.is_none()
                && self.all_first_page_previews_ready(f32::from_bits(scale_bits))
                && let Some((work, scale)) = windows::display_for_rect(rect)
                && (scale as f32).to_bits() == scale_bits
            {
                windows::arm_fast_reveal(windows::FastRevealState {
                    rect,
                    work,
                    scale,
                    at_cursor: self.panel.settings.at_cursor,
                    settings_size: self.panel.settings.size,
                    valid_until_ms: first_page_next_age_tick_ms(&self.index, self.size.get().1, now_ms()),
                });
            } else {
                windows::disarm_fast_reveal();
            }
            // Keep already-decoded first-page thumbnails for the retained layered surface; cancel
            // only in-flight decodes.
            let previews = self.previews.get_mut();
            let mut cancelled = Vec::new();
            previews.retain(|asked| {
                if asked.picture.is_some() {
                    true
                } else {
                    cancelled.push(asked.request.hash);
                    false
                }
            });
            if !cancelled.is_empty() {
                tell(ToTray::CancelPreviews(cancelled));
            }
        } else {
            windows::disarm_fast_reveal();
            (self.close)();
            // Drop the pixels and stop decoding rows that will never use them.
            self.drop_previews();
        }
        #[cfg(target_os = "macos")]
        {
            (self.close)();
            if self.clean_surface.get_mut().is_some() {
                // Keep already-decoded first-page thumbnails so the hidden launcher frame keeps
                // them painted in its CALayer for zero-redraw cached reveals.
                let previews = self.previews.get_mut();
                let mut cancelled = Vec::new();
                previews.retain(|asked| {
                    if asked.picture.is_some() {
                        true
                    } else {
                        cancelled.push(asked.request.hash);
                        false
                    }
                });
                if !cancelled.is_empty() {
                    tell(ToTray::CancelPreviews(cancelled));
                }
            } else {
                self.drop_previews();
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            (self.close)();
            // Drop the pixels and stop decoding rows that will never use them.
            self.drop_previews();
        }
        // Only now, as a drag passes through hundreds of sizes.
        if let Some(before) = self.dragged_from.take() {
            let size = size_after(self.panel.settings.size, before, self.size.get());
            if size != self.panel.settings.size {
                self.panel.settings.size = size;
                tell(ToTray::Settings(self.panel.settings.clone()));
            }
        }
        self.rest();
    }

    fn drop_previews(&self) {
        let mut previews = self.previews.borrow_mut();
        if !previews.is_empty() {
            tell(ToTray::CancelPreviews(previews.drain(..).map(|asked| asked.request.hash).collect()));
        }
    }

    fn rest(&self) {
        if !self.open && self.settings_window.is_none() && let Some(idle) = &self.idle {
            // Only this process knows how long the user suspended delete prompts.
            let paused = self.pause.0.map_or(Duration::ZERO, |end| end.saturating_duration_since(Instant::now()));
            idle.timer.send((idle.shows, Idle::KEEP.max(paused))).ok();
        }
    }

    fn search(&mut self) {
        if self.index.filter(&self.query.text) {
            self.rows_changed();
        }
    }

    fn rows_changed(&mut self) {
        self.found_version += 1;
        self.picked = self.picked.min(self.index.matches().len().saturating_sub(1));
    }

    fn row(&self, at: usize) -> Row<'_> {
        self.index.row(self.index.matches()[at])
    }

    fn hash(&self, at: usize) -> u64 {
        self.index.hash(self.index.matches()[at])
    }

    fn time(&self, at: usize) -> u64 {
        self.index.time(self.index.matches()[at])
    }

    fn row_key(&self, at: usize) -> String {
        row_key(self.hash(at), self.time(at))
    }

    fn height(&self, at: usize) -> f32 {
        row_height(self.index.kind(self.index.matches()[at]))
    }

    fn move_to(&mut self, at: usize, tx: &mut Tx) {
        // Even the last row should disappear at once when deleted.
        tx.instant();
        if self.index.matches().is_empty() {
            return;
        }
        self.picked = at.min(self.index.matches().len() - 1);
        if self.picked == 0 {
            // An absolute offset makes Rune measure every row. The list can
            // receive a new first clip before the frame, so anchor its contents.
            tx.scroll_key_to("rows", 0.0);
        } else {
            tx.scroll_into_view(self.row_key(self.picked));
        }
    }

    /// The row that a window's height of rows away is, going through `rows`.
    fn page_from(&self, rows: impl Iterator<Item = usize>) -> usize {
        // What is left for the rows under the field and a line.
        let mut left = self.size.get().1 - FIELD_HEIGHT - 1.0 - self.height(self.picked);
        let mut rows = rows.peekable();
        let first = rows.peek().copied();
        rows.take_while(|&at| {
            left -= self.height(at);
            left >= 0.0
        })
        .last()
        .or(first)
        .unwrap_or(self.picked)
    }

    fn pick(&mut self, hashes: Vec<u64>, plain: bool) {
        // First, so that the window the user came from is in front again when the tray pastes.
        self.hide();
        tell(ToTray::Pick { hashes, plain, into: self.into });
    }

    /// The marked clips, or the highlighted one when none is marked.
    fn pick_chosen(&mut self, plain: bool) {
        if !self.marked.is_empty() {
            self.pick(self.marked.clone(), plain);
        } else if !self.index.matches().is_empty() {
            self.pick(vec![self.hash(self.picked)], plain);
        }
    }

    /// Pastes matching row `slot` (0..9) directly, ignoring any unrelated marked rows.
    fn pick_slot(&mut self, slot: usize, plain: bool) {
        if let Some(hash) = quick_paste::target_hash(&self.index, slot) {
            self.pick(vec![hash], plain);
        }
    }

    fn mark(&mut self, hash: u64) {
        match self.marked.iter().position(|&marked| marked == hash) {
            Some(at) => _ = self.marked.remove(at),
            None => self.marked.push(hash),
        }
    }

    fn mark_picked(&mut self, tx: &mut Tx) {
        if !self.index.matches().is_empty() {
            self.mark(self.hash(self.picked));
            self.move_to(self.picked + 1, tx);
        }
    }

    /// Deletes clips, or asks first.
    fn delete(&mut self, hashes: Vec<u64>, tx: &mut Tx) {
        if hashes.is_empty() {
            return;
        }
        if !self.panel.settings.ask_delete || self.pause.runs(Instant::now()) {
            return self.remove(hashes, tx);
        }
        let only = match hashes.as_slice() {
            [hash] => (0..self.index.matches().len()).find(|&at| self.hash(at) == *hash),
            _ => None,
        };
        let preview = only.map(|at| {
            let row = self.row(at);
            let (label, detail) = describe(&row);
            if row.kind == Kind::Image { format!("{label}, {detail}") } else { label.to_owned() }
        });
        self.over = Some(Over::Delete { hashes, preview, pause: false });
    }

    /// The marked clips, or the highlighted one when none is marked.
    fn delete_chosen(&mut self, tx: &mut Tx) {
        let picked = (self.picked..self.index.matches().len()).take(1).map(|at| self.hash(at));
        let hashes = if self.marked.is_empty() { picked.collect() } else { self.marked.clone() };
        self.delete(hashes, tx);
    }

    fn remove(&mut self, mut hashes: Vec<u64>, tx: &mut Tx) {
        // Deletion ignores mark order. Sort once so each row can look up its hash.
        hashes.sort_unstable();
        let keep = |hash| hashes.binary_search(&hash).is_err();
        let picked = self.index.matches().get(self.picked).map(|&at| {
            let before = self.index.matches()[..self.picked]
                .iter()
                .filter(|&&row| keep(self.index.hash(row)))
                .count();
            (before, keep(self.index.hash(at)))
        });
        // The marked ones are deleted even when the query hides every row.
        self.index.retain(keep);
        self.marked.retain(|&hash| keep(hash));
        // Two presses of one frame can name the same clip. The second one must not reach a copy made since.
        let mut repeated: Vec<u64> = self.removing.iter().copied().filter(|&hash| !keep(hash)).collect();
        if !repeated.is_empty() {
            repeated.sort_unstable();
            hashes.retain(|hash| repeated.binary_search(hash).is_err());
        }
        if !hashes.is_empty() {
            self.removing.extend(&hashes);
            tell(ToTray::Change { hashes, change: Change::Remove });
        }
        self.rows_changed();
        // Relative order stays intact. Keep the highlight or move to the row that took its place.
        if let Some((at, kept)) = picked {
            if kept {
                self.picked = at;
            } else {
                self.move_to(at, tx);
            }
        }
    }

    /// Closes what lies over the list. The keyboard goes back to the search field.
    fn close_over(&mut self) {
        self.over = None;
        self.query.focused = true;
    }

    fn open_preview(&mut self, scale: f32) {
        if self.index.matches().is_empty() {
            return;
        }
        let Row { hash, kind, .. } = self.row(self.picked);
        let fit = inspect::image_fit(self.size.get(), scale);
        self.over = Some(Over::Preview(preview::PreviewOverlay::loading(hash, kind)));
        tell(ToTray::Inspect(InspectRequest { hash, fit }));
    }

    fn step_preview(&mut self, delta: isize, tx: &mut Tx) {
        let len = self.index.matches().len();
        if len == 0 {
            return;
        }
        let target = if delta < 0 { self.picked.saturating_sub(1) } else { (self.picked + 1).min(len - 1) };
        if target == self.picked {
            return;
        }
        self.move_to(target, tx);
        self.open_preview(tx.scale());
        tx.scroll_to_instant(preview::BODY_KEY, 0.0, 0.0);
    }

    fn pick_previewed(&mut self, plain: bool) {
        let Some(Over::Preview(overlay)) = &self.over else { return };
        if overlay.is_missing() {
            return;
        }
        let hash = overlay.hash;
        self.pick(vec![hash], plain);
    }

    fn confirm_delete(&mut self, tx: &mut Tx) {
        if let Some(Over::Delete { hashes, pause, .. }) = self.over.take() {
            if pause {
                self.pause.start(Instant::now());
            }
            self.remove(hashes, tx);
        }
        self.close_over();
    }

    fn turn_pause(&mut self) {
        if let Some(Over::Delete { pause, .. }) = &mut self.over {
            *pause = !*pause;
        }
    }

    fn pin_picked(&mut self) {
        if !self.index.matches().is_empty() {
            let Row { hash, pinned, .. } = self.row(self.picked);
            pin(hash, pinned);
        }
    }

    /// The pointer is at a place on the row of a clip.
    fn point(&mut self, hash: u64, event: PointerEvent, tx: &mut Tx) {
        let at = (event.window_x, event.window_y);
        let moved = self.pointer.replace(at).is_some_and(|before| before != at);
        if self.under == Some(hash) && (self.pointing || !moved) {
            return tx.live_only();
        }
        self.under = Some(hash);
        self.pointing |= moved;
    }

    /// A row came under the pointer or left it, which also happens when the wheel moves the list.
    fn enter(&mut self, hash: u64, inside: bool, tx: &mut Tx) {
        if inside {
            self.under = Some(hash);
        } else if self.under == Some(hash) {
            self.under = None;
        }
        if !self.pointing {
            tx.live_only();
        }
    }

    /// From here on the system moves the edge with the pointer, until the button is let go.
    fn resize(&mut self, edge: ResizeEdge, drag: &Drag, tx: &mut Tx) {
        if drag.phase == Phase::Down {
            #[cfg(any(windows, target_os = "macos"))]
            {
                *self.clean_surface.get_mut() = None;
            }
            self.dragged_from.get_or_insert(self.size.get());
            self.edge_taken = Some(Instant::now());
            tx.drag_resize_window(edge);
        }
    }

    /// The list closes when the keyboard goes to another window. GNOME only takes it for as long as it moves
    /// an edge, and gives it back.
    fn lost_keyboard(&mut self) {
        let moves_edge = self.edge_taken.is_some_and(|at| at.elapsed() < Duration::from_millis(500));
        if self.open && !(cfg!(target_os = "linux") && moves_edge) {
            self.hide();
        }
    }

    fn key(&mut self, press: &KeyEvent, tx: &mut Tx) -> bool {
        // See while_open.
        if !self.open || self.over.is_some() {
            return true;
        }
        self.pointing = false;
        if let Some((slot, plain)) = quick_paste_slot(press, tx) {
            if !tx.key_repeat() {
                self.pick_slot(slot, plain);
            }
            return true;
        }
        match press.key {
            Key::Down => self.move_to(self.picked + 1, tx),
            Key::Up => self.move_to(self.picked.saturating_sub(1), tx),
            Key::PageDown if !self.index.matches().is_empty() => self.move_to(self.page_from(self.picked + 1..self.index.matches().len()), tx),
            Key::PageUp if !self.index.matches().is_empty() => self.move_to(self.page_from((0..self.picked).rev()), tx),
            Key::Escape => self.hide(),
            // It may still be held from the question before a delete, and would paste the next row.
            Key::Enter if tx.key_repeat() => {}
            Key::Enter if press.mods.shift => self.pick_chosen(true),
            Key::Function(3) if !press.mods.ctrl && !press.mods.alt && !press.mods.logo => {
                if !tx.key_repeat() {
                    self.open_preview(tx.scale());
                }
            }
            Key::Text(ref t)
                if t == " "
                    && !press.mods.ctrl
                    && !press.mods.alt
                    && !press.mods.logo
                    && self.query.text.is_empty()
                    && !self.query.is_composing()
                    && !self.index.matches().is_empty() =>
            {
                if !tx.key_repeat() {
                    self.open_preview(tx.scale());
                }
            }
            Key::Tab => self.mark_picked(tx),
            Key::Command('p') => self.pin_picked(),
            Key::Command(',') => tell(ToTray::OpenSettings),
            // They delete the selected search text first, which is up to the field.
            Key::Delete | Key::Backspace if !self.query.selected().is_empty() => return false,
            // Many laptops have no Delete key, so Shift+Backspace does the same.
            Key::Delete => self.delete_chosen(tx),
            Key::Backspace if press.mods.shift => self.delete_chosen(tx),
            _ => return false,
        }
        true
    }

    fn preview_request(&self, clip: Row<'_>, scale: f32) -> PreviewRequest {
        let (width, _) = self.size.get();
        // In steps, as a drag would ask for each preview hundreds of times.
        let side_by_side = (width / PREVIEW_ROOM).floor().max(1.0);
        let fit = ((PREVIEW.0 * side_by_side * scale) as u32, (PREVIEW.1 * scale) as u32);
        PreviewRequest { hash: clip.hash, time: clip.time, pinned: clip.pinned, fit }
    }

    /// The preview of a clip if it is here. If not, this asks the tray for it, once for each scaling and
    /// each width a preview can have. Until the answer comes, the one there was stays.
    fn preview(&self, clip: Row<'_>, scale: f32) -> Option<(Pixels, (u32, u32))> {
        let (_, height) = self.size.get();
        let request = self.preview_request(clip, scale);
        let mut previews = self.previews.borrow_mut();
        let before = previews.iter().position(|asked| asked.request.hash == clip.hash);
        if let Some(asked) = before.map(|at| &previews[at])
            && asked.request == request
        {
            return asked.picture.clone();
        }
        let picture = before.and_then(|at| previews.remove(at).picture);
        if previews.len() >= previews_max(height) {
            let evicted = previews.remove(0);
            tell(ToTray::CancelPreviews(vec![evicted.request.hash]));
        }
        previews.push(Asked { request, picture: picture.clone() });
        tell(ToTray::Preview(request));
        picture
    }

    /// Returns an already-decoded preview without requesting a new decode. Used on Windows and
    /// macOS when a hidden retained surface repaints for focus loss so thumbnails stay intact.
    #[cfg(any(windows, target_os = "macos"))]
    fn cached_preview(&self, clip: Row<'_>, scale: f32) -> Option<(Pixels, (u32, u32))> {
        let request = self.preview_request(clip, scale);
        self.previews
            .borrow()
            .iter()
            .find(|asked| asked.request == request)
            .and_then(|asked| asked.picture.clone())
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn all_first_page_previews_ready(&self, scale: f32) -> bool {
        let previews = self.previews.borrow();
        first_page(&self.index, self.size.get().1)
            .filter(|&(_, kind)| kind == Kind::Image)
            .all(|(at, _)| {
                let request = self.preview_request(self.index.row(at), scale);
                previews.iter().any(|asked| asked.request == request && asked.picture.is_some())
            })
    }

    #[cfg(target_os = "macos")]
    fn record_macos_surface(&self, env: rune::Env, scroll: Option<(f64, f64)>) {
        if !self.open {
            let mut slot = self.clean_surface.borrow_mut();
            if let Some(clean) = slot.as_ref()
                && (clean.dark != env.system_dark
                    || clean.scale_bits != env.scale.to_bits()
                    || clean.size != self.size.get()
                    || scroll.is_some_and(|(_, y)| y != 0.0))
            {
                *slot = None;
                drop(slot);
                self.drop_previews();
            }
            return;
        }
        let size = self.size.get();
        let clean = !self.needs_full_list.get()
            && self.query.text.is_empty()
            && self.picked == 0
            && self.marked.is_empty()
            && self.over.is_none()
            && !self.pointing
            && self.dragged_from.is_none_or(|before| before == size)
            && scroll.is_none_or(|(_, y)| y == 0.0)
            && self.all_first_page_previews_ready(env.scale);
        let next = clean.then(|| CleanSurface {
            pos: self.last_pos.get(),
            size,
            scale_bits: env.scale.to_bits(),
            dark: env.system_dark,
            found_version: self.found_version,
            stripes: self.panel.settings.stripes,
            pins_on_top: self.panel.settings.pins_on_top,
            ages: first_page_ages(&self.index, size.1, now_ms()),
        });
        *self.clean_surface.borrow_mut() = next;
    }

    #[cfg(target_os = "macos")]
    fn try_macos_fast_reveal(&self, spot: Option<Spot>, current_scale: f32) -> Option<(i32, i32, (f32, f32), bool)> {
        if self.needs_full_list.get() {
            return None;
        }
        let mut slot = self.clean_surface.borrow_mut();
        let clean = slot.as_mut()?;
        if !self.query.text.is_empty()
            || self.picked != 0
            || !self.marked.is_empty()
            || self.over.is_some()
            || self.pointing
            || self.dragged_from.is_some()
            || clean.found_version != self.found_version
            || clean.stripes != self.panel.settings.stripes
            || clean.pins_on_top != self.panel.settings.pins_on_top
            || clean.scale_bits != current_scale.to_bits()
        {
            return None;
        }
        let ([x, y, ..], size, _) = plan_placement(spot, &self.panel.settings)?;
        if clean.size != size || self.size.get() != size {
            return None;
        }
        if !self.all_first_page_previews_ready(current_scale) {
            return None;
        }
        if clean.ages != first_page_ages(&self.index, size.1, now_ms()) {
            return None;
        }
        let moved = clean.pos != Some((x, y));
        clean.pos = Some((x, y));
        self.last_pos.set(Some((x, y)));
        Some((x, y, size, moved))
    }

    #[cfg(windows)]
    fn record_windows_surface(&self, env: rune::Env, scroll: Option<(f64, f64)>) {
        if !self.open {
            let mut slot = self.clean_surface.borrow_mut();
            if let Some(clean) = slot.as_ref()
                && (clean.dark != env.system_dark
                    || clean.scale_bits != env.scale.to_bits()
                    || scroll.is_some_and(|(_, y)| y != 0.0))
            {
                *slot = None;
                windows::disarm_fast_reveal();
                drop(slot);
                self.drop_previews();
            }
            return;
        }
        let clean = windows::is_layered()
            && !self.needs_full_list.get()
            && self.query.text.is_empty()
            && self.picked == 0
            && self.marked.is_empty()
            && self.over.is_none()
            && !self.pointing
            && self.dragged_from.is_none()
            && scroll.is_none_or(|(_, y)| y == 0.0)
            && self.all_first_page_previews_ready(env.scale);
        let next = if clean && let Some(rect) = windows::window_rect() {
            Some(CleanSurface {
                rect,
                scale_bits: env.scale.to_bits(),
                dark: env.system_dark,
                found_version: self.found_version,
                stripes: self.panel.settings.stripes,
                pins_on_top: self.panel.settings.pins_on_top,
                ages: first_page_ages(&self.index, self.size.get().1, now_ms()),
            })
        } else {
            None
        };
        *self.clean_surface.borrow_mut() = next;
    }

    #[cfg(windows)]
    fn windows_clean_surface_matches(&self, current_scale: f32) -> bool {
        if !windows::is_layered() {
            return false;
        }
        let slot = self.clean_surface.borrow();
        let Some(clean) = slot.as_ref() else { return false };
        self.query.text.is_empty()
            && self.picked == 0
            && self.marked.is_empty()
            && self.over.is_none()
            && !self.pointing
            && self.dragged_from.is_none()
            && clean.found_version == self.found_version
            && clean.stripes == self.panel.settings.stripes
            && clean.pins_on_top == self.panel.settings.pins_on_top
            && clean.scale_bits == current_scale.to_bits()
            && self.all_first_page_previews_ready(current_scale)
    }

    #[cfg(windows)]
    fn try_windows_fast_reveal(&self, spot: Option<Spot>, current_scale: f32) -> Option<(i32, i32, bool)> {
        if !windows::is_layered() {
            return None;
        }
        let slot = self.clean_surface.borrow();
        let clean = slot.as_ref()?;
        if !self.query.text.is_empty()
            || self.picked != 0
            || !self.marked.is_empty()
            || self.over.is_some()
            || self.pointing
            || self.dragged_from.is_some()
            || clean.found_version != self.found_version
            || clean.stripes != self.panel.settings.stripes
            || clean.pins_on_top != self.panel.settings.pins_on_top
            || clean.scale_bits != current_scale.to_bits()
        {
            return None;
        }
        let ([x, y, width, height], size, scale) = plan_placement(spot, &self.panel.settings)?;
        let current = windows::window_rect()?;
        if current[2] != width
            || current[3] != height
            || clean.rect[2] != width
            || clean.rect[3] != height
            || clean.scale_bits != (scale as f32).to_bits()
        {
            return None;
        }
        if !self.all_first_page_previews_ready(current_scale) {
            return None;
        }
        if clean.ages != first_page_ages(&self.index, size.1, now_ms()) {
            return None;
        }
        let moved = current[0] != x || current[1] != y;
        Some((x, y, moved))
    }
}

/// Matches `Ctrl+1..9` / `Ctrl+Shift+1..9` (or `Cmd+...` on macOS) across keyboard layouts via
/// Rune's `Chord::matches_tx`, which checks logical characters, layout base keys, and physical
/// digit keys while rejecting Alt/AltGr/Super combinations.
fn quick_paste_slot(press: &KeyEvent, tx: &Tx) -> Option<(usize, bool)> {
    if !press.mods.primary() || tx.key_modifier_state().alt_graph() {
        return None;
    }
    let plain = press.mods.shift;
    quick_paste::DIGITS
        .iter()
        .position(|&digit| {
            let chord = Chord::new(ChordKey::Char(digit)).with(ChordMod::Primary);
            let chord = if plain { chord.with(ChordMod::Shift) } else { chord };
            chord.matches_tx(press, tx)
        })
        .map(|slot| (slot, plain))
}

#[cfg(test)]
thread_local! {
    static TEST_PIPE: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

/// When this fails the tray is gone, and the closed pipe ends this process too.
fn tell(message: ToTray) {
    #[cfg(test)]
    if TEST_PIPE.with(|pipe| {
        if let Some(bytes) = pipe.borrow_mut().as_mut() {
            message.send(bytes).ok();
            true
        } else {
            false
        }
    }) {
        return;
    }
    message.send(&mut std::io::stdout().lock()).ok();
}

/// Pins a clip, or takes the pin off.
fn pin(hash: u64, pinned: bool) {
    tell(ToTray::Change { hashes: vec![hash], change: if pinned { Change::Unpin } else { Change::Pin } });
}

/// Keep every mounted image, including a partial row at either end. Otherwise
/// layout can evict a thumbnail and ask for it again on the very next frame.
fn previews_max(height: f32) -> usize {
    let mounted = (height - FIELD_HEIGHT) * (1.0 + 2.0 * OVERSCAN);
    (mounted / PICTURE_ROW_HEIGHT).ceil() as usize + 2
}

/// The size to keep after a drag. A side that the user left alone may be shorter only because the screen
/// is, so it stays as it was.
fn size_after(kept: (u16, u16), before: (f32, f32), now: (f32, f32)) -> (u16, u16) {
    let side = |kept: u16, before: f32, now: f32, min: u16| {
        if now == before || !now.is_finite() {
            kept.max(min)
        } else {
            (now.round().clamp(f32::from(min), f32::from(u16::MAX)) as u16).max(min)
        }
    };
    (side(kept.0, before.0, now.0, SIZE_MIN.0), side(kept.1, before.1, now.1, SIZE_MIN.1))
}

/// The letters of a row's key that say which clip it is. The rest say which copy of it.
const CLIP: usize = 11;

/// The clip's hash and time, both in full and with six bits to a letter. A clip that is copied again is
/// a new row to Rune, so the rows in view stay. Two clips can have the same time after the list was
/// rebuilt from the files. This is the longest key that Rune keeps without allocating, and no letter
/// here means something in its paths.
fn with_row_key<T>(hash: u64, time: u64, read: impl FnOnce(&str) -> T) -> T {
    const LETTERS: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz-_";
    let key: [u8; 2 * CLIP] = std::array::from_fn(|at| {
        let half = if at < CLIP { hash } else { time };
        LETTERS[(half >> (6 * (at % CLIP)) & 63) as usize]
    });
    read(str::from_utf8(&key).expect("the letters are ASCII"))
}

fn row_key(hash: u64, time: u64) -> String {
    with_row_key(hash, time, str::to_owned)
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |now| now.as_millis() as u64)
}

#[cfg(any(windows, target_os = "macos", test))]
fn age_bucket(time: u64, now: u64) -> u64 {
    let minutes = now.saturating_sub(time) / 60_000;
    let days = minutes / (24 * 60);
    match (minutes, days) {
        (0, _) => 0,
        (..60, _) => minutes,
        (_, 0) => 60 + minutes / 60,
        _ => 100 + days,
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn first_page_ages(index: &Index, height: f32, now: u64) -> Vec<(u64, u64)> {
    first_page(index, height)
        .map(|(at, _)| {
            let row = index.row(at);
            (row.hash, age_bucket(row.time, now))
        })
        .collect()
}

/// Earliest epoch millisecond at which `age_bucket(time, t)` differs from `age_bucket(time, now)`.
#[cfg(any(windows, test))]
fn next_age_tick_ms(time: u64, now: u64) -> u64 {
    let minutes = now.saturating_sub(time) / 60_000;
    let days = minutes / (24 * 60);
    match (minutes, days) {
        (..60, _) => time.saturating_add((minutes + 1).saturating_mul(60_000)),
        (_, 0) => time.saturating_add((minutes / 60 + 1).saturating_mul(3_600_000)),
        _ => time.saturating_add((days + 1).saturating_mul(86_400_000)),
    }
}

#[cfg(windows)]
fn first_page_next_age_tick_ms(index: &Index, height: f32, now: u64) -> u64 {
    first_page(index, height)
        .map(|(at, _)| next_age_tick_ms(index.row(at).time, now))
        .min()
        .unwrap_or(u64::MAX)
}

/// How long ago, short enough for its column.
fn age(time: u64, now: u64) -> String {
    let minutes = now.saturating_sub(time) / 60_000;
    let days = minutes / (24 * 60);
    match (minutes, days) {
        (0, _) => "now".into(),
        (..60, _) => format!("{minutes} min"),
        (_, 0) => format!("{} h", minutes / 60),
        (_, 1) => "1 day".into(),
        _ => format!("{days} days"),
    }
}

fn view(s: &History, cx: &mut Cx<History>) -> El {
    let (width, height) = cx.window_size();
    s.size.set((width, height));
    let dark = cx.system_dark();
    let colours = colours(dark);
    // Light on dark and dark on light.
    cx.help_look(
        HelpLook::system(dark)
            .fill(colours.text)
            .ink(colours.ground)
            .ring(0.0, colours.edge)
            .radius(8.0)
            .padding(8.0, 4.0)
            .font(TextStyle::new(12.0, 500.0).lh(16.0))
            .keycaps(colours.ground, colours.text, KEYS, false)
            .keycap_shape(16.0, 4.0, 4.0, 2.0, 6.0)
            .shadows([Shadow { x: 0.0, y: 2.0, blur: 6.0, spread: 0.0, color: Color::BLACK.alpha(0.27), inset: false }]),
    );
    let top = row()
        .h(FIELD_HEIGHT)
        .w_full()
        .pl(16.0)
        .pr(8.0)
        .gap(2.0)
        .center_y()
        .child(field(s, &colours))
        .child(button(&KEYBOARD_ICON, 32.0, "Keyboard shortcuts", "", colours.text, &colours).on_press(while_open(|s, _| s.over = Some(Over::Shortcuts))))
        .child(button(&SETTINGS_ICON, 32.0, "Settings", KEY.settings, colours.text, &colours).on_press(while_open(|_, _| tell(ToTray::OpenSettings))));
    let window = col()
        .size(width, height)
        .fill(colours.ground)
        .motion(Spring::NONE)
        // The keyboard stays in the search field after a press beside it. Without it, no key would
        // work any more, not even Escape. Rune only asks an element that takes presses, so empty space
        // needs a handler, which has nothing to do.
        .preserve_focus_on_press(true)
        .on_background_press(|_: &mut History| {})
        .child(top)
        .child(el().h(1.0).w_full().fill(colours.line))
        .child(list(s, cx));
    let scale = cx.env().scale;
    let panel = s.over.as_ref().map(|over| match over {
        Over::Shortcuts => shortcuts(s, &colours),
        Over::Delete { hashes, preview, pause } => question(hashes.len(), preview.as_deref(), *pause, &colours),
        Over::Preview(overlay) => preview::panel(s, overlay, &colours, scale),
    });
    let whole = || el().absolute(0.0, 0.0).size(width, height);
    let dimmed = panel.map(|panel| whole().key("over").center().fill(Color::BLACK.alpha(0.55)).child(panel));
    // Cover the rows at the edges without making the CPU painter visit the whole window
    // for a transparent border. Snap like Rune and blend each corner only once.
    let edge = rune::runtime::paint::state::pixel_snap::line_width(scale) / scale;
    let strip = |x, y, w, h| el().absolute(x, y).size(w, h).fill(colours.edge).inert();
    window.children(dimmed).children([
        strip(0.0, 0.0, width, edge),
        strip(0.0, height - edge, width, edge),
        strip(0.0, edge, edge, height - 2.0 * edge),
        strip(width - edge, edge, edge, height - 2.0 * edge),
    ]).children(grips(width, height))
}

/// Along the edges, over all else. Nobody sees them, but the pointer changes there. While a panel is
/// open, a press on them closes it, as anywhere beside it.
fn grips(width: f32, height: f32) -> [El; 8] {
    let (right, bottom) = (width - GRIP, height - GRIP);
    let grip = |edge, name, x, y, width, height, cursor| {
        el().key(name)
            .absolute(x, y)
            .size(width, height)
            .cursor(cursor)
            .a11y_hidden()
            .on_drag(move |s: &mut History, drag, tx| s.resize(edge, drag, tx))
    };
    use {Cursor::*, ResizeEdge::*};
    let corner = |edge, name, x: f32, y: f32, cursor| {
        grip(edge, name, x.min(width - CORNER), y.min(height - CORNER), CORNER, CORNER, cursor)
    };
    [
        grip(North, "north", 0.0, 0.0, width, GRIP, ResizeNs),
        grip(South, "south", 0.0, bottom, width, GRIP, ResizeNs),
        grip(West, "west", 0.0, 0.0, GRIP, height, ResizeEw),
        grip(East, "east", right, 0.0, GRIP, height, ResizeEw),
        corner(NorthWest, "north-west", 0.0, 0.0, ResizeNwse),
        corner(NorthEast, "north-east", right, 0.0, ResizeNesw),
        corner(SouthWest, "south-west", 0.0, bottom, ResizeNesw),
        corner(SouthEast, "south-east", right, bottom, ResizeNwse),
    ]
}

/// Rune hands on all that waits in one frame. So a key or a press can still come after the one that closed the
/// list, and is for nobody. This is for what can be pressed on the list, and History::key does the same.
fn while_open(act: impl Fn(&mut History, &mut Tx) + 'static) -> impl Fn(&mut History, &mut Tx) + 'static {
    move |s, tx| {
        if s.open {
            act(s, tx);
        }
    }
}

/// An icon that can be pressed. Its tooltip says what it does, and which key does the same.
fn button(shows: &'static Icon, size: f32, name: &str, key: &str, ink: Color, colours: &Colours) -> El {
    row()
        .key(name)
        .role("button")
        .label(name)
        .help(name)
        .help_keys([key])
        .size(size, size)
        .center()
        .radius(8.0)
        .hover_fill(colours.hover)
        .child(icon(shows, 16.0).color(ink))
}

/// What Enter does, and what it does with Shift.
fn picks(s: &History) -> (&'static str, &'static str) {
    if s.panel.settings.paste { ("Paste", "Paste without formatting") } else { ("Copy", "Copy without formatting") }
}

/// A panel over the dimmed list. Escape or a click beside it closes it.
fn panel(title: &str, space: f32, colours: &Colours) -> El {
    col()
        .key("panel")
        .role("dialog")
        .label(title)
        .modal(true, History::close_over)
        .w(320.0)
        .px(20.0)
        .py(16.0)
        .radius(12.0)
        .fill(colours.ground)
        .border(1.0, colours.edge)
        .shadow(12.0, 36.0, Color::BLACK.alpha(0.4))
        .child(row().pb(space).child(text(title).font(TextStyle::new(14.0, 600.0).lh(20.0)).color(colours.text)))
}

/// All keys. A click on it closes it too.
fn shortcuts(s: &History, colours: &Colours) -> El {
    let (pick, plain) = picks(s);
    let (quick, quick_plain) = quick_paste::shortcut_labels(s.panel.settings.paste);
    let mut panel = panel("Keyboard shortcuts", 6.0, colours).py(12.0).on_press(History::close_over);
    for (what, key) in [
        (pick, KEY.pick),
        (plain, KEY.pick_plain),
        (quick, KEY.quick_pick),
        (quick_plain, KEY.quick_pick_plain),
        ("Preview", KEY.preview),
        ("Select several", KEY.mark),
        ("Pin", KEY.pin),
        ("Delete", KEY.delete),
        ("Settings", KEY.settings),
    ] {
        // A screen reader hears both together, so it must not hear them again one by one.
        let line = row().role("group").label(format!("{what}, {key}")).h(20.0).w_full().center_y();
        let what = text(what).font(PANEL.lh(20.0)).color(colours.text).grow(1.0).a11y_hidden();
        panel = panel.child(line.child(what).child(text(key).font(KEYS).color(colours.subtle).a11y_hidden()));
    }
    panel
}

/// Only what it looks like. What it is in can be pressed.
fn checkbox(on: bool, colours: &Colours) -> El {
    let checkbox = row().size(16.0, 16.0).radius(4.0);
    if on {
        checkbox.fill(colours.accent).child(icon(&TICK_ICON, 16.0).color(colours.knob_on))
    } else {
        checkbox.border(1.0, colours.quiet)
    }
}

/// Always there while there is something to scroll to. It draws 6 pixels, 4 from the edges.
fn scroll_bar(colours: &Colours) -> ScrollBarStyle {
    ScrollBarStyle::native(colours.off, colours.quiet).inside().always_visible().webkit_parts(14.0, 4.0, 0.0)
}

/// Asks whether to delete. Enter does it, wherever the keyboard is, except on Cancel. Rune presses
/// what has the keyboard with Space alone.
fn question(count: usize, preview: Option<&str>, pause: bool, colours: &Colours) -> El {
    let title = if count == 1 { "Delete this item?".to_owned() } else { format!("Delete {count} items?") };
    let mut panel = panel(&title, if preview.is_some() { 4.0 } else { 10.0 }, colours).on_key_preview(
        |s: &mut History, press: &KeyEvent, tx: &mut Tx| {
            let enter = press.key == Key::Enter;
            if enter && !tx.key_repeat() {
                if tx.focused() == Some("cancel") { s.close_over() } else { s.confirm_delete(tx) }
            }
            enter
        },
    );
    if let Some(preview) = preview {
        panel = panel.child(row().w_full().pb(14.0).child(text(preview).font(PANEL).color(colours.subtle).truncate().grow(1.0)));
    }
    let again = "Don’t ask again for 10 minutes";
    let tick = row()
        .key("pause")
        .role("checkbox")
        .label(again)
        .checked(pause)
        .gap(8.0)
        .center_y()
        .radius(4.0)
        .focusable(true)
        .focus_ring(2.0, 2.0, colours.accent)
        .on_press(History::turn_pause)
        .child(checkbox(pause, colours))
        .child(text(again).font(PANEL).color(colours.text));
    let button = |key: &str, label: &str, ground: Color, ink: Color| {
        row()
            .key(key)
            .role("button")
            .label(label)
            .h(32.0)
            .px(14.0)
            .center_y()
            .radius(8.0)
            .fill(ground)
            .hover(colours.hover)
            .focusable(true)
            .focus_ring(2.0, 2.0, colours.accent)
            .child(text(label).font(TextStyle::new(13.0, 500.0).lh(20.0)).color(ink))
    };
    let cancel = button("cancel", "Cancel", colours.raised, colours.text).on_press(History::close_over);
    let delete = button("delete", "Delete", colours.picked, colours.on_picked).autofocus().on_press(History::confirm_delete);
    // The row keeps the ring of the checkbox as wide as what is in it.
    panel.child(row().child(tick)).child(row().w_full().pt(16.0).gap(8.0).justify_end().child(cancel).child(delete))
}

fn field(s: &History, colours: &Colours) -> El {
    let field = text_input(&s.query, FIELD)
        .key("query")
        .label("Search")
        .single_line()
        .grow(1.0)
        .color(colours.text)
        .placeholder("Search", colours.quiet)
        .caret(colours.accent, colours.accent.alpha(0.3))
        .on_edit(|s: &mut History| &mut s.query)
        .on_input_key(|s: &mut History, press: &KeyEvent, tx: &mut Tx| s.key(press, tx))
        .on_input_change(|s: &mut History, tx: &mut Tx| {
            s.search();
            s.move_to(0, tx);
            tx.request_urgent_frame();
        })
        .on_submit(|s: &mut History, _: &mut Tx| s.pick_chosen(false));
    // The keyboard stays in the field while the arrows move in the list. This tells a screen reader
    // which row that is.
    if s.index.matches().is_empty() { field } else { field.active_descendant(s.row_key(s.picked)) }
}

fn list(s: &History, cx: &mut Cx<History>) -> El {
    let (dark, scale) = (cx.system_dark(), cx.env().scale);
    if s.index.matches().is_empty() {
        let quiet = |line: &str| text(line).font(TEXT).color(colours(dark).quiet);
        let empty = col().grow(1.0).w_full().center().gap(4.0);
        return if s.query.text.is_empty() {
            let opens = (!s.panel.hotkey_by_desktop).then(|| format!("{} opens this list", s.panel.settings.hotkey.shown()));
            empty.child(quiet("Nothing copied yet")).children(opens.map(|opens| quiet(&opens)))
        } else {
            empty.child(quiet("No matches"))
        };
    }
    let count = s.index.matches().len();
    let now = now_ms();
    let rows = col()
        .key("rows")
        // Snap the rows together so the CPU painter can draw text and fills at whole pixels.
        .paint_contained_self()
        .role("listbox")
        .label("History")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_key_with(
            count, ROW_HEIGHT,
            |s: &History, at, emit| with_row_key(s.hash(at), s.time(at), emit),
            move |s: &History, at| clip_row(s, at, &colours(dark), scale, now),
        )
        .virtual_overscan(OVERSCAN, 0.1)
        // Navigation, thumbnail replies and searches that keep every match
        // leave the order and heights intact.
        // Rune can skip rebuilding every key in the history on those frames.
        .virtual_rows_version(s.found_version)
        .virtual_row_heights(|s: &History, at| s.height(at))
        .virtual_row_heights_version(s.found_version)
        // Only the rows in view exist, and this says which of how many they are.
        .virtual_row_set_pos(move |at| Some((at + 1, Some(count))));
    // At the top with the first row highlighted, a clip that arrives shows at once.
    let rows = if s.picked == 0 { rows.scroll_anchor_off_top() } else { rows };
    col().key("list").grow(1.0).w_full().scroll(ScrollSpec { stick_bottom: false }).child(rows).scroll_bar_styled(scroll_bar(&colours(dark)))
}

fn row_height(kind: Kind) -> f32 {
    if kind == Kind::Image { PICTURE_ROW_HEIGHT } else { ROW_HEIGHT }
}

/// Include the last row even if only part of it fits.
fn first_page(index: &Index, height: f32) -> impl Iterator<Item = (u32, Kind)> {
    let room = height - FIELD_HEIGHT - 1.0;
    index.matches().iter().scan(room, |left, &at| {
        if *left <= 0.0 { return None }
        let kind = index.kind(at);
        *left -= row_height(kind);
        Some((at, kind))
    })
}

fn font_sample(index: &Index, height: f32) -> String {
    let mut sample = String::new();
    for (at, kind) in first_page(index, height) {
        if kind == Kind::Image { continue }
        let label = describe(&index.row(at)).0;
        if !label.is_ascii() {
            sample.push_str(label);
            sample.push('\n');
        }
    }
    sample
}

/// Rune's idle text preparation waits for a first frame. A worker makes
/// the system load the same fonts before that.
fn prepare_fonts(sample: String) {
    if sample.is_empty() { return }
    std::thread::spawn(move || {
        let mut text = rune::text::TextSystem::for_window(FONTS, ("Inter", "ui-monospace"));
        #[cfg(target_os = "macos")]
        text.set_script_fallback(*b"Hani", HAN_FONT);
        // Shaping alone leaves glyph outlines and colour strikes on disk.
        let mut glyphs = Vec::new();
        for label in sample.lines() {
            glyphs.clear();
            text.glyphs(label, TEXT, 1.0, [0.0, 0.0], &mut glyphs);
        }
        #[cfg(windows)]
        windows::prefetch_mapped_fonts();
    });
}

/// A 14×14 rounded color swatch for standalone hex color clips.
///
/// Semi-transparent colors composite in sRGB over `colours.ground_srgb` so alpha stays legible
/// even on a highlighted row and matches macOS and CSS compositing.
fn color_swatch(rgba: [u8; 4], picked: bool, colours: &Colours) -> El {
    let [r, g, b] = clept::color::composite_over_srgb(rgba, colours.ground_srgb);
    let border = if picked { colours.on_picked.alpha(0.35) } else { colours.edge };
    el().size(14.0, 14.0).radius(3.0).fill(Color::srgb_u8(r, g, b)).border(1.0, border)
}

/// What a clip is called, and what more there is to say when that is not its whole text.
fn describe<'a>(clip: &Row<'a>) -> (&'a str, String) {
    match clip.kind {
        Kind::Text => (clip.preview, String::new()),
        Kind::Image => ("Image", format!("{} × {}", clip.size.0, clip.size.1)),
        // The names, which end where the paths start (src/win/formats.rs).
        Kind::Files => (clip.preview.split('/').next().unwrap_or_default().trim_end(), match clip.size.0 {
            1 => "1 file".into(),
            count => format!("{count} files"),
        }),
    }
}

fn clip_row(s: &History, at: usize, colours: &Colours, scale: f32, now: u64) -> El {
    let clip = s.row(at);
    let hash = clip.hash;
    let picked = at == s.picked;
    let pointed = s.pointing && s.under == Some(hash);
    let (fill, ink, quiet, hint) = if picked {
        (colours.picked, colours.on_picked, colours.on_picked_quiet, colours.on_picked_hint)
    } else {
        let striped = s.panel.settings.stripes && at.is_multiple_of(2);
        let fill = if pointed { colours.hover } else if striped { colours.stripe } else { Color::TRANSPARENT };
        (fill, colours.text, colours.quiet, colours.hint)
    };
    let (label, detail) = describe(&clip);
    let marked = s.marked.iter().position(|&marked| marked == hash).map(|place| place + 1);

    let mut spoken = label.to_owned();
    if !detail.is_empty() {
        spoken += &format!(", {detail}");
    }
    if clip.pinned {
        spoken += ", pinned";
    }
    if let Some(place) = marked {
        spoken += &format!(", marked {place}");
    }
    let mut line = row()
        .role("option")
        .label(spoken)
        .a11y_selected(picked)
        .h(s.height(at))
        .w_full()
        .px(16.0)
        .gap(12.0)
        .center_y()
        .fill(fill)
        .on_pointer_move_local(move |s: &mut History, event, tx| s.point(hash, event, tx))
        .on_hover_change(move |s: &mut History, inside, tx| s.enter(hash, inside, tx))
        .on_press(while_open(move |s, _| s.pick(vec![hash], false)))
        .on_press_with(Mods::SHIFT, while_open(move |s, _| s.pick(vec![hash], true)))
        .on_press_with(Mods::CMD, while_open(move |s, _| s.mark(hash)));
    if clip.kind == Kind::Image {
        let picture = if s.open {
            s.preview(clip, scale)
        } else {
            #[cfg(any(windows, target_os = "macos"))]
            {
                s.cached_preview(clip, scale)
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            None
        };
        if let Some((pixels, size)) = picture {
            line = line.child(el().size(size.0 as f32 / scale, size.1 as f32 / scale).pixels(&pixels));
        }
    } else if clip.kind == Kind::Text
        && let Some(rgba) = clept::color::parse_hex_color(clip.preview)
    {
        line = line.child(color_swatch(rgba, picked, colours));
    }
    line = line.child(text(label).font(TEXT).color(ink).truncate().grow(1.0));
    let marked = marked.map(|place| text(place.to_string()).font(TextStyle::new(12.0, 600.0).lh(16.0)).color(ink));
    if pointed {
        // So the last icon ends where the ages do.
        return line.pr(10.0).children(marked).child(row_buttons(s, &clip, ink, colours));
    }
    if clip.pinned {
        line = line.child(icon(&PIN_ICON, 14.0).color(quiet));
    }
    if !detail.is_empty() {
        line = line.child(text(detail).font(NUMBERS).color(quiet));
    }
    let badge = marked.or_else(|| {
        quick_paste::row_label(at, s.marked.is_empty()).map(|digit| text(digit).font(NUMBERS).color(hint).a11y_hidden())
    });
    line.children(badge)
        .child(row().w(AGE_WIDTH).justify_end().child(text(age(clip.time, now)).font(NUMBERS).color(quiet)))
}

/// What the keys do to the highlighted row, for the row under the pointer.
fn row_buttons(s: &History, clip: &Row, ink: Color, colours: &Colours) -> El {
    let Row { hash, pinned, .. } = *clip;
    let button = |icon: &'static Icon, name: &str, key: &str| button(icon, 28.0, name, key, ink, colours);
    let plain = (clip.kind == Kind::Text).then(|| {
        button(&PLAIN_TEXT_ICON, picks(s).1, KEY.pick_plain).on_press(while_open(move |s, _| s.pick(vec![hash], true)))
    });
    let pins = button(&PIN_ICON, if pinned { "Unpin" } else { "Pin" }, KEY.pin);
    let delete = button(&DELETE_ICON, "Delete", KEY.delete);
    row()
        .gap(2.0)
        .children(plain)
        .child(pins.on_press(while_open(move |_, _| pin(hash, pinned))))
        .child(delete.on_press(while_open(move |s, tx| s.delete(vec![hash], tx))))
}

fn plan_placement(spot: Option<Spot>, settings: &Settings) -> Option<([i32; 4], (f32, f32), f64)> {
    #[cfg(windows)]
    if let Some((work, scale)) = windows::display_for_spot(spot) {
        let rect = place(spot.filter(|_| settings.at_cursor), settings.size, work, scale);
        let points = |length: i32| (f64::from(length) / scale) as f32;
        return Some((rect, (points(rect[2]), points(rect[3])), scale));
    }
    let displays = rune::displays();
    let whole = |display: &Display| area(display, (display.position, display.size));
    let has = |display: &&Display, spot: Spot| {
        let ((left, top), (width, height)) = whole(display);
        let (x, y) = (spot.x - left, (spot.top + spot.bottom) / 2 - top);
        (0..width as i32).contains(&x) && (0..height as i32).contains(&y)
    };
    let under = displays.iter().find(|display| spot.is_some_and(|spot| has(display, spot)));
    let display = under.or(displays.iter().find(|display| display.primary))?;
    let scale = if cfg!(target_os = "macos") { 1.0 } else { display.scale };
    let rect = place(spot.filter(|_| settings.at_cursor), settings.size, area(display, display.work_area()), scale);
    let points = |length: i32| (f64::from(length) / scale) as f32;
    let size = (points(rect[2]), points(rect[3]));
    Some((rect, size, scale))
}

/// Moves the list to where the user types, and gives it its size. Only on the thread of the windows, as
/// no other can ask for the screens. Answers with that size.
fn put(list: &AppHandle<History>, s: &History, tx: &mut Tx, spot: Option<Spot>, settings: &Settings) -> Option<(f32, f32)> {
    let ([x, y, ..], size, _) = plan_placement(spot, settings)?;
    // On the first shortcut the window doesn't have a scale yet. Keep the
    // position in desktop pixels on X11 and Windows, and in points on the Mac.
    tx.resize_window_instant(size);
    #[cfg(target_os = "macos")]
    {
        s.last_pos.set(Some((x, y)));
        list.set_logical_position((x.into(), y.into()));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = s;
        list.set_position((x, y));
    }
    Some(size)
}

/// The left and top, and the width and height.
type Area = ((i32, i32), (u32, u32));

/// A part of a screen, given in pixels, in the units of a Spot. On macOS every screen counts pixels in its
/// own way, so that two can seem to overlap, and only their points lie beside each other.
fn area(display: &Display, pixels: Area) -> Area {
    if !cfg!(target_os = "macos") {
        return pixels;
    }
    let ((left, top), (width, height)) = pixels;
    let [screen_left, screen_top, ..] = display.native_bounds();
    let points = |length: f64| (length / display.scale).round();
    let from = |at: i32, screen_at: i32, start: f64| (start + points(f64::from(at - screen_at))) as i32;
    (
        (from(left, display.position.0, screen_left), from(top, display.position.1, screen_top)),
        (points(width.into()) as u32, points(height.into()) as u32),
    )
}

/// The left, top, width and height of the list, in the units of the spot: below the text, or above it when there is no
/// room, and always inside `work`, which is what the taskbar leaves of the screen. Without a `spot` it
/// is near the top.
fn place(spot: Option<Spot>, size: (u16, u16), work: Area, scale: f64) -> [i32; 4] {
    let scaled = |length: f64| (length * scale).round().clamp(0.0, f64::from(i32::MAX)) as i32;
    let ((left, top), (work_width, work_height)) = work;
    let work_w = i32::try_from(work_width).unwrap_or(i32::MAX);
    let work_h = i32::try_from(work_height).unwrap_or(i32::MAX);
    let (right, bottom) = (left.saturating_add(work_w), top.saturating_add(work_h));
    let (width, height) = (
        scaled(size.0.into()).min(right.saturating_sub(left)),
        scaled(size.1.into()).min(bottom.saturating_sub(top)),
    );
    let (x, y) = if let Some(spot) = spot {
        let gap = scaled(GAP);
        let below = spot.bottom.saturating_add(gap);
        let above = spot.top.saturating_sub(gap).saturating_sub(height);
        // How far each would stick out. When both do, the text is covered as little as possible.
        let out_below = below.saturating_add(height).saturating_sub(bottom);
        let out_above = top.saturating_sub(above);
        (spot.x, if out_below <= 0 || out_below <= out_above { below } else { above })
    } else {
        (left.saturating_add(right.saturating_sub(left).saturating_sub(width) / 2), top.saturating_add(scaled(MARGIN)))
    };
    [x.min(right.saturating_sub(width)).max(left), y.min(bottom.saturating_sub(height)).max(top), width, height]
}

/// Follows the tray until its pipe closes.
fn listen(window: AppHandle<History>) {
    #[cfg(target_os = "macos")]
    clept::mac::promote_thread();
    #[cfg(windows)]
    windows::promote_pipe_thread();
    // On most Wayland desktops the list is not Rune's own window. That one then never opens.
    #[cfg(target_os = "linux")]
    let hosted = linux::List::start();
    let mut pipe = std::io::stdin().lock();
    let mut shown = Weak::new();
    let mut first_settings = Some((Settings::default().size, Settings::default().pins_on_top));
    while let Ok(message) = ToWindow::receive(&mut pipe) {
        #[cfg(windows)]
        if !matches!(message, ToWindow::Show(Page::List { .. })) {
            windows::disarm_fast_reveal();
        }
        #[cfg(target_os = "linux")]
        let Some(message) = (if let Some(hosted) = &hosted { hosted.take(message) } else { Some(message) }) else { continue };
        if let Some((size, pins_on_top)) = &mut first_settings {
            let (bytes, is_prefix) = match message {
                ToWindow::List(bytes, _) => (bytes, false),
                ToWindow::ListPrefix(bytes) => (bytes, true),
                other => {
                    if let ToWindow::Settings(ref panel) = other {
                        *size = panel.settings.size;
                        *pins_on_top = panel.settings.pins_on_top;
                    }
                    deliver(&window, other, &mut shown);
                    continue;
                }
            };
            // Decode and map first-page fonts while Rune connects to the desktop.
            let mut index = Index::from_bytes(bytes);
            index.set_pins_on_top(*pins_on_top);
            #[cfg(target_os = "linux")]
            linux::preload_text(font_sample(&index, size.1.into()));
            #[cfg(target_os = "macos")]
            prepare_fonts(font_sample(&index, size.1.into()));
            #[cfg(windows)]
            windows::preload_first_page(&index, size.1.into());
            first_settings = None;
            window.update(move |s, tx| {
                s.needs_full_list.set(is_prefix);
                s.replace_list(index);
                #[cfg(windows)]
                windows::prepare_emoji(s, tx);
                #[cfg(not(windows))]
                let _ = tx;
            });
            continue;
        }
        deliver(&window, message, &mut shown);
    }
    window.quit();
}

/// Tells the tray that the list is closed. Call it after AppHandle::hide(). Rune hides the list only at the end of
/// a turn, and the program below may get no keys before that. The turn of the first update is the last one that can
/// take that request, and the second update runs in a later one.
///
/// Always two updates, and none that comes back until the list is hidden: a quit in the same turn drops the request,
/// so that never happens, and Rune ends only once no update is left. Then this says nothing, as the end of the
/// process tells the tray.
#[cfg(target_os = "macos")]
fn report_closed(list: &AppHandle<History>) {
    let me = list.clone();
    list.update_if(move |_, _| {
        let list = me.clone();
        me.update_if(move |s, _| {
            // Asked for again meanwhile, it is not closed. The next hide() reports both.
            if !s.open && !list.is_visible() && let Some(idle) = &s.idle {
                tell(ToTray::Closed(idle.shows));
            }
            false
        });
        false
    });
}

/// `shown` is alive while a Show of the list waits for the window's thread and while the list is open.
fn deliver(window: &AppHandle<History>, message: ToWindow, shown: &mut Weak<()>) {
    if matches!(message, ToWindow::List(..)) && shown.strong_count() > 0 {
        // Rune ends this with a frame that takes no time. A key before the next painted frame would
        // otherwise come first, and the place that the list asks for would undo where the key went.
        // A closed list has no keys, and the shortcut should not wait for that frame.
        window.inspect(move |list| _ = list.update_if(|s, tx| s.receive(message, tx)));
        return;
    }
    let shows = if let ToWindow::Show(Page::List { spot, into }) = message {
        let open = Arc::new(());
        *shown = Arc::downgrade(&open);
        Some((spot, into, open))
    } else {
        None
    };
    let list = window.clone();
    window.update_if(move |s, tx| {
        #[cfg(windows)]
        {
            if let Some((spot, into, open)) = shows {
                let fast = windows::take_fast_revealed();
                windows::disarm_fast_reveal();
                let was_open = s.open && windows::is_window_visible();
                if let Some((x, y, fast_spot)) = fast
                    && !s.open
                    && list.is_minimized() != Some(true)
                    && fast_spot == spot
                    && s.windows_clean_surface_matches(tx.scale())
                {
                    windows::focus_picker();
                    if let Some(idle) = &mut s.idle {
                        idle.shows += 1;
                    }
                    s.into = into;
                    s.open = true;
                    s.shown = Some(open);
                    s.query.focused = true;
                    s.pointer = None;
                    if let Some(clean) = s.clean_surface.get_mut().as_mut() {
                        clean.rect[0] = x;
                        clean.rect[1] = y;
                    }
                    return false;
                }
                if !was_open
                    && list.is_minimized() != Some(true)
                    && let Some((x, y, moved)) = s.try_windows_fast_reveal(spot, tx.scale())
                    && windows::show_retained(x, y, moved)
                {
                    if let Some(idle) = &mut s.idle {
                        idle.shows += 1;
                    }
                    s.into = into;
                    s.open = true;
                    s.shown = Some(open);
                    s.query.focused = true;
                    s.pointer = None;
                    if let Some(clean) = s.clean_surface.get_mut().as_mut() {
                        clean.rect[0] = x;
                        clean.rect[1] = y;
                    }
                    return false;
                }
                let changed = s.receive(message, tx);
                s.shown = Some(open);
                if was_open {
                    list.focus();
                } else {
                    let _ = put(&list, s, tx, spot, &s.panel.settings);
                    tx.request_urgent_frame();
                    *s.clean_surface.get_mut() = None;
                    if list.is_minimized() != Some(true) {
                        s.focus_after_paint.set(true);
                        list.show();
                        return changed;
                    }
                    list.open();
                }
                changed
            } else {
                s.receive(message, tx)
            }
        }
        #[cfg(target_os = "macos")]
        {
            // hide() was called, but Rune has yet to do it. A mere focus() would lose this request then.
            let closing = !s.open;
            if let Some((spot, into, open)) = shows {
                if list.is_visible() && !closing {
                    let changed = s.receive(message, tx);
                    s.shown = Some(open);
                    list.focus();
                    return changed;
                }
                if let Some((x, y, size, moved)) = s.try_macos_fast_reveal(spot, tx.scale()) {
                    if let Some(idle) = &mut s.idle {
                        idle.shows += 1;
                    }
                    s.into = into;
                    s.interaction.borrow_mut().get_or_insert_with(clept::mac::Interaction::begin);
                    s.open = true;
                    s.shown = Some(open);
                    s.query.focused = true;
                    s.pointer = None;
                    s.dragged_from = Some(size);
                    if moved {
                        list.set_logical_position((x.into(), y.into()));
                    }
                    list.open();
                    return false;
                }
                let changed = s.receive(message, tx);
                s.shown = Some(open);
                let opened = put(&list, s, tx, spot, &s.panel.settings);
                s.dragged_from = opened;
                *s.clean_surface.get_mut() = None;
                tx.request_urgent_frame();
                list.open();
                changed
            } else {
                s.receive(message, tx)
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let changed = s.receive(message, tx);
            if let Some((spot, _, open)) = shows {
                s.shown = Some(open);
                // Asked for again while it is open, it stays, as its own text cursor is the one in use.
                // Rune's `open` would also give it back the size it had before a drag.
                if list.is_visible() {
                    list.focus();
                } else {
                    let _ = put(&list, s, tx, spot, &s.panel.settings);
                    tx.request_urgent_frame();
                    list.open();
                }
            }
            changed
        }
    });
}

/// Inter Regular (all Unicode glyphs, without unused stylistic sets or TrueType hints) plus
/// Medium and SemiBold for labels, counts and key caps. Replaces Rune's
/// pre-DEFLATEd `embedded-sans` faces so archives compress them better.
pub(crate) const FONTS: &[&[u8]] = &[
    include_bytes!("../../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"),
];

fn main() {
    #[cfg(windows)]
    let _timer = {
        windows::promote_main_thread();
        windows::high_res_timer()
    };
    #[cfg(target_os = "macos")]
    if std::env::args().nth(1).as_deref() != Some(clept::picker::PICKER_ARGUMENT) {
        return objc2::rc::autoreleasepool(|_| clept::mac::run());
    }
    #[cfg(target_os = "macos")]
    let launch = clept::mac::Interaction::begin();
    #[cfg(target_os = "macos")]
    clept::mac::find_graphics();
    // On Linux a full fontconfig warm-up competes with the first layout.
    // Windows can warm just the system locale's CJK face.
    #[cfg(windows)]
    rune::text::prewarm_system_fonts();
    #[cfg(target_os = "linux")]
    {
        rune::set_app_id(clept::ID);
        if linux::message() {
            return;
        }
    }
    // Let the reader drain the history pipe while Rune connects to the desktop.
    // AppHandle queues updates until the event loop starts.
    #[cfg(target_os = "macos")]
    let first = picker(launch);
    #[cfg(not(target_os = "macos"))]
    let first = picker();
    // An accessory has no Dock icon and does not take over the menu bar. Only macOS has them.
    // The CPU draws a list this size as fast as the graphics card, whose driver would keep tens of
    // megabytes for as long as the window is loaded (docs/build-record.md).
    rune::run_windows_with_cpu_first(RunOptions { accessory: true }, CpuFirst::Only, move |_| [first]);
}

fn window_points((width, height): (u16, u16)) -> (f32, f32) {
    (width.into(), height.into())
}

fn picker(#[cfg(target_os = "macos")] launch: clept::mac::Interaction) -> WindowSpec<History> {
    // Until the settings come, and then it need not change for most.
    let mut spec = AppSpec::new("Clept", window_points(Settings::default().size), || unreachable!("App::init makes the state"), view);
    spec.fonts = FONTS;
    let app = App::new(spec);
    let me = app.handle();
    let app = app
        .init({
            let me = me.clone();
            move || {
                let mut history = History::new(Box::new(move || {
                    me.hide();
                    #[cfg(target_os = "macos")]
                    report_closed(&me);
                }));
                #[cfg(target_os = "macos")]
                {
                    *history.interaction.get_mut() = Some(launch);
                }
                history.idle = Idle::start();
                history
            }
        })
        .cpu_first(CpuFirst::Only)
        // Everything in the settings can be used with keys. macOS by default has that only for text fields.
        .tab_visits_controls(true)
        // A second shortcut arrives through the tray. Commit navigation on
        // receipt so the next frame cannot replay it after the shortcut.
        .keyboard_dispatch(KeyboardDispatch::Immediate)
        // Without waiting for the next frame. A tap on an edge could be over by then, and the edge
        // would follow a pointer that no longer holds it.
        .pointer_dispatch(PointerDispatch::Immediate)
        .on_focus(|s, focused, _| {
            if !focused {
                s.lost_keyboard();
            }
            // AppKit can hold the painted panel until the run loop goes idle.
            #[cfg(target_os = "macos")]
            if focused && s.open {
                rune_host::platform::macos::flush_present_transaction();
            }
        });
    #[cfg(target_os = "macos")]
    let app = app.script_fallback(*b"Hani", HAN_FONT);
    let app = app.keep_running().task_pool_keep_threads(0);
    // Request the full history once Frame 1 has painted from a cold-start prefix, and maintain
    // retained reveal state on Windows and macOS.
    let app = app.on_frame_drawn({
        #[cfg(windows)]
        let list = me.clone();
        move |rt| {
            if rt.state.needs_full_list.replace(false) {
                tell(ToTray::Ready);
            }
            #[cfg(windows)]
            {
                if rt.state.focus_after_paint.take() && rt.state.open {
                    unsafe { windows_sys::Win32::Graphics::Gdi::GdiFlush() };
                    list.focus();
                }
                rt.state.record_windows_surface(rt.env(), rt.scroll_offset_f64("list"));
            }
            #[cfg(target_os = "macos")]
            {
                if rt.state.open {
                    rune_host::platform::macos::flush_present_transaction();
                } else {
                    rt.state.interaction.borrow_mut().take();
                }
                rt.state.record_macos_surface(rt.env(), rt.scroll_offset_f64("list"));
            }
        }
    });
    std::thread::spawn(move || listen(me));
    #[cfg(target_os = "macos")]
    let options = WindowOptions::launcher_panel().transparent(false);
    #[cfg(not(target_os = "macos"))]
    let options = WindowOptions::default()
        .visible(false)
        .borderless(true)
        .always_on_top(true)
        // This popup closes on blur. Keep it out of Alt+Tab and the taskbar without
        // asking Explorer to remove its button every time it opens.
        .windows(|w| w.tool_window(true));
    let options = options.resizable(true).min_size(window_points(SIZE_MIN));
    // By this name GNOME's extension knows the list from the settings (gnome/extension.js).
    #[cfg(target_os = "linux")]
    let app = app.app_id(format!("{}.list", clept::ID)).on_window(linux::keep_place);
    #[cfg(windows)]
    let app = app.on_window(windows::prepare_picker);
    WindowSpec::from_app("clept", app).options(options)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use clept::picker::{Page, Spot, ToTray, ToWindow};
    use clept::store::{Change, Clip, Index, Kind, Limits, Store};
    use rune::{
        Cursor, Env, Key, KeyEvent, KeyModifierState, Mods, PhysicalInput, PhysicalKeyCode, PointerKind, ResizeEdge, Runtime, WheelEvent,
    };

    use super::{History, view};

    use super::Area;

    const SIZE: (u16, u16) = (560, 420);
    const MAIN: Area = ((0, 0), (1920, 1040));

    fn line(x: i32, top: i32) -> Option<Spot> {
        Some(Spot { x, top, bottom: top + 20 })
    }

    fn corner(x: i32, top: i32, work: Area) -> (i32, i32) {
        let [x, y, ..] = super::place(line(x, top), SIZE, work, 1.0);
        (x, y)
    }

    #[test]
    fn it_opens_below_the_text_or_above_it() {
        assert_eq!(super::place(line(300, 200), SIZE, MAIN, 1.0), [300, 224, 560, 420]);
        // The last line with room below it, and the next one.
        assert_eq!(corner(300, 596, MAIN), (300, 620));
        assert_eq!(corner(300, 597, MAIN), (300, 173));
    }

    #[test]
    fn it_stays_inside_the_work_area() {
        assert_eq!(corner(1900, 200, MAIN), (1360, 224));
        assert_eq!(corner(-5, 200, MAIN), (0, 224));
        // The pointer on the taskbar.
        assert_eq!(corner(1800, 1060, MAIN), (1360, 620));
        // With the taskbar on the left.
        assert_eq!(corner(20, 200, ((60, 0), (1860, 1040))), (60, 224));
    }

    #[test]
    fn it_covers_as_little_as_it_can_when_neither_side_has_room() {
        let low = ((0, 0), (1920, 728));
        assert_eq!(corner(300, 310, low), (300, 308));
        assert_eq!(corner(300, 400, low), (300, 0));
    }

    #[test]
    fn other_screens_count_from_the_main_one() {
        let left = ((-1080, -850), (1080, 1880));
        assert_eq!(corner(-1000, -800, left), (-1000, -776));
        assert_eq!(corner(-100, 900, left), (-560, 476));
        let above = ((0, -1080), (1920, 1040));
        assert_eq!(corner(300, -100, above), (300, -524));
        assert_eq!(corner(300, -1000, above), (300, -976));
        // At 200%, beside a screen at 100%.
        let large = ((1920, 0), (3840, 2064));
        let tall = |x, top| super::place(Some(Spot { x, top, bottom: top + 40 }), SIZE, large, 2.0);
        assert_eq!(tall(5700, 100), [4640, 148, 1120, 840]);
        assert_eq!(tall(2000, 1900), [2000, 1052, 1120, 840]);
    }

    #[test]
    fn it_opens_with_the_size_the_user_gave_it() {
        // Taller than half the screen: below a line at the top, above one at the bottom.
        assert_eq!(super::place(line(300, 100), (900, 800), MAIN, 1.0), [300, 124, 900, 800]);
        assert_eq!(super::place(line(1500, 900), (900, 800), MAIN, 1.0), [1020, 96, 900, 800]);
        assert_eq!(super::place(line(300, 900), (360, 240), MAIN, 1.0), [300, 656, 360, 240]);
        // Larger than the screen it opens on.
        assert_eq!(super::place(line(300, 200), (2500, 1300), MAIN, 1.0), [0, 0, 1920, 1040]);
        // Too wide for this one, and higher only above the line.
        assert_eq!(super::place(line(-500, 200), (1000, 600), ((-1080, -850), (1080, 1880)), 1.5), [-1080, -706, 1080, 900]);
        assert_eq!(super::place(line(5, 5), (u16::MAX, u16::MAX), MAIN, 5.0), [0, 0, 1920, 1040]);
    }

    #[test]
    fn without_a_place_it_opens_near_the_top() {
        assert_eq!(super::place(None, SIZE, MAIN, 1.0), [680, 160, 560, 420]);
        assert_eq!(super::place(None, SIZE, ((1920, 0), (3840, 2064)), 2.0), [3280, 320, 1120, 840]);
        // Moved up as far as it has to be.
        assert_eq!(super::place(None, (800, 1000), MAIN, 1.0), [560, 40, 800, 1000]);
    }

    /// The list as it is drawn, without a window and without a tray.
    fn list(size: (f32, f32)) -> Runtime<History> {
        let mut list = Runtime::new(History::new(Box::new(|| ())), view, size, Env::default());
        list.frame(0.0);
        list
    }

    #[test]
    fn reopening_reuses_the_rows_but_resets_the_query_and_selection() {
        let mut list = list((560.0, 420.0));
        let store = Store::memory();
        let save = |name: &str| {
            let clip = Clip { kind: Kind::Text, size: (0, 0), text: name.into(), formats: vec![("text".into(), name.into())] };
            store.save(clip, 1, Limits { items: 20, bytes: 4096, age_ms: 60_000 }).unwrap();
        };
        save("apple");
        save("pear");
        let show = |s: &mut History, tx: &mut super::Tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 0 }), tx);
        list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
        let version = list.state.found_version;
        list.update_if(show);
        list.update(|s, tx| {
            s.mark_picked(tx);
            s.hide();
        });
        list.update_if(show);
        assert_eq!(list.state.found_version, version);
        assert!(list.state.marked.is_empty());
        assert_eq!(list.state.picked, 0);
        list.state.query.insert("APP");
        list.state.search();
        assert_eq!(list.state.index.matches().len(), 1);
        save("pineapple");
        list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
        assert_eq!(list.state.index.matches().len(), 2);
        list.state.hide();
        list.update_if(show);
        assert_eq!(list.state.index.matches().len(), 3);
        assert_eq!(list.state.row(0).preview, "pineapple");
        assert!(list.state.query.text.is_empty());
    }

    #[test]
    fn reopening_after_a_search_paints_the_same_rows_at_fractional_scale() {
        use rune::render::cpu_boot::{Scene, Target, paint};

        let store = Store::memory();
        for i in 0..60 {
            let text = format!("item {i}");
            let clip = Clip { kind: Kind::Text, size: (0, 0), formats: vec![("text".into(), text.as_bytes().to_vec())], text };
            store.save(clip, 1, Limits { items: 60, bytes: 65_536, age_ms: 60_000 }).unwrap();
        }
        let text = rune::text::TextSystem::for_window(super::FONTS, ("Inter", "ui-monospace"));
        let mut list = Runtime::with_text_hosted(History::new(Box::new(|| ())), view, (560.0, 240.0), Env::new(false, 1.75), text);
        list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
        let open = |list: &mut Runtime<History>| {
            list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 0 }), tx));
            list.frame(0.0);
            let core = list.core();
            let (w, h) = (980, 420);
            let mut pixels = vec![0; (w * h * 4) as usize];
            let scene = Scene::new(&core.instances, &core.text.atlas, &core.images, (w, h), [0.0; 4])
                .spatial_nodes(core.spatial_nodes());
            paint(&scene, &mut Target::new(&mut pixels, w, h), 1).unwrap();
            pixels
        };
        let first = open(&mut list);
        // At 175% Rune snaps a one-point border to one pixel. Corners get one coat too.
        let pixel = |x: usize, y: usize| &first[(y * 980 + x) * 4..][..4];
        assert_eq!(pixel(0, 0), pixel(1, 0));
        assert_eq!(pixel(0, 0), pixel(0, 1));
        assert_ne!(pixel(0, 0), pixel(1, 1));
        list.update(|s, tx| s.move_to(2, tx));
        list.frame(0.016);
        list.paste("item 4");
        list.frame(0.016);
        list.state.hide();
        let reopened = open(&mut list);
        assert!(first == reopened);

        list.update(|s, tx| s.move_to(usize::MAX, tx));
        list.frame(0.016);
        list.wheel(250.0, 140.0, 13.75);
        list.frame(0.016);
        assert!(list.scroll_offset_f64("list").unwrap().1 > 0.0);
        list.state.hide();
        assert!(first == open(&mut list));

        list.state.hide();
        list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 0 }), tx));
        let clip = Clip { kind: Kind::Text, size: (0, 0), formats: vec![("text".into(), b"new".to_vec())], text: "new".into() };
        store.save(clip, 2, Limits { items: 60, bytes: 65_536, age_ms: 60_000 }).unwrap();
        list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
        list.frame(0.016);
        assert_eq!(list.state.row(0).preview, "new");
        assert_eq!(list.scroll_offset_f64("list").unwrap().1, 0.0);
    }

    #[test]
    fn the_last_match_disappears_in_one_frame() {
        let store = Store::memory();
        let empty = store.list().unwrap();
        for name in ["apple", "pear"] {
            let clip = Clip { kind: Kind::Text, size: (0, 0), text: name.into(), formats: vec![("text".into(), name.into())] };
            store.save(clip, 1, Limits { items: 2, bytes: 4096, age_ms: 60_000 }).unwrap();
        }
        for delete in [true, false] {
            let mut list = list((560.0, 420.0));
            list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
            list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 0 }), tx));
            list.frame(0.0);
            list.paste("pear");
            list.frame(0.016);
            assert_eq!(list.state.index.matches().len(), 1);
            if delete {
                list.state.panel.settings.ask_delete = false;
                list.key(KeyEvent { key: Key::Delete, mods: Mods::default() });
            } else {
                list.update_if(|s, tx| s.receive(ToWindow::List(empty.clone(), 0), tx));
            }
            list.frame(0.016);
            assert!(list.state.index.matches().is_empty());
            assert!(!list.animating(), "{:?}", list.animating_reasons());
        }
    }

    #[test]
    fn delete_previews_only_a_single_visible_clip() {
        let mut list = list((560.0, 420.0));
        let store = Store::memory();
        for name in ["apple", "pear"] {
            let clip = Clip { kind: Kind::Text, size: (0, 0), text: name.into(), formats: vec![("text".into(), name.into())] };
            store.save(clip, 1, Limits { items: 2, bytes: 4096, age_ms: 60_000 }).unwrap();
        }
        list.state.replace_list(Index::from_bytes(store.list().unwrap()));
        list.update(|s, tx| {
            let apple = s.row(1).hash;
            s.mark(apple);
            s.delete_chosen(tx);
            assert!(matches!(s.over.take(), Some(super::Over::Delete { preview: Some(text), .. }) if text == "apple"));
            s.mark(s.row(0).hash);
            s.delete_chosen(tx);
            assert!(matches!(s.over.take(), Some(super::Over::Delete { preview: None, hashes, .. }) if hashes.len() == 2));
            s.mark(s.row(0).hash);
            s.query.insert("pear");
            s.search();
            s.delete_chosen(tx);
            assert!(matches!(s.over.take(), Some(super::Over::Delete { preview: None, hashes, .. }) if hashes == [apple]));
        });
    }

    #[test]
    fn deleting_marks_preserves_the_highlight_and_removes_hidden_rows() {
        let mut list = list((560.0, 420.0));
        let store = Store::memory();
        for name in ["apple", "pineapple", "pear", "apple pie", "apple juice"] {
            let clip = Clip { kind: Kind::Text, size: (0, 0), text: name.into(), formats: vec![("text".into(), name.into())] };
            store.save(clip, 1, Limits { items: 5, bytes: 4096, age_ms: 60_000 }).unwrap();
        }
        list.state.replace_list(Index::from_bytes(store.list().unwrap()));
        list.update(|s, tx| {
            s.mark(s.hash(2)); // pear, hidden by the search
            s.mark(s.hash(0));
            s.query.insert("app");
            s.search();
            s.move_to(2, tx);
            s.delete_chosen(tx);
            s.confirm_delete(tx);
            assert!(s.marked.is_empty());
            assert_eq!(s.picked, 1);
            assert_eq!(s.row(s.picked).preview, "pineapple");
            s.delete_chosen(tx);
            s.confirm_delete(tx);
            assert_eq!(s.row(s.picked).preview, "apple");
            s.query.clear();
            s.search();
            assert_eq!(s.index.matches().len(), 2);
            assert_eq!(s.row(0).preview, "apple pie");
            assert_eq!(s.row(1).preview, "apple");
        });
    }

    fn save(store: &Store, name: &str) {
        let clip = Clip { kind: Kind::Text, size: (0, 0), text: name.into(), formats: vec![("text".into(), name.into())] };
        store.save(clip, 1, Limits { items: u64::MAX, bytes: u64::MAX, age_ms: u64::MAX }).unwrap();
    }

    fn send_list(list: &mut Runtime<History>, store: &Store) {
        list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
        list.frame(0.016);
    }

    /// Open, with `names` copied in this order, so the last is on the first row.
    fn open_list(height: f32, names: &[&str]) -> (Runtime<History>, Store) {
        let mut list = list((560.0, height));
        let store = Store::memory();
        names.iter().for_each(|name| save(&store, name));
        send_list(&mut list, &store);
        list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 0 }), tx));
        list.frame(0.016);
        (list, store)
    }

    fn press(list: &mut Runtime<History>, key: Key) {
        list.key(KeyEvent { key, mods: Mods::default() });
        list.frame(0.016);
    }

    /// The row and the text that Return would pick.
    fn highlighted(list: &Runtime<History>) -> (usize, &str) {
        (list.state.picked, list.state.row(list.state.picked).preview)
    }

    #[test]
    fn a_list_that_arrives_while_open_keeps_the_highlighted_clip() {
        let (mut list, store) = open_list(420.0, &["apple", "pear", "pineapple"]);
        press(&mut list, Key::Down);
        assert_eq!(highlighted(&list), (1, "pear"));
        for (name, row) in [("plum", 2), ("fig", 3)] {
            save(&store, name);
            send_list(&mut list, &store);
            assert_eq!(highlighted(&list), (row, "pear"), "after {name}");
        }
        press(&mut list, Key::Delete);
        let pear = list.state.row(3).hash;
        assert!(matches!(&list.state.over, Some(super::Over::Delete { hashes, .. }) if *hashes == [pear]));
        press(&mut list, Key::Escape);
        // Copied again, it moves to the first row.
        save(&store, "pear");
        send_list(&mut list, &store);
        assert_eq!(highlighted(&list), (0, "pear"));

        list.paste("apple");
        list.frame(0.016);
        press(&mut list, Key::Down);
        assert_eq!(highlighted(&list), (1, "apple"));
        for name in ["cherry", "apple pie"] {
            save(&store, name);
            send_list(&mut list, &store);
        }
        assert_eq!(list.state.index.matches().len(), 3);
        assert_eq!(highlighted(&list), (2, "apple"));
    }

    #[test]
    fn the_highlighted_clip_stays_in_view_when_a_list_arrives() {
        let names: Vec<String> = (0..60).map(|at| format!("item {at}")).collect();
        let (mut list, store) = open_list(240.0, &names.iter().map(String::as_str).collect::<Vec<_>>());
        let in_view = |list: &Runtime<History>| {
            let key = list.state.row_key(list.state.picked);
            let place = |key: &str| list.elements().into_iter().find(|element| element.key.as_deref() == Some(key)).map(|element| element.rect);
            let (Some(row), Some(all)) = (place(&key), place("list")) else { return false };
            row[1] >= all[1] - 0.01 && row[1] + row[3] <= all[1] + all[3] + 0.01
        };
        let offset = |list: &Runtime<History>| list.scroll_offset_f64("list").unwrap().1;
        // To the last row that fits without scrolling, then to one far below.
        while offset(&list) == 0.0 {
            let before = list.state.picked;
            press(&mut list, Key::Down);
            assert!(list.state.picked > before, "the last row is highlighted and the list has not scrolled");
        }
        for (pinned_so_far, at) in [list.state.picked - 1, 30].into_iter().enumerate() {
            list.update(|s, tx| s.move_to(0, tx));
            list.frame(0.016);
            list.update(|s, tx| s.move_to(at, tx));
            list.frame(0.016);
            let clip = highlighted(&list).1.to_owned();
            assert!(in_view(&list), "{clip}");
            save(&store, &format!("new {at}"));
            save(&store, &format!("newer {at}"));
            send_list(&mut list, &store);
            assert_eq!(highlighted(&list), (at + 2, &*clip));
            assert!(in_view(&list), "{clip}");
            // With pins-on-top enabled by default, pinning moves the clip into the pinned section and keeps it in view.
            store.change(&[list.state.hash(list.state.picked)], Change::Pin).unwrap();
            send_list(&mut list, &store);
            assert_eq!(highlighted(&list), (pinned_so_far, &*clip));
            assert!(in_view(&list), "{clip}");
        }
        // Scrolled away with the wheel, the user keeps the rows they look at.
        list.wheel(250.0, 140.0, -600.0);
        list.frame(1.0);
        assert!(!in_view(&list));
        let before = offset(&list);
        save(&store, "one more");
        send_list(&mut list, &store);
        assert_eq!(offset(&list), before + f64::from(super::ROW_HEIGHT));
        // Copied again, the highlighted clip goes to the first row, and the list with it.
        let clip = highlighted(&list).1.to_owned();
        save(&store, &clip);
        send_list(&mut list, &store);
        assert_eq!(highlighted(&list), (0, &*clip));
        assert!(in_view(&list));
        assert_eq!(offset(&list), 0.0);
    }

    #[test]
    fn a_list_that_arrives_keeps_the_first_row_and_replaces_a_lost_clip() {
        let (mut list, store) = open_list(420.0, &["apple", "pear", "pineapple"]);
        save(&store, "plum");
        send_list(&mut list, &store);
        assert_eq!(highlighted(&list), (0, "plum"));
        // Gone, so the clip that took its row is next, or the last one.
        press(&mut list, Key::Down);
        for (gone, next) in [("pineapple", "pear"), ("pear", "apple")] {
            assert_eq!(highlighted(&list), (1, gone));
            store.change(&[list.state.hash(1)], Change::Remove).unwrap();
            send_list(&mut list, &store);
            assert_eq!(highlighted(&list), (1, next));
        }
        store.change(&[list.state.hash(1)], Change::Remove).unwrap();
        send_list(&mut list, &store);
        assert_eq!(highlighted(&list), (0, "plum"));
        // A mark stays on its clip.
        press(&mut list, Key::Tab);
        let plum = list.state.hash(0);
        save(&store, "fig");
        send_list(&mut list, &store);
        assert_eq!(list.state.marked, [plum]);
        store.clear().unwrap();
        send_list(&mut list, &store);
        press(&mut list, Key::Down);
        assert_eq!((list.state.picked, list.state.index.matches().len()), (0, 0));
        // Closed, the highlight means nothing, and the next opening starts at the first row.
        for name in ["one", "two"] {
            save(&store, name);
        }
        send_list(&mut list, &store);
        press(&mut list, Key::Down);
        list.state.hide();
        save(&store, "three");
        send_list(&mut list, &store);
        assert_eq!(list.state.picked, 1);
        list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 0 }), tx));
        assert_eq!(highlighted(&list), (0, "three"));
    }

    #[test]
    fn a_list_from_before_a_delete_leaves_the_deleted_clip_out() {
        let (mut list, store) = open_list(420.0, &["apple", "pear", "pineapple", "plum"]);
        list.state.panel.settings.ask_delete = false;
        let hashes: Vec<u64> = (0..2).map(|at| list.state.hash(at)).collect();
        let names = |list: &Runtime<History>| (0..list.state.index.matches().len()).map(|at| list.state.row(at).preview.to_owned()).collect::<Vec<_>>();
        press(&mut list, Key::Delete);
        press(&mut list, Key::Delete);
        // The tray's answer to the first delete still has the second clip, and so has any other list.
        store.change(&hashes[..1], Change::Remove).unwrap();
        list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 1), tx));
        assert_eq!(names(&list), ["pear", "apple"]);
        send_list(&mut list, &store);
        assert_eq!(names(&list), ["pear", "apple"]);
        // The answer to the second one has it only if it could not be deleted.
        list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 1), tx));
        assert_eq!(names(&list), ["pineapple", "pear", "apple"]);
    }

    #[test]
    fn a_clip_is_not_deleted_again_before_the_tray_answers() {
        let (mut list, store) = open_list(420.0, &["apple", "pear"]);
        list.state.panel.settings.ask_delete = false;
        let pear = list.state.hash(0);
        list.update(|s, tx| {
            s.delete(vec![pear], tx);
            s.delete(vec![pear], tx);
            assert_eq!(s.removing, [pear]);
        });
        assert_eq!(list.state.index.matches().len(), 1);
        // The answer, and then the same clip once more.
        store.change(&[pear], Change::Remove).unwrap();
        list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 1), tx));
        save(&store, "pear");
        send_list(&mut list, &store);
        list.update(|s, tx| {
            assert_eq!(s.hash(0), pear);
            let apple = s.hash(1);
            s.delete(vec![pear], tx);
            // Only the one that does not wait yet is sent.
            s.delete(vec![apple, pear], tx);
            assert_eq!(s.removing, [pear, apple]);
        });
    }

    fn sixty_rows() -> (Runtime<History>, Store) {
        let names: Vec<String> = (0..60).map(|at| format!("item {at}")).collect();
        let (mut list, store) = open_list(240.0, &names.iter().map(String::as_str).collect::<Vec<_>>());
        list.frame(0.016);
        (list, store)
    }

    fn offset(list: &Runtime<History>) -> f64 {
        list.scroll_offset_f64("list").unwrap().1
    }

    /// Where a row's top is in the list, if all of the row is in view.
    fn place_in_view(list: &Runtime<History>, at: usize) -> Option<f32> {
        let place = |key: &str| list.elements().into_iter().find(|element| element.key.as_deref() == Some(key)).map(|element| element.rect);
        let (row, all) = (place(&list.state.row_key(at))?, place("list")?);
        (row[1] >= all[1] - 0.01 && row[1] + row[3] <= all[1] + all[3] + 0.01).then_some(row[1] - all[1])
    }

    #[test]
    fn a_clip_that_arrives_after_the_first_frame_is_in_view_on_the_first_row() {
        let (mut list, store) = sixty_rows();
        for names in [&["late"][..], &["later", "item later", "item last"]] {
            names.iter().for_each(|name| save(&store, name));
            send_list(&mut list, &store);
            assert_eq!(highlighted(&list), (0, *names.last().unwrap()));
            assert_eq!((offset(&list), place_in_view(&list, 0)), (0.0, Some(0.0)));
        }
        list.paste("item");
        list.frame(0.016);
        save(&store, "item found");
        send_list(&mut list, &store);
        assert_eq!(highlighted(&list), (0, "item found"));
        assert_eq!((offset(&list), place_in_view(&list, 0)), (0.0, Some(0.0)));
        // A picture's row is higher than the others.
        list.state.query.clear();
        list.update(|s, _| s.search());
        list.frame(0.016);
        let picture = Clip { kind: Kind::Image, size: (40, 30), text: String::new(), formats: vec![("image".into(), "picture".into())] };
        store.save(picture, 1, Limits { items: u64::MAX, bytes: u64::MAX, age_ms: u64::MAX }).unwrap();
        send_list(&mut list, &store);
        assert_eq!(list.state.row(0).kind, Kind::Image);
        assert_eq!((offset(&list), place_in_view(&list, 0)), (0.0, Some(0.0)));
        // Scrolled away with the wheel, the user keeps the rows they look at.
        list.wheel(250.0, 140.0, -600.0);
        list.frame(1.0);
        let before = offset(&list);
        assert!(before > 0.0);
        save(&store, "one more");
        send_list(&mut list, &store);
        assert_eq!(highlighted(&list), (0, "one more"));
        assert_eq!(offset(&list), before + f64::from(super::ROW_HEIGHT));
    }

    #[test]
    fn the_highlighted_clip_stays_in_view_when_rows_in_view_are_copied_again() {
        for at in [1, 4, 30, 59] {
            // The highlighted clip itself, with one or more clips after it.
            for after in [1, 8] {
                let (mut list, store) = sixty_rows();
                list.update(|s, tx| s.move_to(at, tx));
                list.frame(0.016);
                let clip = highlighted(&list).1.to_owned();
                save(&store, &clip);
                (0..after).for_each(|new| save(&store, &format!("new {new}")));
                send_list(&mut list, &store);
                assert_eq!(highlighted(&list), (after, &*clip));
                assert!(place_in_view(&list, after).is_some(), "{clip} with {after} after it");
            }
            // Another one in view: the highlighted clip does not move.
            let (mut list, store) = sixty_rows();
            list.update(|s, tx| s.move_to(at, tx));
            list.frame(0.016);
            let clip = highlighted(&list).1.to_owned();
            let place = place_in_view(&list, at);
            let first = (0..60).find(|&row| place_in_view(&list, row).is_some()).unwrap();
            for other in [first, first.saturating_sub(1)] {
                let other = list.state.row(other).preview.to_owned();
                if other == clip { continue }
                save(&store, &other);
                send_list(&mut list, &store);
                assert_eq!(highlighted(&list).1, clip);
                assert_eq!(place_in_view(&list, list.state.picked), place, "{clip} after {other}");
            }
        }
        // Scrolled away with the wheel, the user keeps the rows they look at.
        let (mut list, store) = sixty_rows();
        list.update(|s, tx| s.move_to(30, tx));
        list.frame(0.016);
        let clip = highlighted(&list).1.to_owned();
        list.wheel(250.0, 140.0, -600.0);
        list.frame(1.0);
        let before = offset(&list);
        save(&store, &clip);
        save(&store, "new");
        send_list(&mut list, &store);
        assert_eq!(highlighted(&list), (1, &*clip));
        assert_eq!(offset(&list), before + f64::from(super::ROW_HEIGHT));
    }

    #[test]
    fn a_list_that_arrives_before_the_next_frame_keeps_the_scroll_to_the_highlight() {
        for at in [5, 30] {
            let (mut list, store) = sixty_rows();
            save(&store, "late");
            list.update(|s, tx| s.move_to(at, tx));
            send_list(&mut list, &store);
            assert_eq!(list.state.picked, at + 1);
            assert!(place_in_view(&list, at + 1).is_some(), "row {at}, in its own update");
            // Both in one update.
            let (mut list, store) = sixty_rows();
            save(&store, "late");
            list.update(|s, tx| {
                s.move_to(at, tx);
                s.receive(ToWindow::List(store.list().unwrap(), 0), tx);
            });
            list.frame(0.016);
            assert_eq!(list.state.picked, at + 1);
            assert!(place_in_view(&list, at + 1).is_some(), "row {at}, in one update");
        }
    }

    #[test]
    fn a_highlighted_clip_out_of_view_does_not_take_the_rows_in_view_with_it() {
        // Just below and just above the view, where Rune still has the row mounted.
        for scroll in [40.0, -190.0] {
            for after in [1, 8] {
                let (mut list, store) = sixty_rows();
                list.update(|s, tx| s.move_to(30, tx));
                list.frame(0.016);
                list.wheel(250.0, 140.0, scroll);
                list.frame(1.0);
                let key = list.state.row_key(30);
                assert!(list.elements().iter().any(|element| element.key.as_deref() == Some(&key)));
                assert_eq!(place_in_view(&list, 30), None);
                let clip = highlighted(&list).1.to_owned();
                let in_view = |list: &Runtime<History>| -> Vec<(u64, f32)> {
                    (0..list.state.index.matches().len()).filter_map(|at| Some((list.state.hash(at), place_in_view(list, at)?))).collect()
                };
                let before = in_view(&list);
                assert!(before.len() >= 4);
                save(&store, &clip);
                (0..after).for_each(|new| save(&store, &format!("new {new}")));
                send_list(&mut list, &store);
                assert_eq!(highlighted(&list), (after, &*clip));
                assert_eq!(in_view(&list), before, "{scroll} with {after} after it");
            }
        }
    }

    #[test]
    fn a_clip_that_arrives_during_a_scroll_does_not_stop_it() {
        for notch in [true, false] {
            for direction in [-1.0, 1.0] {
                let run = |arrives: bool| -> Vec<f64> {
                    let (mut list, store) = sixty_rows();
                    list.update(|s, tx| s.move_to(30, tx));
                    list.frame(0.016);
                    if notch {
                        list.wheel_event(WheelEvent::new(0.0, direction * 300.0).at(250.0, 140.0).notch(true).ticks(Some(direction * 3.0)));
                    } else {
                        list.fling_xy(250.0, 140.0, 0.0, direction * 900.0);
                    }
                    list.frame(0.016);
                    if arrives {
                        save(&store, "late");
                        list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
                        assert_eq!(list.state.picked, 31);
                    }
                    let added = if arrives { f64::from(super::ROW_HEIGHT) } else { 0.0 };
                    (0..60).map(|_| { list.frame(0.016); offset(&list) - added }).collect()
                };
                let (alone, with_clip) = (run(false), run(true));
                assert!((alone[59] - alone[0]).abs() > 100.0);
                for (frame, (alone, with_clip)) in alone.iter().zip(&with_clip).enumerate() {
                    assert!((alone - with_clip).abs() < 0.5, "notch {notch} {direction} frame {frame}: {alone} {with_clip}");
                }
            }
        }
    }

    /// The clip and the top of every row that is at least partly in view, whatever its height.
    fn rows_in_view(list: &Runtime<History>) -> Vec<(u64, f64)> {
        let height = f64::from(list.elements().into_iter().find(|element| element.key.as_deref() == Some("list")).unwrap().rect[3]);
        let mut below = -offset(list);
        let mut rows = Vec::new();
        for at in 0..list.state.index.matches().len() {
            let top = below;
            below += f64::from(list.state.height(at));
            if below > 0.1 && top < height - 0.1 {
                rows.push((list.state.hash(at), top));
            }
        }
        rows
    }

    /// Clips of both heights: text, and a picture in every third place.
    fn text_and_pictures() -> (Runtime<History>, Store, impl Fn(&Store, u64)) {
        let clips: Vec<Clip> = (0..60).map(|at| {
            let name = format!("item {at}");
            if at % 3 == 0 {
                Clip { kind: Kind::Image, size: (4, 4), text: String::new(), formats: vec![("png".into(), name.into())] }
            } else {
                Clip { kind: Kind::Text, size: (0, 0), text: name.clone(), formats: vec![("text".into(), name.into())] }
            }
        }).collect();
        let copy = |store: &Store, clip: &Clip| store.save(clip.clone(), 1, Limits { items: u64::MAX, bytes: u64::MAX, age_ms: u64::MAX }).unwrap();
        let (mut list, store) = open_list(240.0, &[]);
        clips.iter().for_each(|clip| copy(&store, clip));
        send_list(&mut list, &store);
        // The last clip is on the first row.
        let hashes: Vec<u64> = (0..60).rev().map(|at| list.state.hash(at)).collect();
        (list, store, move |store: &Store, hash| copy(store, &clips[hashes.iter().position(|&known| known == hash).unwrap()]))
    }

    #[test]
    fn the_first_row_in_view_can_be_copied_again_without_moving_the_others() {
        // The highlight on the first row, far away, and just below and above the view.
        for (picked, scroll) in [(0, -900.0), (30, -607.0), (30, 40.0), (30, -200.0)] {
            for after in [0, 1, 8] {
                let (mut list, store, copy_again) = text_and_pictures();
                list.update(|s, tx| s.move_to(picked, tx));
                list.frame(0.016);
                list.wheel(250.0, 140.0, scroll);
                list.frame(1.0);
                let (before, clip) = (rows_in_view(&list), list.state.hash(picked));
                assert!(before.len() >= 4 && before.iter().all(|row| row.0 != clip));
                copy_again(&store, before[0].0);
                (0..after).for_each(|new| save(&store, &format!("new {new}")));
                send_list(&mut list, &store);
                let now = rows_in_view(&list);
                for (hash, top) in &before[1..] {
                    let moved = now.iter().find(|row| row.0 == *hash).map(|row| row.1 - top);
                    assert!(moved.is_some_and(|moved| moved.abs() < 0.5), "{picked} {scroll} with {after} after it: {moved:?}");
                }
                // The highlight stays on its clip, and on the first row for the newest one.
                assert!(if picked == 0 { list.state.picked == 0 } else { list.state.hash(list.state.picked) == clip });
            }
        }
    }

    #[test]
    fn the_first_row_in_view_can_be_copied_again_during_a_scroll() {
        for notch in [true, false] {
            for direction in [-1.0, 1.0] {
                let run = |arrives: bool| -> Vec<f64> {
                    let (mut list, store) = sixty_rows();
                    list.wheel(250.0, 140.0, -900.0);
                    list.frame(1.0);
                    if notch {
                        list.wheel_event(WheelEvent::new(0.0, direction * 300.0).at(250.0, 140.0).notch(true).ticks(Some(direction * 3.0)));
                    } else {
                        list.fling_xy(250.0, 140.0, 0.0, direction * 900.0);
                    }
                    list.frame(0.016);
                    let first = rows_in_view(&list)[0].0;
                    let followed = rows_in_view(&list)[2].0;
                    if arrives {
                        let name = (0..60).map(|at| list.state.row(at)).find(|row| row.hash == first).unwrap().preview.to_owned();
                        save(&store, &name);
                        list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
                    }
                    let at = (0..60).find(|&at| list.state.hash(at) == followed).unwrap();
                    (0..60).map(|_| { list.frame(0.016); at as f64 * f64::from(super::ROW_HEIGHT) - offset(&list) }).collect()
                };
                let (alone, with_clip) = (run(false), run(true));
                assert!((alone[59] - alone[0]).abs() > 100.0);
                for (frame, (alone, with_clip)) in alone.iter().zip(&with_clip).enumerate() {
                    assert!((alone - with_clip).abs() < 0.5, "notch {notch} {direction} frame {frame}: {alone} {with_clip}");
                }
            }
        }
    }

    #[test]
    fn a_row_gets_another_key_only_when_its_clip_is_copied_again() {
        let (mut list, store) = open_list(420.0, &["apple", "pear", "pineapple"]);
        let keys = |list: &Runtime<History>| -> Vec<String> { (0..3).map(|at| list.state.row_key(at)).collect() };
        let before = keys(&list);
        assert!(before[0] != before[1] && before[1] != before[2] && before[0] != before[2]);
        store.change(&[list.state.hash(1)], Change::Pin).unwrap();
        send_list(&mut list, &store);
        assert_eq!(keys(&list), [before[1].clone(), before[0].clone(), before[2].clone()]);
        save(&store, "apple");
        send_list(&mut list, &store);
        assert_eq!(list.state.row(0).preview, "pear");
        assert_eq!(list.state.row(1).preview, "apple");
        assert_eq!(keys(&list)[0], before[1]);
        assert!(!before.contains(&keys(&list)[1]));
        assert_eq!(keys(&list)[2], before[0]);
    }

    #[test]
    fn several_lists_before_a_frame_keep_the_highlighted_clip_or_the_rows_in_view() {
        for (picked, scroll) in [(30, 0.0), (30, -73.0), (30, 40.0), (30, -607.0)] {
            for last in ["the clip again", "another clip", "the first row again", "a pin"] {
                let (mut list, store) = sixty_rows();
                list.update(|s, tx| s.move_to(picked, tx));
                list.frame(0.016);
                list.wheel(250.0, 140.0, scroll);
                list.frame(1.0);
                let clip = highlighted(&list).1.to_owned();
                let was_in_view = place_in_view(&list, picked).is_some();
                assert_eq!(was_in_view, picked == 30 && scroll <= 0.0 && scroll > -100.0);
                let before = rows_in_view(&list);
                let first = (0..60).map(|at| list.state.row(at)).find(|row| row.hash == before[0].0).unwrap().preview.to_owned();
                // Every list comes in its own update, as the tray sends them.
                let send = |list: &mut Runtime<History>| list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
                for round in 0..2 {
                    save(&store, &clip);
                    save(&store, &format!("new {round}"));
                    send(&mut list);
                }
                match last {
                    "the clip again" => { save(&store, &clip); save(&store, "new 2"); }
                    "another clip" => save(&store, "new 2"),
                    "the first row again" => save(&store, &first),
                    _ => store.change(&[list.state.hash(0)], Change::Pin).unwrap(),
                }
                send(&mut list);
                list.frame(0.016);
                assert_eq!(highlighted(&list).1, clip);
                assert_eq!(place_in_view(&list, list.state.picked).is_some(), was_in_view, "{scroll}, then {last}");
                if !was_in_view {
                    let now = rows_in_view(&list);
                    for (hash, top) in &before[1..] {
                        let moved = now.iter().find(|row| row.0 == *hash).map(|row| row.1 - top);
                        assert!(moved.is_some_and(|moved| moved.abs() < 0.5), "{scroll}, then {last}: {moved:?}");
                    }
                }
                // Nothing that the lists asked for is left to disturb a later scroll.
                let from = offset(&list);
                list.wheel_event(WheelEvent::new(0.0, -300.0).at(250.0, 140.0).notch(true).ticks(Some(-3.0)));
                (0..60).for_each(|_| _ = list.frame(0.016));
                assert!((offset(&list) - from - 300.0).abs() < 0.5, "{scroll}, then {last}: {from} {}", offset(&list));
            }
        }
    }

    #[test]
    fn pins_copies_and_pastes_never_give_two_rows_the_same_key() {
        let limits = Limits { items: u64::MAX, bytes: u64::MAX, age_ms: u64::MAX };
        let store = Store::memory();
        let mut state = History::new(Box::new(|| ()));
        let mut before: Vec<(u64, String)> = Vec::new();
        let mut prev_newest: Option<u64> = None;
        let mut now = 1_000;
        for round in 0..400 {
            // The clock stands still, goes on, or goes back.
            now = [now, now + 1, now + 700, now - 300][round * 7 % 4];
            let some = before.get(round * 5 % before.len().max(1)).map(|row| row.0);
            let mut copied = None;
            match (round % 5, some) {
                (1, Some(hash)) => store.change(&[hash], Change::Pin).unwrap(),
                (2, Some(hash)) => {
                    store.promote(hash, now, limits).unwrap();
                    copied = some;
                }
                (3, Some(hash)) => store.change(&[hash], if round % 3 == 0 { Change::Remove } else { Change::Unpin }).unwrap(),
                _ => {
                    let name = format!("item {}", round * 13 % 29);
                    let clip = Clip { kind: Kind::Text, size: (0, 0), text: name.clone(), formats: vec![("text".into(), name.into())] };
                    store.save(clip, now, limits).unwrap();
                }
            }
            let raw = Index::from_bytes(store.list().unwrap());
            let newest = raw.matches().first().map(|&at| raw.hash(at));
            if copied.is_none() && matches!(round % 5, 0 | 4) {
                copied = newest;
            }
            state.replace_list(raw);
            let rows: Vec<(u64, String)> = (0..state.index.matches().len()).map(|at| (state.hash(at), state.row_key(at))).collect();
            let keys: std::collections::HashSet<&str> = rows.iter().map(|row| &*row.1).collect();
            assert_eq!(keys.len(), rows.len());
            for (at, (hash, key)) in before.iter().enumerate() {
                let Some((_, now)) = rows.iter().find(|row| row.0 == *hash) else { continue };
                // The newest clip stays where it is when copied again at the same time, so its key does not matter.
                if prev_newest != Some(*hash) || copied != Some(*hash) {
                    assert_eq!(now != key, copied == Some(*hash), "round {round}, row {at}");
                }
            }
            prev_newest = newest;
            before = rows;
        }
    }

    #[test]
    fn clips_with_nearly_the_same_hash_are_not_taken_for_each_other() {
        // These two pairs agree in the low and in the high 40 bits.
        for (one, two, differ) in [("clip 2266255", "clip 2321308", !0 << 40), ("clip 2366772", "clip 568091", !0 >> 40)] {
            for (highlight, copied) in [(29, 29), (29, 30), (30, 29), (30, 30)] {
                let mut names: Vec<String> = (0..60).map(|at| format!("item {at}")).collect();
                (names[30], names[29]) = (one.into(), two.into());
                let (mut list, store) = open_list(240.0, &names.iter().map(String::as_str).collect::<Vec<_>>());
                assert_eq!((list.state.hash(29) ^ list.state.hash(30)) & !differ, 0u64);
                list.update(|s, tx| s.move_to(30, tx));
                list.update(|s, tx| s.move_to(highlight, tx));
                list.frame(0.016);
                let (clip, place) = (highlighted(&list).1.to_owned(), place_in_view(&list, highlight));
                assert!(place.is_some());
                let again = list.state.row(copied).preview.to_owned();
                for round in 0..2 {
                    save(&store, &again);
                    // Enough above it that the top of the list does not limit its place.
                    (0..5).for_each(|at| save(&store, &format!("new {round} {at}")));
                    list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
                }
                list.frame(0.016);
                assert_eq!(highlighted(&list).1, clip);
                assert_eq!(place_in_view(&list, list.state.picked), place, "{clip} after {again}");
            }
        }
    }

    #[test]
    fn a_clip_copied_again_a_round_number_of_times_later_is_another_row() {
        for after in [1u64 << 24, 2 << 24, 1 << 32, 1 << 40] {
            for (scroll, first) in [(0.0, false), (-607.0, true), (-607.0, false)] {
                let (mut list, store) = sixty_rows();
                list.update(|s, tx| s.move_to(30, tx));
                list.frame(0.016);
                list.wheel(250.0, 140.0, scroll);
                list.frame(1.0);
                let (before, clip) = (rows_in_view(&list), highlighted(&list).1.to_owned());
                let was_in_view = place_in_view(&list, 30).is_some();
                let row = (0..60).map(|at| list.state.row(at)).find(|row| if first { row.hash == before[0].0 } else { row.preview == clip }).unwrap();
                let (hash, name, time) = (row.hash, row.preview.to_owned(), row.time + after);
                let limits = Limits { items: u64::MAX, bytes: u64::MAX, age_ms: u64::MAX };
                store.save(Clip { kind: Kind::Text, size: (0, 0), text: name.clone(), formats: vec![("text".into(), name.into())] }, time, limits).unwrap();
                save(&store, "new");
                send_list(&mut list, &store);
                assert_eq!((list.state.hash(1), list.state.time(1)), (hash, time));
                assert_eq!(highlighted(&list).1, clip);
                assert_eq!(place_in_view(&list, list.state.picked).is_some(), was_in_view, "{after} {scroll} {first}");
                if !was_in_view {
                    let now = rows_in_view(&list);
                    for (hash, top) in before.iter().filter(|row| row.0 != hash) {
                        assert!(now.iter().any(|row| row.0 == *hash && (row.1 - top).abs() < 0.5), "{after} {scroll} {first}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_clip_highlighted_between_two_lists_is_in_view() {
        let (mut list, store) = sixty_rows();
        list.update(|s, tx| s.move_to(30, tx));
        list.frame(0.016);
        let (clip, above) = (highlighted(&list).1.to_owned(), list.state.row(29).preview.to_owned());
        assert!(place_in_view(&list, 29).is_some() && place_in_view(&list, 30).is_some());
        for round in 0..2 {
            for name in [&*clip, &above, &format!("new {round}")] { save(&store, name); }
            list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
            if round == 0 {
                assert_eq!(highlighted(&list), (2, &*clip));
                list.update(|s, tx| s.move_to(1, tx));
            }
        }
        list.frame(0.016);
        assert_eq!(highlighted(&list).1, above);
        assert!(place_in_view(&list, list.state.picked).is_some());
    }

    #[test]
    fn a_list_can_be_emptied_in_the_update_that_brought_it() {
        for (picked, scroll) in [(30, 0.0), (30, -607.0), (59, 0.0), (1, 0.0)] {
            for then in ["empty", "short", "search"] {
                let (mut list, store) = sixty_rows();
                list.update(|s, tx| s.move_to(picked, tx));
                list.frame(0.016);
                list.wheel(250.0, 140.0, scroll);
                list.frame(1.0);
                save(&store, highlighted(&list).1);
                save(&store, "new");
                let one = store.list().unwrap();
                match then {
                    "empty" => { store.clear().unwrap(); }
                    "short" => store.change(&(2..60).map(|at| list.state.hash(at)).collect::<Vec<_>>(), Change::Remove).unwrap(),
                    _ => {}
                }
                let two = store.list().unwrap();
                list.update(|s, tx| {
                    s.receive(ToWindow::List(one, 0), tx);
                    if then == "search" {
                        s.query.text = "nothing has this".into();
                        s.search();
                    } else {
                        s.receive(ToWindow::List(two, 0), tx);
                    }
                });
                list.frame(0.016);
                let rows = list.state.index.matches().len();
                assert_eq!(rows == 0, then != "short", "{then}");
                assert!(list.state.picked < rows.max(1));
            }
        }
    }

    /// Runs what `deliver` put in the queue, as the window does before it hears the next key.
    fn receive_queued(list: &mut Runtime<History>) {
        list.drain_headless_handle_updates();
    }

    #[test]
    fn a_key_right_after_a_list_keeps_its_row_in_view() {
        // Every row goes to the front or away while it is the first in view, and the highlight is at an edge.
        for (ups, key) in [(5, Key::Up), (4, Key::Up), (2, Key::PageUp), (0, Key::Down), (0, Key::Tab)] {
            for gone in [false, true] {
                for wayland in [false, true] {
                    let app = super::App::new(super::AppSpec::new("test", (560.0, 240.0), || unreachable!(), view)).init(|| History::new(Box::new(|| ())));
                    let window = app.handle();
                    let mut list = app.headless_runtime((560.0, 240.0), Env::default());
                    let (store, mut shown) = (Store::memory(), std::sync::Weak::new());
                    (0..60).for_each(|at| save(&store, &format!("item {at}")));
                    super::deliver(&window, ToWindow::List(store.list().unwrap(), 0), &mut shown);
                    super::deliver(&window, ToWindow::Show(Page::List { spot: None, into: 0 }), &mut shown);
                    receive_queued(&mut list);
                    list.frame(0.016);
                    (0..20).for_each(|_| press(&mut list, Key::Down));
                    (0..ups).for_each(|_| press(&mut list, Key::Up));
                    let first = (0..60).find(|&at| at as f64 * 34.0 + 33.9 > offset(&list)).unwrap();
                    if gone { store.change(&[list.state.hash(first)], Change::Remove).unwrap() } else { save(&store, list.state.row(first).preview) }
                    let message = ToWindow::List(store.list().unwrap(), 0);
                    if wayland && cfg!(target_os = "linux") {
                        #[cfg(target_os = "linux")]
                        crate::linux::hear(&mut list, message);
                    } else {
                        super::deliver(&window, message, &mut shown);
                        receive_queued(&mut list);
                    }
                    list.key(KeyEvent { key: key.clone(), mods: Mods::default() });
                    list.frame(0.0);
                    list.frame(0.016);
                    assert!(place_in_view(&list, list.state.picked).is_some(), "{ups} {key:?} {gone} {wayland}");
                }
            }
        }
    }

    #[test]
    fn a_list_for_a_closed_window_waits_for_the_frame_that_shows_it() {
        let app = super::App::new(super::AppSpec::new("test", (560.0, 240.0), || unreachable!(), view)).init(|| History::new(Box::new(|| ())));
        let window = app.handle();
        let mut list = app.headless_runtime((560.0, 240.0), Env::default());
        list.frame(0.0);
        let (store, mut shown) = (Store::memory(), std::sync::Weak::new());
        save(&store, "apple");
        let show = || ToWindow::Show(Page::List { spot: None, into: 0 });
        for _ in 0..2 {
            super::deliver(&window, ToWindow::List(store.list().unwrap(), 0), &mut shown);
            receive_queued(&mut list);
            assert!(list.core().needs_commit());
            super::deliver(&window, show(), &mut shown);
            receive_queued(&mut list);
            assert!(list.core().needs_commit());
            // Both the list that is open and the one that a waiting message is about to open.
            super::deliver(&window, show(), &mut shown);
            super::deliver(&window, ToWindow::List(store.list().unwrap(), 0), &mut shown);
            receive_queued(&mut list);
            assert!(!list.core().needs_commit());
            list.update(|s, _| s.hide());
            list.frame(0.0);
        }
    }

    #[test]
    fn two_clips_with_one_time_have_their_own_rows() {
        use std::fs;

        // A pin and a clip can have the same file name. Reading both files again gives both a row.
        let folder = std::env::temp_dir().join(format!("clept-one-time-{}", std::process::id()));
        fs::remove_dir_all(&folder).ok();
        let secret = clept::files::Secret([7; 32]);
        let limits = Limits { items: u64::MAX, bytes: u64::MAX, age_ms: u64::MAX };
        let copy = |store: &Store, name: &str, time| store.save(Clip { kind: Kind::Text, size: (0, 0), text: name.into(), formats: vec![("text".into(), name.into())] }, time, limits).unwrap();
        let (one, two) = (folder.join("one"), folder.join("two"));
        let (first, second) = (Store::open(&one, &secret).unwrap(), Store::open(&two, &secret).unwrap());
        (0..40).for_each(|at| copy(&first, &format!("item {at}"), 1000 + at * 10));
        copy(&second, "other", 1200);
        let index = Index::from_bytes(first.list().unwrap());
        let pinned = index.matches().iter().map(|&at| index.row(at)).find(|row| row.time == 1200).unwrap().hash;
        first.change(&[pinned], Change::Pin).unwrap();
        drop((first, second));
        let name = fs::read_dir(two.join("clips")).unwrap().next().unwrap().unwrap().file_name();
        fs::copy(two.join("clips").join(&name), one.join("clips").join(&name)).unwrap();
        fs::remove_file(one.join("index")).unwrap();
        let store = Store::open(&one, &secret).unwrap();

        let mut list = list((560.0, 240.0));
        send_list(&mut list, &store);
        list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 0 }), tx));
        list.frame(0.016);
        let rows = list.state.index.matches().len();
        assert_eq!(rows, 41);
        let tied: Vec<usize> = (0..rows).filter(|&at| list.state.time(at) == 1200).collect();
        assert_eq!(tied.len(), 2);
        assert_eq!(tied[0], 0);
        assert_ne!(list.state.row_key(tied[0]), list.state.row_key(tied[1]));
        for key in [Key::Down, Key::Up] {
            for _ in 1..rows {
                press(&mut list, key.clone());
                assert!(place_in_view(&list, list.state.picked).is_some(), "{key:?} {}", list.state.picked);
            }
        }
        drop(store);
        fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn the_next_clip_takes_the_place_of_a_highlighted_one_that_is_gone() {
        // The rows of 60 that go, the row that is copied again, and what is highlighted then and where its row is.
        for (gone, again, text, y) in [(15..19, None, "item 40", 120.0), (18..19, Some(19), "item 39", 86.0), (15..60, None, "item 45", 154.0)] {
            for wayland in [false, true] {
                let app = super::App::new(super::AppSpec::new("test", (560.0, 240.0), || unreachable!(), view)).init(|| History::new(Box::new(|| ())));
                let window = app.handle();
                let mut list = app.headless_runtime((560.0, 240.0), Env::default());
                let (store, mut shown) = (Store::memory(), std::sync::Weak::new());
                (0..60).for_each(|at| save(&store, &format!("item {at}")));
                super::deliver(&window, ToWindow::List(store.list().unwrap(), 0), &mut shown);
                super::deliver(&window, ToWindow::Show(Page::List { spot: None, into: 0 }), &mut shown);
                receive_queued(&mut list);
                list.frame(0.016);
                (0..20).for_each(|_| press(&mut list, Key::Down));
                (0..2).for_each(|_| press(&mut list, Key::Up));
                store.change(&gone.clone().map(|at| list.state.hash(at)).collect::<Vec<_>>(), Change::Remove).unwrap();
                if let Some(at) = again {
                    save(&store, list.state.row(at).preview);
                }
                let message = ToWindow::List(store.list().unwrap(), 0);
                if wayland && cfg!(target_os = "linux") {
                    #[cfg(target_os = "linux")]
                    crate::linux::hear(&mut list, message);
                } else {
                    super::deliver(&window, message, &mut shown);
                    receive_queued(&mut list);
                }
                list.frame(0.016);
                assert_eq!((highlighted(&list).1, place_in_view(&list, list.state.picked)), (text, Some(y)), "{gone:?} {again:?} {wayland}");
            }
        }
    }

    #[test]
    fn row_keys_keep_all_of_the_hash_and_the_time() {
        const LETTERS: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz-_";
        let read = |half: &str| half.chars().rev().fold(0u128, |sum, letter| sum << 6 | LETTERS.find(letter).unwrap() as u128);
        let numbers: Vec<u64> = [0, u64::MAX, 0x0123_4567_89ab_cdef].into_iter().chain((0..64).map(|bit| 1u64 << bit)).collect();
        for &hash in &numbers {
            for &time in &numbers {
                let key = super::row_key(hash, time);
                assert_eq!(key.len(), 22);
                assert_eq!((read(&key[..11]), read(&key[11..])), (hash.into(), time.into()));
            }
        }
    }

    #[test]
    fn only_a_search_that_keeps_the_same_rows_can_reuse_their_keys() {
        let mut list = list((560.0, 420.0));
        let store = Store::memory();
        for name in ["apple", "apricot", "pear"] {
            let clip = Clip { kind: Kind::Text, size: (0, 0), text: name.into(), formats: vec![("text".into(), name.into())] };
            store.save(clip, 1, Limits { items: 20, bytes: 4096, age_ms: 60_000 }).unwrap();
        }
        list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
        list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 0 }), tx));
        list.frame(0.0);
        let version = list.state.found_version;
        list.paste("a");
        list.frame(0.0);
        assert_eq!(list.state.found_version, version);
        list.paste("p");
        list.frame(0.0);
        assert_eq!(list.state.index.matches().len(), 2);
        list.paste("p");
        list.frame(0.0);
        let apple = list.state.row_key(0);
        assert!(list.core_mut().find(&apple).is_some());
        let version = list.state.found_version;
        list.paste("le");
        list.frame(0.0);
        assert_eq!(list.state.found_version, version);
        list.key(KeyEvent { key: Key::Command('a'), mods: Mods::CMD });
        list.paste("pear");
        list.frame(0.0);
        assert_eq!(list.state.row(0).preview, "pear");
        assert!(list.core_mut().find(&apple).is_none());
    }

    #[test]
    fn a_full_history_replaces_the_row_keys_even_when_the_count_stays_the_same() {
        let mut list = list((560.0, 420.0));
        let store = Store::memory();
        let mut first = None;
        for name in ["apple", "pear", "plum"] {
            let clip = Clip { kind: Kind::Text, size: (0, 0), text: name.into(), formats: vec![("text".into(), name.into())] };
            store.save(clip, 1, Limits { items: 2, bytes: 4096, age_ms: 60_000 }).unwrap();
            list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
            list.frame(0.0);
            let key = list.state.row_key(0);
            assert!(list.core_mut().find(&key).is_some());
            first.get_or_insert(key);
        }
        assert!(list.core_mut().find(&first.unwrap()).is_none());
    }

    #[test]
    fn every_edge_and_corner_can_be_dragged() {
        for (width, height) in [(360.0, 240.0), (560.0, 420.0), (1900.0, 1000.0)] {
            let mut list = list((width, height));
            assert_eq!(list.state.size.get(), (width, height));
            for (x, y, cursor, edge) in [
                (width / 2.0, 1.0, Cursor::ResizeNs, ResizeEdge::North),
                (width / 2.0, height - 1.0, Cursor::ResizeNs, ResizeEdge::South),
                (1.0, height / 2.0, Cursor::ResizeEw, ResizeEdge::West),
                (width - 1.0, height / 2.0, Cursor::ResizeEw, ResizeEdge::East),
                (1.0, 1.0, Cursor::ResizeNwse, ResizeEdge::NorthWest),
                (width - 1.0, height - 1.0, Cursor::ResizeNwse, ResizeEdge::SouthEast),
                (width - 1.0, 1.0, Cursor::ResizeNesw, ResizeEdge::NorthEast),
                (1.0, height - 1.0, Cursor::ResizeNesw, ResizeEdge::SouthWest),
            ] {
                list.pointer_move_with(x, y, PointerKind::Mouse, 0, None);
                assert_eq!(list.cursor(), cursor, "{x}, {y}");
                list.pointer_down_with(x, y, PointerKind::Mouse, 0, None);
                list.frame(0.0);
                assert_eq!(list.core_mut().take_window_resize_drag(), Some(edge), "{x}, {y}");
                assert_eq!(list.state.dragged_from.take(), Some((width, height)), "{x}, {y}");
                list.pointer_up_with(x, y, PointerKind::Mouse, 0, None);
                list.frame(0.0);
            }
            // Beside the scroll bar's outer edge, which starts where the edge of the list ends.
            let (x, y) = (width - super::GRIP - 1.0, height / 2.0);
            list.pointer_move_with(x, y, PointerKind::Mouse, 0, None);
            assert_ne!(list.cursor(), Cursor::ResizeEw);
            list.pointer_down_with(x, y, PointerKind::Mouse, 0, None);
            list.frame(0.0);
            assert_eq!(list.core_mut().take_window_resize_drag(), None);
            assert_eq!(list.state.dragged_from, None);
        }
    }

    #[test]
    fn the_keys_work_after_a_press_anywhere() {
        let (width, height) = (560.0, 420.0);
        let first_row = super::FIELD_HEIGHT + 1.0 + super::ROW_HEIGHT / 2.0;
        let press = |list: &mut Runtime<History>, x, y| {
            list.pointer_down_with(x, y, PointerKind::Mouse, 0, None);
            list.frame(0.0);
            list.pointer_up_with(x, y, PointerKind::Mouse, 0, None);
            list.frame(0.0);
        };
        let mut dead = Vec::new();
        for (place, x, y, mods) in [
            ("an edge", width - 1.0, height / 2.0, Mods::default()),
            ("a corner", width - 1.0, height - 1.0, Mods::default()),
            ("beside the search field", 4.0, 26.0, Mods::default()),
            ("the line under it", 200.0, super::FIELD_HEIGHT + 0.5, Mods::default()),
            ("below the last row", 200.0, height - 40.0, Mods::default()),
            ("a row, to mark it", 200.0, first_row, Mods::CMD),
        ] {
            let mut list = list((width, height));
            let store = Store::memory();
            for name in ["one", "two", "three"] {
                let clip = Clip { kind: Kind::Text, size: (0, 0), text: name.into(), formats: vec![("text".into(), name.into())] };
                store.save(clip, 1, Limits { items: u64::MAX, bytes: u64::MAX, age_ms: u64::MAX }).unwrap();
            }
            list.state.replace_list(Index::from_bytes(store.list().unwrap()));
            list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 0 }), tx));
            list.frame(0.0);
            list.pointer_move_with(x, y, PointerKind::Mouse, 0, None);
            list.key(KeyEvent { key: Key::Down, mods: Mods::default() });
            list.frame(0.0);
            assert_eq!(list.state.picked, 1, "before any press");
            list.key(KeyEvent { key: Key::Up, mods: Mods::default() });
            list.core_mut().physical_input(PhysicalInput::Modifiers(mods));
            press(&mut list, x, y);
            list.core_mut().physical_input(PhysicalInput::Modifiers(Mods::default()));
            list.key(KeyEvent { key: Key::Down, mods: Mods::default() });
            list.frame(0.0);
            if list.state.picked != 1 {
                dead.push(place);
            }
            // With a panel over the list, the same press closes the panel.
            if mods == Mods::default() {
                press(&mut list, width - 58.0, 26.0);
                assert!(list.state.over.is_some(), "the button for the shortcuts");
                press(&mut list, x, y);
                assert!(list.state.over.is_none(), "{place}");
                list.key(KeyEvent { key: Key::Down, mods: Mods::default() });
                list.frame(0.0);
                assert_eq!(list.state.picked, 2, "after a panel, {place}");
            }
        }
        assert!(dead.is_empty(), "after a press on {dead:?}");
    }

    #[test]
    fn all_previews_that_are_asked_for_are_kept() {
        for height in [240.0, 420.0, 1040.0, 2100.0, 4300.0] {
            // A quarter of a page on each side, plus a partial row at either end.
            let made = (height - super::FIELD_HEIGHT) * 1.5 / super::PICTURE_ROW_HEIGHT + 2.0;
            assert!(super::previews_max(height) as f32 > made, "{height}");
        }
    }

    #[test]
    fn an_old_preview_cannot_replace_the_new_size_or_survive_dismissal() {
        let mut list = list((560.0, 420.0));
        let request = super::PreviewRequest { hash: 7, time: 12, pinned: true, fit: (120, 56) };
        list.state.previews.get_mut().push(super::Asked { request, picture: None });
        let answer = |request| ToWindow::Preview {
            request, preview: Some(super::Preview { size: (1, 1), rgba: vec![0, 0, 0, 255] }),
        };
        assert!(list.update_if(|s, tx| s.receive(answer(request), tx)));
        let old = super::PreviewRequest { fit: (60, 28), ..request };
        assert!(!list.update_if(|s, tx| s.receive(ToWindow::Preview { request: old, preview: None }, tx)));
        assert!(list.state.previews.borrow()[0].picture.is_some());
        list.state.hide();
        assert!(!list.update_if(|s, tx| s.receive(answer(request), tx)));
        assert!(list.state.previews.borrow().is_empty());
    }

    #[test]
    fn font_preparation_stops_after_the_last_visible_label() {
        let store = Store::memory();
        for label in ["off screen 文", "보이는", "見える", "plain", "café"] {
            let clip = Clip { kind: Kind::Text, size: (0, 0), text: label.into(), formats: vec![("text".into(), label.into())] };
            store.save(clip, 1, Limits { items: 20, bytes: 4096, age_ms: 60_000 }).unwrap();
        }
        let index = Index::from_bytes(store.list().unwrap());
        let two = super::FIELD_HEIGHT + 1.0 + super::ROW_HEIGHT * 2.0;
        assert_eq!(super::font_sample(&index, two), "café\n");
        assert_eq!(super::font_sample(&index, two + 1.0), "café\n見える\n");
        // Kana in one row must not select a Japanese font for the next row.
        let four = two + 2.0 * super::ROW_HEIGHT;
        assert_eq!(super::font_sample(&index, four).lines().collect::<Vec<_>>(), ["café", "見える", "보이는"]);
    }

    #[test]
    fn the_hidden_list_lays_out_real_rows_without_requesting_pictures() {
        let store = Store::memory();
        let picture = Clip { kind: Kind::Image, size: (4, 4), text: String::new(), formats: vec![("png".into(), vec![1])] };
        store.save(picture, 1, Limits { items: 10, bytes: 4096, age_ms: 60_000 }).unwrap();
        let mut list = Runtime::new(History::new(Box::new(|| ())), view, (640.0, 320.0), Env::default());
        list.state.replace_list(Index::from_bytes(store.list().unwrap()));
        list.frame(0.0);
        let key = list.state.row_key(0);
        assert!(list.core_mut().find(&key).is_some());
        assert_eq!(list.state.size.get(), (640.0, 320.0));
        assert!(!list.state.open);
        assert!(list.state.previews.borrow().is_empty());
    }

    #[test]
    fn preview_work_starts_on_open_and_stays_within_the_first_page() {
        let store = Store::memory();
        let clip = Clip { kind: Kind::Image, size: (64, 64), text: String::new(), formats: vec![("png".into(), vec![1, 2, 3])] };
        for i in 1..=12 {
            let mut image = clip.clone();
            image.formats[0].1.push(i);
            store.save(image, 1, Limits { items: u64::MAX, bytes: u64::MAX, age_ms: u64::MAX }).unwrap();
        }
        // A newly started picker can receive the shortcut before its first layout.
        let mut list = Runtime::new(History::new(Box::new(|| ())), view, (1120.0, 240.0), Env::default());
        let mut panel = super::Panel::default();
        panel.settings.size = (1120, 240);
        list.update_if(|s, tx| s.receive(ToWindow::Settings(panel), tx));
        list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
        let show = |s: &mut History, tx: &mut super::Tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 0 }), tx);
        list.update_if(show);
        let pending = list.state.previews.get_mut();
        assert_eq!(pending.len(), 3);
        assert!(pending.iter().all(|asked| asked.request.fit == (320, 56)));
        list.state.hide();
        assert!(!list.update_if(|s, tx| s.receive(ToWindow::Prepare, tx)));
        list.frame(0.0);
        assert!(!list.state.open);
        assert_eq!(list.state.index.matches().len(), 12);
        assert!(list.state.previews.borrow().is_empty());
        list.update_if(show);
        // Two pictures and part of the third fit below the field before the first frame.
        let hashes: Vec<_> = list.state.previews.borrow().iter().map(|asked| asked.request.hash).collect();
        assert_eq!(hashes, [0, 1, 2].map(|i| list.state.row(i).hash));
        // After jumping past the first page every mounted row still has its request.
        list.frame(0.0);
        list.update(|s, tx| s.move_to(8, tx));
        list.frame(0.0);
        let cached: Vec<_> = list.state.previews.borrow().iter().map(|asked| asked.request.hash).collect();
        assert!(cached.len() <= 7 && cached.contains(&list.state.row(8).hash));
        for at in 0..12 {
            let hash = list.state.row(at).hash;
            let key = list.state.row_key(at);
            if list.core_mut().find(&key).is_some() {
                assert!(cached.contains(&hash), "missing preview for mounted row {at}");
            }
        }
    }

    #[test]
    fn a_drag_keeps_only_the_sides_it_moved() {
        // 1000 high, on a screen that has room for 800.
        assert_eq!(super::size_after((900, 1000), (900.0, 800.0), (700.4, 800.0)), (700, 1000));
        assert_eq!(super::size_after((900, 1000), (900.0, 800.0), (900.0, 600.0)), (900, 600));
        assert_eq!(super::size_after((900, 1000), (900.0, 800.0), (900.0, 800.0)), (900, 1000));
        assert_eq!(super::size_after((560, 420), (560.0, 420.0), (100.0, 50.0)), clept::settings::SIZE_MIN);
        assert_eq!(super::size_after((560, 420), (560.0, 420.0), (f32::NAN, f32::INFINITY)), (560, 420));
    }

    #[test]
    fn place_handles_extreme_coordinates_without_overflow() {
        let extreme = Some(Spot { x: i32::MAX, top: i32::MIN, bottom: i32::MAX });
        let [x, y, width, height] = super::place(extreme, SIZE, MAIN, 1.0);
        assert!(x >= 0 && y >= 0 && x + width <= 1920 && y + height <= 1040);
    }

    #[test]
    fn a_pause_lasts_ten_minutes() {
        let (now, second) = (Instant::now(), std::time::Duration::from_secs(1));
        let mut pause = super::Pause::default();
        assert!(!pause.runs(now));
        pause.start(now);
        assert!(pause.runs(now));
        assert!(pause.runs(now + 600 * second - second));
        assert!(!pause.runs(now + 600 * second));
    }

    #[test]
    fn ages_are_short() {
        let minute = 60_000;
        let hour = 60 * minute;
        for (ago, said) in [
            (0, "now"),
            (minute - 1, "now"),
            (minute, "1 min"),
            (hour - 1, "59 min"),
            (hour, "1 h"),
            (24 * hour - 1, "23 h"),
            (24 * hour, "1 day"),
            (48 * hour, "2 days"),
            (365 * 24 * hour, "365 days"),
        ] {
            assert_eq!(super::age(1_000_000, 1_000_000 + ago), said);
        }
        // The clock of the PC went back.
        assert_eq!(super::age(2, 1), "now");
    }

    #[test]
    fn next_age_tick_matches_bucket_transitions() {
        let base = 1_000_000u64;
        let minute = 60_000;
        let hour = 60 * minute;
        let day = 24 * hour;
        for now in [
            base - 500,
            base,
            base + 12_345,
            base + minute,
            base + 59 * minute + 59_999,
            base + hour,
            base + 23 * hour + 123,
            base + day,
            base + 5 * day + 999,
        ] {
            let tick = super::next_age_tick_ms(base, now);
            assert!(tick > now);
            assert_eq!(super::age_bucket(base, now), super::age_bucket(base, tick - 1));
            assert_ne!(super::age_bucket(base, now), super::age_bucket(base, tick));
        }
    }

    #[test]
    fn preloaded_preview_satisfies_open_without_duplicate_request() {
        let store = Store::memory();
        let clip = Clip { kind: Kind::Image, size: (64, 64), text: String::new(), formats: vec![("png".into(), vec![1, 2, 3])] };
        store.save(clip, 10, Limits { items: u64::MAX, bytes: u64::MAX, age_ms: u64::MAX }).unwrap();
        let mut list = Runtime::new(History::new(Box::new(|| ())), view, (560.0, 420.0), Env::default());
        list.update_if(|s, tx| s.receive(ToWindow::ListPrefix(store.list().unwrap()), tx));
        assert!(list.state.needs_full_list.get());
        let row = list.state.row(0);
        let request = super::PreviewRequest { hash: row.hash, time: row.time, pinned: row.pinned, fit: (160, 56) };
        let preview = super::Preview { size: (1, 1), rgba: vec![10, 20, 30, 255] };
        assert!(!list.update_if(|s, tx| s.receive(ToWindow::PreloadPreview { request, preview: Some(preview) }, tx)));
        list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 0 }), tx));
        assert_eq!(list.state.previews.borrow().len(), 1);
        assert!(list.state.previews.borrow()[0].picture.is_some());
        list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
        assert!(!list.state.needs_full_list.get());
    }

    #[test]
    fn hex_color_clips_render_swatches_while_other_clips_do_not() {
        use rune::render::cpu_boot::{Scene, Target, paint};

        let store = Store::memory();
        let limits = Limits { items: 10, bytes: 65_536, age_ms: u64::MAX };
        // Saved oldest to newest so row 0 is #ff0000 (picked), row 1 is #00000080,
        // row 2 is #00ff0080, row 3 is plain text, and row 4 is a Files clip named #ff0000.
        for (time, kind, size, text) in [
            (1, Kind::Files, (1, 0), "#ff0000"),
            (2, Kind::Text, (0, 0), "hello world"),
            (3, Kind::Text, (0, 0), "#00ff0080"),
            (4, Kind::Text, (0, 0), "#00000080"),
            (5, Kind::Text, (0, 0), "#ff0000"),
        ] {
            let fmt = if kind == Kind::Files { "files" } else { "text" };
            let clip = Clip { kind, size, text: text.into(), formats: vec![(fmt.into(), text.into())] };
            store.save(clip, time, limits).unwrap();
        }

        let render = |dark: bool| {
            let text = rune::text::TextSystem::for_window(super::FONTS, ("Inter", "ui-monospace"));
            let mut list = Runtime::with_text_hosted(History::new(Box::new(|| ())), view, (560.0, 260.0), Env::new(dark, 1.0), text);
            list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
            list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 0 }), tx));
            list.frame(0.0);
            let core = list.core();
            let (w, h) = (560u32, 260u32);
            let mut pixels = vec![0u8; (w * h * 4) as usize];
            let scene = Scene::new(&core.instances, &core.text.atlas, &core.images, (w, h), [0.0; 4])
                .spatial_nodes(core.spatial_nodes());
            paint(&scene, &mut Target::new(&mut pixels, w, h), 1).unwrap();
            pixels
        };

        let sample = |pixels: &[u8], x: usize, y: usize| -> [u8; 4] {
            let i = (y * 560 + x) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
        };
        let swatch_interior = |row: usize| {
            let top = 52 + row * 34;
            (18..28usize).flat_map(move |x| (top + 12..top + 22usize).map(move |y| (x, y)))
        };

        let light = render(false);
        // Row 0 (#ff0000, picked): solid red interior and visible light border on picked row.
        for (x, y) in swatch_interior(0) {
            assert_eq!(sample(&light, x, y), [0, 0, 255, 255], "row 0 swatch pixel ({x},{y})");
        }
        let picked_border = sample(&light, 16, 52 + 17);
        assert!(picked_border[2] == 255 && picked_border[0] > 0 && picked_border[1] > 0, "got {picked_border:?}");
        // Row 1 (#00000080, unpicked): exact sRGB composite over white (#7f7f7f, not linear #bbbbbb).
        for (x, y) in swatch_interior(1) {
            assert_eq!(sample(&light, x, y), [127, 127, 127, 255], "row 1 swatch pixel ({x},{y})");
        }
        assert_ne!(sample(&light, 16, 52 + 34 + 17), [127, 127, 127, 255]);
        // Row 2 (#00ff0080, unpicked): exact sRGB composite over white (#7fff7f -> BGRA [127, 255, 127, 255]).
        for (x, y) in swatch_interior(2) {
            assert_eq!(sample(&light, x, y), [127, 255, 127, 255], "row 2 swatch pixel ({x},{y})");
        }
        // Row 3 ("hello world"): no swatch; interior contains light ground pixels.
        assert!(swatch_interior(3).any(|(x, y)| sample(&light, x, y) == [255, 255, 255, 255]));
        // Row 4 (Files clip "#ff0000"): never renders a red color swatch.
        assert!(swatch_interior(4).all(|(x, y)| {
            let [b, g, r, _] = sample(&light, x, y);
            !(r > 200 && g < 50 && b < 50)
        }));

        let dark = render(true);
        // Row 2 (#00ff0080) in dark mode matches exact sRGB composite over #171719 ([11, 139, 12] -> BGRA [12, 139, 11, 255]).
        for (x, y) in swatch_interior(2) {
            assert_eq!(sample(&dark, x, y), [12, 139, 11, 255], "dark row 2 swatch pixel ({x},{y})");
        }
    }

    #[test]
    fn preview_opens_with_space_when_empty_and_f3_anytime_and_restores_focus() {
        let (mut list, _store) = open_list(420.0, &["apple", "pear", "plum"]);
        let plum = list.state.hash(0);

        // Space on empty search opens preview without typing into search.
        press(&mut list, Key::Text(" ".into()));
        assert!(list.state.query.text.is_empty());
        assert!(matches!(&list.state.over, Some(super::Over::Preview(p)) if p.hash == plum));

        // Space again closes preview and restores focus to search.
        press(&mut list, Key::Text(" ".into()));
        assert!(list.state.over.is_none());
        press(&mut list, Key::Down);
        assert_eq!(list.state.picked, 1);

        // Typing into search lets Space insert a literal space instead of opening preview.
        list.paste("apple");
        list.frame(0.016);
        press(&mut list, Key::Text(" ".into()));
        assert_eq!(list.state.query.text, "apple ");
        assert!(list.state.over.is_none());

        // F3 opens preview even while search has text, and F3 closes it back to search.
        let apple = list.state.hash(0);
        press(&mut list, Key::Function(3));
        assert!(matches!(&list.state.over, Some(super::Over::Preview(p)) if p.hash == apple));
        press(&mut list, Key::Function(3));
        assert!(list.state.over.is_none());

        // Clicking inside the preview keeps it open; clicking outside closes it and restores focus.
        press(&mut list, Key::Function(3));
        assert!(list.state.over.is_some());
        list.pointer_down_with(280.0, 210.0, PointerKind::Mouse, 0, None);
        list.frame(0.016);
        list.pointer_up_with(280.0, 210.0, PointerKind::Mouse, 0, None);
        list.frame(0.016);
        assert!(list.state.over.is_some());

        list.pointer_down_with(4.0, 4.0, PointerKind::Mouse, 0, None);
        list.frame(0.016);
        list.pointer_up_with(4.0, 4.0, PointerKind::Mouse, 0, None);
        list.frame(0.016);
        assert!(list.state.over.is_none());

        // Escape also closes preview and returns focus cleanly.
        press(&mut list, Key::Function(3));
        assert!(list.state.over.is_some());
        press(&mut list, Key::Escape);
        assert!(list.state.over.is_none());
        press(&mut list, Key::Text("z".into()));
        assert_eq!(list.state.query.text, "apple z");
    }

    #[test]
    fn preview_navigation_drops_stale_replies_and_handles_enter_and_missing() {
        use clept::inspect::{InspectedClip, InspectedContent};

        let (mut list, _store) = open_list(420.0, &["first", "second", "third"]);
        let third = list.state.hash(0);
        let second = list.state.hash(1);

        // Open preview on row 0 ("third"), then step down to row 1 ("second").
        press(&mut list, Key::Text(" ".into()));
        assert!(matches!(&list.state.over, Some(super::Over::Preview(p)) if p.hash == third));
        press(&mut list, Key::Down);
        assert_eq!(list.state.picked, 1);
        assert!(matches!(&list.state.over, Some(super::Over::Preview(p)) if p.hash == second));

        // Stale reply for "third" is dropped cleanly without repaint.
        let stale = ToWindow::Inspected(InspectedClip {
            hash: third,
            content: InspectedContent::Text {
                text: "stale".into(),
                total_chars: 5,
                total_lines: 1,
                total_bytes: 5,
                truncated: false,
            },
        });
        assert!(!list.update_if(|s, tx| s.receive(stale, tx)));

        // Matching reply for "second" populates the overlay and renders cleanly.
        let fresh = ToWindow::Inspected(InspectedClip {
            hash: second,
            content: InspectedContent::Text {
                text: "line 1\nline 2".into(),
                total_chars: 13,
                total_lines: 2,
                total_bytes: 13,
                truncated: false,
            },
        });
        assert!(list.update_if(|s, tx| s.receive(fresh, tx)));
        list.frame(0.016);
        assert!(matches!(
            &list.state.over,
            Some(super::Over::Preview(p)) if matches!(&p.body, clept::inspect::PreviewBody::Text { content, .. } if content == "line 1\nline 2")
        ));

        // Missing reply leaves Enter as a safe no-op rather than closing/pasting.
        let missing = ToWindow::Inspected(InspectedClip { hash: second, content: InspectedContent::Missing });
        assert!(list.update_if(|s, tx| s.receive(missing, tx)));
        list.frame(0.016);
        press(&mut list, Key::Enter);
        assert!(list.state.open);
        assert!(list.state.over.is_some());

        // Stepping up to "third" (Loading) and pressing Shift+Enter pastes and closes the list.
        press(&mut list, Key::Up);
        assert_eq!(list.state.picked, 0);
        list.key(KeyEvent { key: Key::Enter, mods: Mods::SHIFT });
        list.frame(0.016);
        assert!(!list.state.open);
        assert!(list.state.over.is_none());

        // Reply arriving after close is dropped cleanly.
        let late = ToWindow::Inspected(InspectedClip { hash: third, content: InspectedContent::Missing });
        assert!(!list.update_if(|s, tx| s.receive(late, tx)));
    }

    #[test]
    fn preview_keeps_navigation_synced_when_new_clip_prepends_above_row_zero() {
        let (mut list, store) = open_list(420.0, &["first", "second", "third"]);
        let third = list.state.hash(0);
        let second = list.state.hash(1);

        // Open preview on row 0 ("third").
        press(&mut list, Key::Text(" ".into()));
        assert_eq!(list.state.picked, 0);
        assert!(matches!(&list.state.over, Some(super::Over::Preview(p)) if p.hash == third));

        // A new clip ("fourth") arrives at row 0 while the preview of "third" is open.
        save(&store, "fourth");
        assert!(list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx)));
        list.frame(0.016);
        let fourth = list.state.hash(0);
        assert_eq!(list.state.picked, 1);
        assert_eq!(list.state.hash(1), third);
        assert!(matches!(&list.state.over, Some(super::Over::Preview(p)) if p.hash == third));

        // Down advances past "third" to "second" rather than reloading "third".
        press(&mut list, Key::Down);
        assert_eq!(list.state.picked, 2);
        assert!(matches!(&list.state.over, Some(super::Over::Preview(p)) if p.hash == second));

        // Up twice reaches the newly arrived "fourth" at row 0.
        press(&mut list, Key::Up);
        assert_eq!(list.state.picked, 1);
        assert!(matches!(&list.state.over, Some(super::Over::Preview(p)) if p.hash == third));
        press(&mut list, Key::Up);
        assert_eq!(list.state.picked, 0);
        assert!(matches!(&list.state.over, Some(super::Over::Preview(p)) if p.hash == fourth));
    }

    #[test]
    fn toggling_pins_on_top_reorders_rows_preserves_highlight_and_supports_deletion() {
        let (mut list, store) = open_list(420.0, &["alpha", "beta", "gamma", "delta"]);
        let names = |list: &Runtime<History>| {
            (0..list.state.index.matches().len())
                .map(|at| list.state.row(at).preview.to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&list), ["delta", "gamma", "beta", "alpha"]);
        let gamma = list.state.hash(1);
        let alpha = list.state.hash(3);
        store.change(&[alpha, gamma], Change::Pin).unwrap();
        send_list(&mut list, &store);
        assert!(list.state.panel.settings.pins_on_top);
        assert_eq!(names(&list), ["gamma", "alpha", "delta", "beta"]);
        assert_eq!(highlighted(&list), (0, "gamma"));

        // Turn pins-on-top off while row 0 is highlighted: rows return to chronological order, row 0 updates.
        let version_before = list.state.found_version;
        let mut panel = super::Panel::default();
        panel.settings.pins_on_top = false;
        list.update_if(|s, tx| s.receive(ToWindow::Settings(panel.clone()), tx));
        list.frame(0.016);
        assert!(list.state.found_version > version_before);
        assert_eq!(names(&list), ["delta", "gamma", "beta", "alpha"]);
        assert_eq!(highlighted(&list), (0, "delta"));

        // Turn pins-on-top back on while row 0 is highlighted: pinned rows move to the top, row 0 updates.
        let version_before = list.state.found_version;
        panel.settings.pins_on_top = true;
        list.update_if(|s, tx| s.receive(ToWindow::Settings(panel.clone()), tx));
        list.frame(0.016);
        assert!(list.state.found_version > version_before);
        assert_eq!(names(&list), ["gamma", "alpha", "delta", "beta"]);
        assert_eq!(highlighted(&list), (0, "gamma"));

        // Highlight an unpinned row, then toggle pins-on-top off: highlight follows that clip.
        press(&mut list, Key::Down);
        press(&mut list, Key::Down);
        assert_eq!(highlighted(&list), (2, "delta"));
        let version_before = list.state.found_version;
        panel.settings.pins_on_top = false;
        list.update_if(|s, tx| s.receive(ToWindow::Settings(panel.clone()), tx));
        list.frame(0.016);
        assert!(list.state.found_version > version_before);
        assert_eq!(names(&list), ["delta", "gamma", "beta", "alpha"]);
        assert_eq!(highlighted(&list), (0, "delta"));

        // Highlight "beta" (row 2), then toggle pins-on-top back on: highlight follows "beta" to row 3.
        press(&mut list, Key::Down);
        press(&mut list, Key::Down);
        assert_eq!(highlighted(&list), (2, "beta"));
        panel.settings.pins_on_top = true;
        list.update_if(|s, tx| s.receive(ToWindow::Settings(panel.clone()), tx));
        list.frame(0.016);
        assert_eq!(names(&list), ["gamma", "alpha", "delta", "beta"]);
        assert_eq!(highlighted(&list), (3, "beta"));

        // Toggling while an active search narrows the list reorders filtered matches and keeps highlight.
        list.paste("l");
        list.frame(0.016);
        assert_eq!(names(&list), ["alpha", "delta"]);
        press(&mut list, Key::Down);
        assert_eq!(highlighted(&list), (1, "delta"));
        panel.settings.pins_on_top = false;
        list.update_if(|s, tx| s.receive(ToWindow::Settings(panel.clone()), tx));
        list.frame(0.016);
        assert_eq!(names(&list), ["delta", "alpha"]);
        assert_eq!(highlighted(&list), (0, "delta"));
        press(&mut list, Key::Down);
        assert_eq!(highlighted(&list), (1, "alpha"));
        panel.settings.pins_on_top = true;
        list.update_if(|s, tx| s.receive(ToWindow::Settings(panel.clone()), tx));
        list.frame(0.016);
        assert_eq!(names(&list), ["alpha", "delta"]);
        assert_eq!(highlighted(&list), (0, "alpha"));
        list.state.query.clear();
        list.update(|s, _| s.search());
        list.frame(0.016);

        // Cold-start ListPrefix with pins_on_top surfaces pinned rows beyond the raw chronological prefix.
        let full = store.list().unwrap();
        let prefix = Index::prefix_bytes(&full, 2, true).unwrap();
        list.update_if(|s, tx| s.receive(ToWindow::ListPrefix(prefix), tx));
        assert_eq!(names(&list), ["gamma", "alpha"]);
        list.update_if(|s, tx| s.receive(ToWindow::List(full, 0), tx));
        assert_eq!(names(&list), ["gamma", "alpha", "delta", "beta"]);

        // Deleting a row before a highlighted unpinned row with pins_on_top enabled preserves the highlight.
        list.state.panel.settings.ask_delete = false;
        list.update(|s, tx| s.move_to(3, tx));
        assert_eq!(highlighted(&list), (3, "beta"));
        let delta = list.state.hash(2);
        list.update(|s, tx| s.delete(vec![delta], tx));
        assert_eq!(names(&list), ["gamma", "alpha", "beta"]);
        assert_eq!(highlighted(&list), (2, "beta"));

        // Deleting the highlighted row moves highlight to the row that took its place.
        list.update(|s, tx| s.move_to(1, tx));
        assert_eq!(highlighted(&list), (1, "alpha"));
        let alpha_hash = list.state.hash(1);
        list.update(|s, tx| s.delete(vec![alpha_hash], tx));
        assert_eq!(names(&list), ["gamma", "beta"]);
        assert_eq!(highlighted(&list), (1, "beta"));
    }

    /// Captures real wire-encoded `ToTray` messages sent via `tell` during `run` and decodes them
    /// back through `ToTray::receive`.
    fn capture_sent<R>(run: impl FnOnce() -> R) -> (R, Vec<ToTray>) {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                super::TEST_PIPE.with(|pipe| *pipe.borrow_mut() = None);
            }
        }
        super::TEST_PIPE.with(|pipe| *pipe.borrow_mut() = Some(Vec::new()));
        let _reset = Reset;
        let out = run();
        let bytes = super::TEST_PIPE.with(|pipe| pipe.borrow_mut().take().unwrap_or_default());
        let mut cursor = std::io::Cursor::new(bytes);
        let mut messages = Vec::new();
        while (cursor.position() as usize) < cursor.get_ref().len() {
            messages.push(ToTray::receive(&mut cursor).expect("valid ToTray frame"));
        }
        (out, messages)
    }

    fn open_list_with(names: &[&str], into: i32) -> (Runtime<History>, Store) {
        let store = Store::memory();
        let limits = Limits { items: u64::MAX, bytes: u64::MAX, age_ms: u64::MAX };
        for name in names {
            let clip = Clip { kind: Kind::Text, size: (0, 0), text: (*name).into(), formats: vec![("text".into(), name.as_bytes().to_vec())] };
            store.save(clip, 1, limits).unwrap();
        }
        let mut list = list((560.0, 420.0));
        list.update_if(|s, tx| s.receive(ToWindow::List(store.list().unwrap(), 0), tx));
        list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into }), tx));
        list.frame(0.0);
        (list, store)
    }

    const DIGIT_CODES: [PhysicalKeyCode; 9] = [
        PhysicalKeyCode::Digit1,
        PhysicalKeyCode::Digit2,
        PhysicalKeyCode::Digit3,
        PhysicalKeyCode::Digit4,
        PhysicalKeyCode::Digit5,
        PhysicalKeyCode::Digit6,
        PhysicalKeyCode::Digit7,
        PhysicalKeyCode::Digit8,
        PhysicalKeyCode::Digit9,
    ];

    const US_SHIFTED: [char; 9] = ['!', '@', '#', '$', '%', '^', '&', '*', '('];

    fn primary_mods() -> Mods {
        if cfg!(target_os = "macos") { Mods::CMD | Mods::LOGO } else { Mods::CMD | Mods::CTRL }
    }

    #[test]
    fn ctrl_1_through_9_quick_pastes_matching_row() {
        let names: Vec<String> = (0..12).map(|i| format!("row {i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let (mut list, _store) = open_list_with(&refs, 42);
        let expected: Vec<u64> = (0..9).map(|i| list.state.hash(i)).collect();

        for (slot, (&digit, &physical)) in clept::quick_paste::DIGITS.iter().zip(&DIGIT_CODES).enumerate() {
            list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 42 }), tx));
            list.frame(0.0);
            let (_, sent) = capture_sent(|| {
                list.key_with(KeyEvent { key: Key::Command(digit), mods: primary_mods() }, physical, Some(digit));
                list.frame(0.0);
            });
            assert!(!list.state.open, "slot {slot} should close list");
            assert_eq!(
                sent,
                vec![ToTray::Pick { hashes: vec![expected[slot]], plain: false, into: 42 }],
                "slot {slot}"
            );
        }
    }

    #[test]
    fn ctrl_shift_1_through_9_quick_pastes_plain_text_across_layouts() {
        let names: Vec<String> = (0..12).map(|i| format!("row {i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let (mut list, _store) = open_list_with(&refs, 17);
        let expected: Vec<u64> = (0..9).map(|i| list.state.hash(i)).collect();
        let shifted_mods = primary_mods() | Mods::SHIFT;

        // US QWERTY: Ctrl+Shift+1..9 produces shifted symbols ('!'..'(') with Digit1..Digit9.
        for slot in 0..9 {
            list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 17 }), tx));
            list.frame(0.0);
            let (_, sent) = capture_sent(|| {
                list.key_with(
                    KeyEvent { key: Key::Command(US_SHIFTED[slot]), mods: shifted_mods },
                    DIGIT_CODES[slot],
                    Some(clept::quick_paste::DIGITS[slot]),
                );
                list.frame(0.0);
            });
            assert!(!list.state.open);
            assert_eq!(
                sent,
                vec![ToTray::Pick { hashes: vec![expected[slot]], plain: true, into: 17 }],
                "US shifted slot {slot}"
            );
        }

        // German QWERTZ: Ctrl+Shift+7 produces '/' while base is '7' and physical is Digit7.
        list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 17 }), tx));
        list.frame(0.0);
        let (_, sent) = capture_sent(|| {
            list.key_with(KeyEvent { key: Key::Command('/'), mods: shifted_mods }, PhysicalKeyCode::Digit7, Some('7'));
            list.frame(0.0);
        });
        assert_eq!(sent, vec![ToTray::Pick { hashes: vec![expected[6]], plain: true, into: 17 }]);

        // French AZERTY: unshifted Digit1 is '&', shifted Digit1 is '1'.
        list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 17 }), tx));
        list.frame(0.0);
        let (_, sent) = capture_sent(|| {
            list.key_with(KeyEvent { key: Key::Command('&'), mods: primary_mods() }, PhysicalKeyCode::Digit1, Some('&'));
            list.frame(0.0);
        });
        assert_eq!(sent, vec![ToTray::Pick { hashes: vec![expected[0]], plain: false, into: 17 }]);

        list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 17 }), tx));
        list.frame(0.0);
        let (_, sent) = capture_sent(|| {
            list.key_with(KeyEvent { key: Key::Command('1'), mods: shifted_mods }, PhysicalKeyCode::Digit1, Some('&'));
            list.frame(0.0);
        });
        assert_eq!(sent, vec![ToTray::Pick { hashes: vec![expected[0]], plain: true, into: 17 }]);

        // Headless fallback without physical key (US shifted symbol only).
        list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 17 }), tx));
        list.frame(0.0);
        let (_, sent) = capture_sent(|| {
            list.key(KeyEvent { key: Key::Command('#'), mods: shifted_mods });
            list.frame(0.0);
        });
        assert_eq!(sent, vec![ToTray::Pick { hashes: vec![expected[2]], plain: true, into: 17 }]);
    }

    #[test]
    fn quick_paste_uses_filtered_rows_and_ignores_out_of_range_and_extra_mods() {
        let (mut list, _store) =
            open_list_with(&["pear", "apple pie", "plum", "banana", "apple juice", "cherry"], 9);
        list.key(KeyEvent { key: Key::Text("apple".into()), mods: Mods::NONE });
        list.frame(0.0);
        assert_eq!(list.state.index.matches().len(), 2);
        let first_match = list.state.hash(0);
        let second_match = list.state.hash(1);

        // Out-of-range digit, digit 0, Alt/AltGr-modified chords, and key repeat all leave the list open.
        let (_, sent) = capture_sent(|| {
            list.key_with(KeyEvent { key: Key::Command('5'), mods: primary_mods() }, PhysicalKeyCode::Digit5, Some('5'));
            list.key_with(
                KeyEvent { key: Key::Command('#'), mods: primary_mods() | Mods::SHIFT },
                PhysicalKeyCode::Digit3,
                Some('3'),
            );
            list.key_with(KeyEvent { key: Key::Command('0'), mods: primary_mods() }, PhysicalKeyCode::Digit0, Some('0'));
            list.key_with(
                KeyEvent { key: Key::Command('1'), mods: primary_mods() | Mods::ALT },
                PhysicalKeyCode::Digit1,
                Some('1'),
            );
            list.set_key_modifier_state(KeyModifierState::default().with_alt_graph(true));
            list.key_with(KeyEvent { key: Key::Command('²'), mods: primary_mods() }, PhysicalKeyCode::Digit2, Some('2'));
            list.key_with(
                KeyEvent { key: Key::Command('²'), mods: primary_mods() | Mods::SHIFT },
                PhysicalKeyCode::Digit2,
                Some('2'),
            );
            list.set_key_modifier_state(KeyModifierState::default());
            list.physical_key_input(
                PhysicalInput::Key {
                    key: PhysicalKeyCode::Digit1,
                    mods: primary_mods(),
                    pressed: true,
                    repeat: true,
                    text: None,
                    consumed_mods: Default::default(),
                },
                KeyEvent { key: Key::Command('1'), mods: primary_mods() },
                Some('1'),
            );
            list.frame(0.0);
        });
        assert!(list.state.open);
        assert_eq!(list.state.query.text, "apple");
        assert!(sent.is_empty(), "unexpected messages: {sent:?}");

        // Ctrl+2 pastes the second *filtered* row, not the second unfiltered row.
        let (_, sent) = capture_sent(|| {
            list.key_with(KeyEvent { key: Key::Command('2'), mods: primary_mods() }, PhysicalKeyCode::Digit2, Some('2'));
            list.frame(0.0);
        });
        assert!(!list.state.open);
        assert_eq!(sent, vec![ToTray::Pick { hashes: vec![second_match], plain: false, into: 9 }]);

        // Reopen, filter again, and quick-paste row 1 as plain text.
        list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 9 }), tx));
        list.frame(0.0);
        list.key(KeyEvent { key: Key::Text("apple".into()), mods: Mods::NONE });
        list.frame(0.0);
        let (_, sent) = capture_sent(|| {
            list.key_with(
                KeyEvent { key: Key::Command('!'), mods: primary_mods() | Mods::SHIFT },
                PhysicalKeyCode::Digit1,
                Some('1'),
            );
            list.frame(0.0);
        });
        assert!(!list.state.open);
        assert_eq!(sent, vec![ToTray::Pick { hashes: vec![first_match], plain: true, into: 9 }]);
    }

    #[test]
    fn quick_paste_ignores_unrelated_marked_rows() {
        let (mut list, _store) = open_list_with(&["one", "two", "three", "four", "five"], 7);
        let target_hash = list.state.hash(3);

        // Mark rows 0 and 1.
        list.key(KeyEvent { key: Key::Tab, mods: Mods::NONE });
        list.key(KeyEvent { key: Key::Tab, mods: Mods::NONE });
        list.frame(0.0);
        assert_eq!(list.state.marked.len(), 2);
        assert!(!list.state.marked.contains(&target_hash));

        // Ctrl+4 must paste ONLY row 3, ignoring the two marked rows.
        let (_, sent) = capture_sent(|| {
            list.key_with(KeyEvent { key: Key::Command('4'), mods: primary_mods() }, PhysicalKeyCode::Digit4, Some('4'));
            list.frame(0.0);
        });
        assert!(!list.state.open);
        assert_eq!(sent, vec![ToTray::Pick { hashes: vec![target_hash], plain: false, into: 7 }]);

        // Same with Ctrl+Shift+4 (plain text).
        list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 7 }), tx));
        list.frame(0.0);
        list.key(KeyEvent { key: Key::Tab, mods: Mods::NONE });
        list.frame(0.0);
        assert_eq!(list.state.marked.len(), 1);
        let (_, sent) = capture_sent(|| {
            list.key_with(
                KeyEvent { key: Key::Command('$'), mods: primary_mods() | Mods::SHIFT },
                PhysicalKeyCode::Digit4,
                Some('4'),
            );
            list.frame(0.0);
        });
        assert!(!list.state.open);
        assert_eq!(sent, vec![ToTray::Pick { hashes: vec![target_hash], plain: true, into: 7 }]);
    }

    #[test]
    fn quick_paste_is_blocked_while_modal_overlay_is_open() {
        let (mut list, _store) = open_list_with(&["alpha", "beta", "gamma"], 3);

        // Shortcuts overlay open.
        list.update(|s, _| s.over = Some(super::Over::Shortcuts));
        list.frame(0.0);
        let (_, sent) = capture_sent(|| {
            list.key_with(KeyEvent { key: Key::Command('1'), mods: primary_mods() }, PhysicalKeyCode::Digit1, Some('1'));
            list.key_with(
                KeyEvent { key: Key::Command('!'), mods: primary_mods() | Mods::SHIFT },
                PhysicalKeyCode::Digit1,
                Some('1'),
            );
            list.frame(0.0);
        });
        assert!(list.state.open);
        assert!(matches!(list.state.over, Some(super::Over::Shortcuts)));
        assert!(sent.is_empty());

        // Close shortcuts cleanly before opening the delete confirmation overlay.
        list.key(KeyEvent { key: Key::Escape, mods: Mods::NONE });
        list.frame(0.0);
        assert!(list.state.over.is_none());

        // Delete confirmation overlay open.
        let hash = list.state.hash(0);
        list.update(|s, _| s.over = Some(super::Over::Delete { hashes: vec![hash], preview: Some("gamma".into()), pause: false }));
        list.frame(0.0);
        let (_, sent) = capture_sent(|| {
            list.key_with(KeyEvent { key: Key::Command('1'), mods: primary_mods() }, PhysicalKeyCode::Digit1, Some('1'));
            list.frame(0.0);
        });
        assert!(list.state.open);
        assert!(matches!(list.state.over, Some(super::Over::Delete { .. })));
        assert!(sent.is_empty());
    }

    #[test]
    fn shortcuts_overlay_fits_inside_minimum_window_size() {
        let min = (f32::from(clept::settings::SIZE_MIN.0), f32::from(clept::settings::SIZE_MIN.1));
        let mut list = list(min);
        list.update_if(|s, tx| s.receive(ToWindow::Show(Page::List { spot: None, into: 0 }), tx));
        list.update(|s, _| s.over = Some(super::Over::Shortcuts));
        list.frame(0.0);
        // Every shortcut row (including Paste 1–9 and Paste 1–9 plain text) sits inside the 240px floor.
        let elements = list.elements();
        for label in [
            format!("Paste 1–9, {}", super::KEY.quick_pick),
            format!("Paste 1–9 plain text, {}", super::KEY.quick_pick_plain),
            format!("Settings, {}", super::KEY.settings),
        ] {
            let el = elements.iter().find(|el| el.label.as_deref() == Some(&label)).expect(&label);
            assert!(el.rect[1] >= 0.0 && el.rect[1] + el.rect[3] <= min.1, "{label} overflowed min window: {:?}", el.rect);
        }
    }

    #[test]
    fn quick_paste_row_hints_appear_on_rows_1_to_9_and_hide_while_marking() {
        let names: Vec<String> = (0..11).map(|i| format!("entry-{i:02}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let (mut list, _store) = open_list_with(&refs, 0);

        let digit_texts = |rt: &Runtime<History>| -> Vec<String> {
            rt.elements()
                .into_iter()
                .filter_map(|el| el.text)
                .filter(|t| t.len() == 1 && t.bytes().all(|b| b.is_ascii_digit()))
                .collect()
        };

        // Unmarked list: rows 0..9 show hints "1".."9" (row 10 has none).
        assert_eq!(digit_texts(&list), ["1", "2", "3", "4", "5", "6", "7", "8", "9"]);

        // Once a row is marked, quick-paste hints hide so only the mark number ("1") appears.
        list.key(KeyEvent { key: Key::Tab, mods: Mods::NONE });
        list.frame(0.0);
        assert_eq!(digit_texts(&list), ["1"]);
    }
}
