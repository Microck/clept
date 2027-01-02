//! The settings window. It exists only while it is open, and shares its state with the list, so both
//! follow a change at once. Every change is saved at once. The design is docs/design/windows.html.

use clept::picker::ToTray;
use clept::settings::{Hotkey, HotkeyKey, Settings};
use rune::tok::TextStyle;
use rune::{
    Color, Curve, Cx, Easing, El, Key, KeyEvent, ScrollSpec, SharedWindowSpec, Spring, Tx, WindowOptions, a11y, col, el, row, text,
};
use rune_kit_core::ScrollBar;

use super::{Colours, History, PANEL, Pause, SMALL, TEXT, checkbox, colours, scroll_bar, tell};

/// The key of the window, and of all that is in it.
const WINDOW: &str = "settings";
const WIDTH: f32 = 704.0;
/// The height of the title bar on macOS, which has no colour of its own there and lies over the content.
const TITLE_BAR: f32 = if cfg!(target_os = "macos") { 32.0 } else { 0.0 };
const COLUMN: f32 = 326.0;
const ROW: f32 = 36.0;
/// The title of a section, and the space under all but the last one.
const SECTION: f32 = 24.0;
const GAP: f32 = 16.0;
/// The line under the hotkey.
const UNDER: f32 = 24.0;
/// The line under the private copies.
const HINT: f32 = 24.0;
/// The two-line note under skip secrets.
const SECRETS_HINT: f32 = 40.0;
const LINK_EDGE: f32 = 6.0;
const TITLE: TextStyle = TextStyle::new(12.0, 600.0).lh(20.0);
const NUMBERS: TextStyle = TEXT.features("'tnum' 1");
const CAP: TextStyle = TextStyle::new(13.0, 500.0).lh(20.0);

// What the limits can be. New ones apply from the next copy on, so going through them loses nothing.
const ITEMS: [u64; 5] = [100, 500, 1000, 5000, 10_000];
const MEGABYTES: [u64; 4] = [50, 200, 1000, 5000];
const DAYS: [u64; 5] = [1, 7, 30, 90, 365];

/// Everything in the window that can be used.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Setting {
    Hotkey,
    ResetHotkey,
    AtCursor,
    Paste,
    Stripes,
    PinsOnTop,
    AskDelete,
    ResetSize,
    Items,
    Megabytes,
    Days,
    MemoryOnly,
    DeleteFromDisk,
    SkipPrivate,
    SkipSecrets,
    IgnorePrograms,
    /// Its place in History::programs.
    Program(usize),
    OpenFile,
}

/// What the user did to it.
#[derive(Clone, Copy, PartialEq)]
enum Turn {
    /// The left arrow or the minus.
    Less,
    /// The right arrow or the plus.
    More,
    /// Enter, Space or a click: the other one, or the next one.
    Press,
}

impl Setting {
    /// Also what tells the elements of the window apart.
    fn key(self) -> String {
        format!("{self:?}")
    }

    fn switch(self, settings: &mut Settings) -> Option<&mut bool> {
        match self {
            Setting::AtCursor => Some(&mut settings.at_cursor),
            Setting::Paste => Some(&mut settings.paste),
            Setting::Stripes => Some(&mut settings.stripes),
            Setting::PinsOnTop => Some(&mut settings.pins_on_top),
            Setting::AskDelete => Some(&mut settings.ask_delete),
            Setting::MemoryOnly => Some(&mut settings.memory_only),
            Setting::SkipPrivate => Some(&mut settings.skip_private),
            Setting::SkipSecrets => Some(&mut settings.skip_secrets),
            Setting::IgnorePrograms => Some(&mut settings.ignore_programs),
            _ => None,
        }
    }

    fn limit(self, settings: &mut Settings) -> Option<(&mut u64, &'static [u64])> {
        match self {
            Setting::Items => Some((&mut settings.items, &ITEMS)),
            Setting::Megabytes => Some((&mut settings.megabytes, &MEGABYTES)),
            Setting::Days => Some((&mut settings.days, &DAYS)),
            _ => None,
        }
    }
}

/// The choice before a value and the one after it. A value typed into the file may lie between two.
fn beside(value: u64, choices: &[u64]) -> (Option<u64>, Option<u64>) {
    let less = choices.iter().rev().find(|&&choice| choice < value);
    let more = choices.iter().find(|&&choice| choice > value);
    (less.copied(), more.copied())
}

impl History {
    pub fn open_settings(&mut self, tx: &mut Tx) {
        self.order_programs();
        if self.settings_window.as_ref().is_some_and(|window| !window.is_closed()) {
            return tx.focus_window(WINDOW);
        }
        // Number 1 in assets.rc, for the title bar and the taskbar. The list has neither, and set any
        // earlier it would decode the icon before its first frame.
        #[cfg(windows)]
        rune::set_app_icon_resource(1);
        let window = SharedWindowSpec::new(WINDOW, "Clept settings", (WIDTH, 480.0), view)
            // macOS puts a program without a Dock icon in front only when it likes to, and the window would open
            // behind others. A panel gets the keys without that. Level 0 is that of ordinary windows.
            .options(WindowOptions::default().resizable(false).macos(|mac| mac.nonactivating_panel(true).level(0).show_title(true)))
            .centered()
            .fit_content_height()
            // Before the controls get a key, as they would take Space, and a new hotkey can be any.
            .on_key_capture(|s: &mut History, press, tx| s.settings_key(press, tx))
            .on_focus(|s: &mut History, focused, _| if !focused { s.let_go() })
            .on_close(|s: &mut History, _| {
                s.let_go();
                s.settings_window = None;
                s.rest();
            });
        self.settings_window = Some(tx.open_shared_window(window));
    }

    /// Whatever waited for another key press or click no longer does.
    fn let_go(&mut self) {
        self.confirming = false;
        self.stop_recording();
    }

    fn stop_recording(&mut self) {
        if std::mem::take(&mut self.recording) {
            tell(ToTray::Recording(false));
        }
    }

    /// Puts the chosen ones first. Not done while the user chooses, as the rows would move under the pointer.
    fn order_programs(&mut self) {
        self.programs.clone_from(&self.panel.programs);
        self.programs.sort_by_key(|program| !self.panel.settings.chose(&program.file));
    }

    fn turn(&mut self, setting: Setting, turn: Turn) {
        let confirmed = self.confirming && setting == Setting::DeleteFromDisk && turn == Turn::Press;
        self.let_go();
        let settings = &mut self.panel.settings;
        let turned = |on: bool| if turn == Turn::Press { !on } else { turn == Turn::More };
        if let Some(on) = setting.switch(settings) {
            *on = turned(*on);
            match setting {
                Setting::AskDelete => self.pause = Pause::default(),
                Setting::IgnorePrograms => self.order_programs(),
                Setting::PinsOnTop => self.apply_pins_on_top(),
                _ => {}
            }
        } else if let Some((value, choices)) = setting.limit(settings) {
            let (less, more) = beside(*value, choices);
            *value = match turn {
                Turn::Less => less.unwrap_or(*value),
                Turn::More => more.unwrap_or(*value),
                Turn::Press => more.unwrap_or(choices[0]),
            };
        } else if let Setting::Program(at) = setting {
            let program = &self.programs[at];
            let ignored = settings.chose(&program.file);
            settings.ignored.retain(|other| !other.file.eq_ignore_ascii_case(&program.file));
            if turned(ignored) {
                settings.ignored.push(program.clone());
            }
        } else if turn != Turn::Press {
            // The arrows would start the others by accident.
            return;
        } else {
            match setting {
                Setting::ResetHotkey => settings.hotkey = Settings::default().hotkey,
                Setting::ResetSize => settings.size = Settings::default().size,
                Setting::Hotkey => {
                    self.recording = true;
                    return tell(ToTray::Recording(true));
                }
                Setting::DeleteFromDisk if confirmed => return tell(ToTray::DeleteFromDisk),
                Setting::DeleteFromDisk => return self.confirming = true,
                _ => return tell(ToTray::OpenSettingsFile),
            }
        }
        tell(ToTray::Settings(self.panel.settings.clone()));
    }

    /// Takes the key press as the new hotkey if it can be one.
    fn record(&mut self, press: &KeyEvent, tx: &Tx) {
        let key = match press.key {
            Key::Function(number) => Some(HotkeyKey::F(number)),
            _ => tx.key_base().map(|char| HotkeyKey::Char(char.to_ascii_uppercase())),
        };
        let mods = press.mods;
        let hotkey = key.map(|key| Hotkey { ctrl: mods.ctrl, alt: mods.alt, shift: mods.shift, win: mods.logo, key });
        if let Some(hotkey) = hotkey.filter(Hotkey::allowed) {
            self.new_hotkey(hotkey);
        }
    }

    pub fn new_hotkey(&mut self, hotkey: Hotkey) {
        self.panel.settings.hotkey = hotkey;
        tell(ToTray::Settings(self.panel.settings.clone()));
        self.stop_recording();
    }

    fn all(&self) -> impl Iterator<Item = Setting> + use<> {
        use Setting::*;
        let alone = [
            Hotkey, ResetHotkey, AtCursor, Paste, Stripes, PinsOnTop, AskDelete, ResetSize, Items, Megabytes, Days,
            MemoryOnly, DeleteFromDisk, SkipPrivate, SkipSecrets, IgnorePrograms, OpenFile,
        ];
        alone.into_iter().chain((0..self.programs.len()).map(Program))
    }

    fn settings_key(&mut self, press: &KeyEvent, tx: &mut Tx) -> bool {
        if self.recording {
            if press.key == Key::Escape { self.stop_recording() } else { self.record(press, tx) }
            return true;
        }
        let turn = match &press.key {
            Key::Left => Turn::Less,
            Key::Right => Turn::More,
            Key::Enter => Turn::Press,
            Key::Text(space) if space == " " => Turn::Press,
            other => {
                // The user went on to something else.
                self.confirming = false;
                match other {
                    Key::Down => tx.focus_next_in(WINDOW, true),
                    Key::Up => tx.focus_previous_in(WINDOW, true),
                    Key::Escape => tx.close_window(),
                    // Clept has no menu bar, which has this key elsewhere on macOS.
                    Key::Command('w') if cfg!(target_os = "macos") => tx.close_window(),
                    // Tab, which Rune does by itself.
                    _ => return false,
                }
                return true;
            }
        };
        // Held down, Enter would turn a switch on and off.
        let held = turn == Turn::Press && tx.key_repeat();
        if let Some(setting) = self.all().find(|setting| !held && tx.focused() == Some(&setting.key())) {
            self.turn(setting, turn);
        }
        true
    }
}

fn view(s: &History, cx: &mut Cx<History>) -> El {
    let c = &colours(cx.system_dark());
    let left = col()
        .w(COLUMN)
        .gap(GAP)
        .child(
            section("List", c)
                .child(hotkey(s, c))
                .child(switch(Setting::AtCursor, "Open where you type", s.panel.settings.at_cursor, c))
                .child(switch(Setting::Paste, if cfg!(target_os = "macos") { "Paste on Return" } else { "Paste on Enter" }, s.panel.settings.paste, c))
                .child(switch(Setting::Stripes, "Striped rows", s.panel.settings.stripes, c))
                .child(switch(Setting::PinsOnTop, "Pins on top", s.panel.settings.pins_on_top, c))
                .child(switch(Setting::AskDelete, "Ask before deleting", s.panel.settings.ask_delete, c))
                .child(size(s, c)),
        )
        .child(limits(s, c));
    let right = col().w(COLUMN).child(privacy(s, c));
    let footer = row()
        .w_full()
        .pl(24.0)
        .pr(24.0 - LINK_EDGE)
        .pb(14.0)
        .center_y()
        .child(note(concat!("Clept ", env!("CARGO_PKG_VERSION")), c.subtle).grow(1.0))
        .child(link(Setting::OpenFile, "Open settings file", c));
    let window = col()
        .key(WINDOW)
        .role("group")
        .label("Settings")
        .w(WIDTH)
        .fill(c.ground)
        .on_a11y_action(|s: &mut History, key, action, _| {
            let pressed = s.all().find(|setting| action == a11y::Action::Click && setting.key() == key);
            if let Some(setting) = pressed {
                s.turn(setting, Turn::Press);
            }
            pressed.is_some()
        })
        // Everything changes at once. Only the knob of a switch slides.
        .motion(Spring::NONE)
        .child(row().px(14.0).pt(TITLE_BAR + 18.0).pb(12.0).gap(24.0).child(left).child(right))
        .child(footer);
    // A click on nothing in particular.
    if s.recording || s.confirming { window.on_press(|s: &mut History| s.let_go()) } else { window }
}

fn section(title: &str, c: &Colours) -> El {
    col().w_full().child(row().h(SECTION).px(10.0).pb(4.0).child(text(title).font(TITLE).color(c.quiet)))
}

/// Something small under a row.
fn note(words: &str, colour: Color) -> El {
    text(words).font(SMALL).color(colour)
}

/// A row that is used as a whole. A screen reader hears `name`.
fn line(setting: Setting, label: &str, name: String, value: El, c: &Colours) -> El {
    control(setting, name, c)
        .child(text(label).font(TEXT).color(c.text).truncate().grow(1.0))
        .child(value)
        .on_press(move |s: &mut History| s.turn(setting, Turn::Press))
        .hover_fill(c.hover)
}

fn control(setting: Setting, name: String, c: &Colours) -> El {
    row()
        .key(setting.key())
        .role("button")
        .label(name)
        .h(ROW)
        .w_full()
        .px(10.0)
        .gap(12.0)
        .center_y()
        .radius(8.0)
        .focusable(true)
        // Inside the row, as rows touch each other.
        .focus_ring(2.0, -2.0, c.accent)
}

/// Small text that can be pressed. Its fill goes LINK_EDGE past the text on both sides.
fn link(setting: Setting, label: &str, c: &Colours) -> El {
    row()
        .key(setting.key())
        .role("button")
        .label(label)
        .h(20.0)
        .px(LINK_EDGE)
        .radius(6.0)
        .center_y()
        .focusable(true)
        .focus_ring(2.0, 0.0, c.accent)
        .hover_fill(c.hover)
        .child(note(label, c.subtle))
        .on_press(move |s: &mut History| s.turn(setting, Turn::Press))
}

fn switch(setting: Setting, label: &str, on: bool, c: &Colours) -> El {
    let (track, knob, at) = if on { (c.accent, c.knob_on, 14.0) } else { (c.off, c.knob_off, 0.0) };
    let knob = el()
        .key("knob")
        .size(14.0, 14.0)
        .absolute(2.0, 2.0)
        .radius(7.0)
        .fill(knob)
        .offset(at, 0.0)
        // Rune moves it at once when the system asks for less motion.
        .offset_motion(Curve::tween(0.15, Easing::cubic(0.175, 0.885, 0.32, 1.1)));
    let track = el().size(32.0, 18.0).radius(9.0).fill(track).child(knob);
    line(setting, label, label.to_owned(), track, c).role("switch").checked(on)
}

/// Keys pressed together, each on a cap.
fn caps(keys: &str, edge: Color, c: &Colours) -> El {
    let mut caps = row().center_y().gap(6.0);
    for (at, key) in keys.split('+').enumerate() {
        if at > 0 {
            caps = caps.child(note("+", c.quiet));
        }
        let cap = row().h(28.0).min_w(32.0).px(10.0).center().radius(7.0).fill(c.raised).border(1.0, edge);
        caps = caps.child(cap.child(text(key).font(CAP).color(c.text)));
    }
    caps
}

fn hotkey_taken(s: &History) -> bool {
    s.panel.hotkey_taken && !s.recording
}

/// Whether there is something to say or do under the hotkey.
fn hotkey_needs_line(s: &History) -> bool {
    s.panel.hotkey_by_desktop || hotkey_taken(s) || s.panel.settings.hotkey != Settings::default().hotkey
}

/// Where only the desktop can set it. Nothing to press, as Clept could do nothing with a new one.
fn hotkey_by_desktop(c: &Colours) -> El {
    let place = text("In the desktop's settings").font(TEXT).color(c.quiet);
    let line = row().h(ROW).w_full().px(10.0).gap(12.0).center_y();
    let line = line.child(text("Open Clept").font(TEXT).color(c.text).grow(1.0)).child(place);
    let under = row().w_full().h(UNDER).px(10.0).pb(4.0).center_y();
    col().w_full().child(line).child(under.child(note("Add a shortcut there that starts the command clept.", c.quiet)))
}

fn hotkey(s: &History, c: &Colours) -> El {
    if s.panel.hotkey_by_desktop {
        return hotkey_by_desktop(c);
    }
    let hotkey = s.panel.settings.hotkey;
    let default = Settings::default().hotkey;
    let taken = hotkey_taken(s);
    let (keys, edge) = if s.recording { ("Press the keys".to_owned(), c.accent) } else { (hotkey.shown(), c.edge) };
    let name = format!("Open Clept, {keys}{}", if taken { ", used by another program" } else { "" });
    let line = line(Setting::Hotkey, "Open Clept", name, caps(&keys, edge, c), c);
    // In a column of its own at all times, as a row that moves into one loses the keyboard.
    let hotkey_row = col().w_full().child(line);
    if !hotkey_needs_line(s) {
        return hotkey_row;
    }
    let mut under = row().w_full().h(UNDER).pl(10.0).pr(10.0 - LINK_EDGE).pb(4.0).center_y();
    if taken {
        under = under.child(note("Used by another program", c.problem));
    }
    under = under.child(el().grow(1.0));
    if hotkey != default {
        under = under.child(link(Setting::ResetHotkey, &format!("Reset to {}", default.shown()), c));
    }
    hotkey_row.child(under)
}

/// Shows the size of the list and puts the first one back. Another one comes from dragging its edges.
fn size(s: &History, c: &Colours) -> El {
    let size = s.panel.settings.size;
    let reset = (size != Settings::default().size)
        .then(|| link(Setting::ResetSize, "Reset", c).label("Reset the window size"));
    row()
        .h(ROW)
        .w_full()
        .px(10.0)
        .gap(6.0)
        .center_y()
        .child(text("Window size").font(TEXT).color(c.text).grow(1.0))
        .children(reset)
        .child(text(format!("{} × {}", size.0, size.1)).font(NUMBERS).color(c.text))
}

fn limits(s: &History, c: &Colours) -> El {
    let settings = &s.panel.settings;
    let size = match settings.megabytes {
        gigabytes if gigabytes >= 1000 && gigabytes % 1000 == 0 => format!("{} GB", gigabytes / 1000),
        megabytes => format!("{megabytes} MB"),
    };
    let age = if settings.days == 1 { "1 day".to_owned() } else { format!("{} days", settings.days) };
    let limit = |setting: Setting, label: &str, (less, more): (Option<u64>, Option<u64>), value: String| {
        let button = |sign: &str, turn: Turn, works: bool| {
            let sign = text(sign).font(TextStyle::new(16.0, 400.0).lh(20.0)).color(if works { c.text } else { c.text.alpha(0.3) });
            let button = row().size(28.0, 28.0).center().radius(6.0).a11y_hidden().child(sign);
            if works { button.hover_fill(c.hover).on_press(move |s: &mut History| s.turn(setting, turn)) } else { button }
        };
        control(setting, format!("{label}, {value}"), c)
            // The plus ends where the caps and switches do, though its button is wider.
            .pr(2.0)
            .gap(0.0)
            .child(text(label).font(TEXT).color(c.text).grow(1.0))
            .child(button("−", Turn::Less, less.is_some()))
            .child(row().w(64.0).center().child(text(value).font(NUMBERS).color(c.text)))
            .child(button("+", Turn::More, more.is_some()))
            // The buttons are for the mouse. A screen reader presses the row, which view() hears.
            .a11y_actions(&[a11y::Action::Click, a11y::Action::Focus])
    };
    section("Keep at most", c)
        .child(limit(Setting::Items, "Items", beside(settings.items, &ITEMS), settings.items.to_string()))
        .child(limit(Setting::Megabytes, "Size", beside(settings.megabytes, &MEGABYTES), size))
        .child(limit(Setting::Days, "Age", beside(settings.days, &DAYS), age))
}

fn privacy(s: &History, c: &Colours) -> El {
    let mut privacy = section("Privacy", c).child(switch(Setting::MemoryOnly, "Save nothing to disk", s.panel.settings.memory_only, c));
    if s.panel.left_on_disk > 0 {
        let label = "Items still on disk";
        let (delete, edge) = if s.confirming { ("Press again".to_owned(), c.problem) } else { (format!("Delete {}", s.panel.left_on_disk), c.edge) };
        let name = format!("{label}, {delete}{}", if s.confirming { " to delete them" } else { "" });
        privacy = privacy.child(line(Setting::DeleteFromDisk, label, name, caps(&delete, edge, c), c));
    }
    let privacy = privacy
        .child(switch(Setting::SkipPrivate, "Skip private copies", s.panel.settings.skip_private, c))
        .child(row().h(HINT).px(10.0).child(note("Password managers can mark a copy as private.", c.quiet)))
        .child(switch(Setting::SkipSecrets, "Skip secrets", s.panel.settings.skip_secrets, c))
        .child(
            row()
                .h(SECRETS_HINT)
                .w_full()
                .px(10.0)
                .child(
                    note("Skips API keys, tokens, and private keys. Add ignore-regex lines in settings.txt.", c.quiet)
                        .wrap()
                        .grow(1.0),
                ),
        )
        .child(switch(Setting::IgnorePrograms, "Ignore some programs", s.panel.settings.ignore_programs, c));
    if s.panel.settings.ignore_programs { privacy.child(programs(s, c)) } else { privacy }
}

/// The programs to choose from, in a box that ends where the other column does, so the window keeps
/// its size.
fn programs(s: &History, c: &Colours) -> El {
    let mut height = 228.0 - SECRETS_HINT;
    if hotkey_needs_line(s) {
        height += UNDER;
    }
    if s.panel.left_on_disk > 0 {
        height -= ROW;
    }
    let rows = s.programs.iter().enumerate().map(|(at, program)| {
        let chosen = s.panel.settings.chose(&program.file);
        row()
            .key(Setting::Program(at).key())
            .role("checkbox")
            .label(program.name.as_str())
            .checked(chosen)
            .h(28.0)
            .w_full()
            .px(12.0)
            .gap(10.0)
            .center_y()
            .focusable(true)
            .focus_ring(2.0, -2.0, c.accent)
            .hover_fill(c.hover)
            .on_press(move |s: &mut History| s.turn(Setting::Program(at), Turn::Press))
            .child(checkbox(chosen, c))
            .child(text(program.name.as_str()).font(PANEL).color(c.text).truncate().grow(1.0))
    });
    let list = col()
        .key("programs")
        .size(COLUMN - 22.0, height - 2.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(col().w_full().py(6.0).children(rows))
        .scroll_bar_styled(scroll_bar(c));
    row().w_full().h(height + 4.0).px(10.0).pt(4.0).child(row().size(COLUMN - 20.0, height).center().radius(8.0).border(1.0, c.line).child(list))
}

#[cfg(test)]
mod tests {
    use clept::store::{Change, Clip, Index, Kind, Limits, Store};

    use super::{History, Setting, Turn};

    #[test]
    fn toggling_pins_on_top_switch_updates_live_history_immediately() {
        let store = Store::memory();
        let limits = Limits { items: 100, bytes: 1_000_000, age_ms: u64::MAX };
        for (time, name) in [(1, "alpha"), (2, "beta"), (3, "gamma")] {
            let clip = Clip { kind: Kind::Text, size: (0, 0), text: name.into(), formats: vec![("text".into(), name.into())] };
            store.save(clip, time, limits).unwrap();
        }
        let mut history = History::new(Box::new(|| ()));
        history.replace_list(Index::from_bytes(store.list().unwrap()));
        let alpha = history.hash(2);
        store.change(&[alpha], Change::Pin).unwrap();
        history.replace_list(Index::from_bytes(store.list().unwrap()));

        let previews = |h: &History| (0..h.index.matches().len()).map(|i| h.row(i).preview.to_owned()).collect::<Vec<_>>();
        assert!(history.all().any(|s| s == Setting::PinsOnTop));
        assert!(history.panel.settings.pins_on_top);
        assert_eq!(previews(&history), ["alpha", "gamma", "beta"]);

        let before = history.found_version;
        history.turn(Setting::PinsOnTop, Turn::Press);
        assert!(!history.panel.settings.pins_on_top);
        assert!(history.found_version > before);
        assert_eq!(previews(&history), ["gamma", "beta", "alpha"]);

        let before = history.found_version;
        history.turn(Setting::PinsOnTop, Turn::More);
        assert!(history.panel.settings.pins_on_top);
        assert!(history.found_version > before);
        assert_eq!(previews(&history), ["alpha", "gamma", "beta"]);

        let before = history.found_version;
        history.turn(Setting::PinsOnTop, Turn::Less);
        assert!(!history.panel.settings.pins_on_top);
        assert!(history.found_version > before);
        assert_eq!(previews(&history), ["gamma", "beta", "alpha"]);
    }
}
