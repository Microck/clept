//! What the user can change. It is a text file with a line for each setting, `name value`, and goes
//! through the pipe to the window and back as the same text.

use std::fmt::{self, Display, Formatter};
use std::fs;
use std::io::{Error, ErrorKind};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::store::Limits;

/// The smallest list. The search field, five rows and the list of shortcuts still fit in it.
pub const SIZE_MIN: (u16, u16) = (360, 240);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Opens the list.
    pub hotkey: Hotkey,
    /// Paste a picked item into the window the user came from.
    pub paste: bool,
    /// Open the list at the text cursor, or else at the mouse pointer.
    pub at_cursor: bool,
    /// Every second row of the list has another ground.
    pub stripes: bool,
    /// Keep pinned items at the top of the list.
    pub pins_on_top: bool,
    /// Ask before an item is deleted from the list.
    pub ask_delete: bool,
    /// The width and height of the list at 100% scaling, as the user last dragged it. On a screen with
    /// less room it opens smaller, and this stays.
    pub size: (u16, u16),
    /// Leave out copies that their program marked as private.
    pub skip_private: bool,
    /// Leave out text copies matching built-in high-confidence credential patterns.
    pub skip_secrets: bool,
    /// Save nothing to disk.
    pub memory_only: bool,
    pub items: u64,
    pub megabytes: u64,
    pub days: u64,
    /// Whether `ignored` counts. The names stay when it does not, for when it does again.
    pub ignore_programs: bool,
    /// Programs whose copies are not kept.
    pub ignored: Vec<Program>,
    /// User regular expressions whose matching text copies are not kept.
    pub ignore_regex: Vec<String>,
}

/// Written as "ms-teams: Microsoft Teams", or as "slack" when it has no other name. No file on Windows
/// can have a colon in its name, and no bundle identifier on macOS has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// The name of its file, without .exe, or on macOS its bundle identifier. Only this one says which
    /// program it is, as the other can change with an update or with the language of the system.
    pub file: String,
    /// What the user reads.
    pub name: String,
}

fn escape_program(text: &str, escape_colon: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            ':' if escape_colon => out.push_str("%3A"),
            other => out.push(other),
        }
    }
    out
}

fn unescape_program(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            match &bytes[i + 1..i + 3] {
                b"25" => { out.push('%'); i += 3; continue; }
                b"0A" | b"0a" => { out.push('\n'); i += 3; continue; }
                b"0D" | b"0d" => { out.push('\r'); i += 3; continue; }
                b"3A" | b"3a" => { out.push(':'); i += 3; continue; }
                _ => {}
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

impl Program {
    pub fn parse(text: &str) -> Program {
        let (file, name) = text.split_once(": ").unwrap_or((text, text));
        Program { file: unescape_program(file), name: unescape_program(name) }
    }
}

impl Display for Program {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let file = escape_program(&self.file, true);
        if self.name == self.file {
            f.write_str(&file)
        } else {
            write!(f, "{file}: {}", escape_program(&self.name, false))
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            hotkey: Hotkey::DEFAULT,
            paste: true,
            at_cursor: true,
            stripes: false,
            pins_on_top: true,
            ask_delete: true,
            size: (560, 420),
            skip_private: true,
            skip_secrets: false,
            memory_only: false,
            items: 500,
            megabytes: 200,
            days: 30,
            ignore_programs: false,
            ignored: Vec::new(),
            ignore_regex: Vec::new(),
        }
    }
}

impl Settings {
    /// None when there is no file, which means that Clept runs for the first time.
    pub fn load(file: &Path) -> Result<Option<Settings>, Error> {
        match fs::read_to_string(file) {
            Ok(text) => Settings::parse(&text).map(Some).map_err(|line| Error::other(format!("This part is wrong: {line}"))),
            Err(why) if why.kind() == ErrorKind::NotFound => Ok(None),
            Err(why) => Err(why),
        }
    }

    pub fn save(&self, file: &Path) -> Result<(), Error> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // Moved into place once it is whole, so a crash cannot leave half of it.
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let half = file.with_file_name(format!("settings.half-written.{}.{n}", std::process::id()));
        if let Err(why) = fs::write(&half, self.to_string()).and_then(|()| fs::rename(&half, file)) {
            let _ = fs::remove_file(&half);
            return Err(why);
        }
        Ok(())
    }

    /// The error names the setting that is missing, or holds the line that makes no sense. Nothing is
    /// guessed: a wrong guess could save to disk what the user wanted kept off it.
    pub fn parse(text: &str) -> Result<Settings, String> {
        let mut lines = text.lines();
        let mut value = |name: &'static str| {
            let line = lines.next().ok_or(name)?;
            line.strip_prefix(name).and_then(|rest| rest.strip_prefix(' ')).ok_or(line)
        };
        let on = |value: &str| match value {
            "on" => Ok(true),
            "off" => Ok(false),
            _ => Err(value.to_owned()),
        };
        let number = |value: &str| value.parse().map_err(|_| value.to_owned());
        let size = |value: &str| {
            let (width, height) = value.split_once('x')?;
            let size = (width.parse().ok()?, height.parse().ok()?);
            (size.0 >= SIZE_MIN.0 && size.1 >= SIZE_MIN.1).then_some(size)
        };
        let hotkey = value("hotkey")?;
        let mut settings = Settings {
            hotkey: Hotkey::parse(hotkey).ok_or(hotkey)?,
            paste: on(value("paste")?)?,
            at_cursor: on(value("at-cursor")?)?,
            stripes: on(value("stripes")?)?,
            pins_on_top: true,
            ask_delete: on(value("ask-delete")?)?,
            size: value("size").and_then(|value| size(value).ok_or(value))?,
            skip_private: on(value("skip-private")?)?,
            skip_secrets: false,
            memory_only: on(value("memory-only")?)?,
            items: number(value("items")?)?,
            megabytes: number(value("megabytes")?)?,
            days: number(value("days")?)?,
            ignore_programs: on(value("ignore-programs")?)?,
            ignored: Vec::new(),
            ignore_regex: Vec::new(),
        };
        let mut saw_pins_on_top = false;
        let mut saw_skip_secrets = false;
        for line in lines {
            if let Some(rest) = line.strip_prefix("ignore ") {
                settings.ignored.push(Program::parse(rest));
            } else if let Some(rest) = line.strip_prefix("pins-on-top ") {
                if saw_pins_on_top {
                    return Err(line.to_owned());
                }
                settings.pins_on_top = on(rest)?;
                saw_pins_on_top = true;
            } else if let Some(rest) = line.strip_prefix("skip-secrets ") {
                if saw_skip_secrets {
                    return Err(line.to_owned());
                }
                settings.skip_secrets = on(rest)?;
                saw_skip_secrets = true;
            } else if let Some(rest) = line.strip_prefix("ignore-regex ") {
                if rest.is_empty() || crate::ignore::validate_regex(rest).is_err() {
                    return Err(line.to_owned());
                }
                settings.ignore_regex.push(rest.to_owned());
            } else {
                return Err(line.to_owned());
            }
        }
        Ok(settings)
    }

    /// Whether the user chose a program to be ignored, also while none is.
    pub fn chose(&self, file: &str) -> bool {
        self.ignored.iter().any(|program| program.file.eq_ignore_ascii_case(file))
    }

    pub fn limits(&self) -> Limits {
        let day_ms = 24 * 60 * 60 * 1000;
        Limits {
            items: self.items,
            bytes: self.megabytes.saturating_mul(1_000_000),
            age_ms: self.days.saturating_mul(day_ms),
        }
    }
}

impl Display for Settings {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let on = |on| if on { "on" } else { "off" };
        writeln!(f, "hotkey {}", self.hotkey)?;
        writeln!(f, "paste {}", on(self.paste))?;
        writeln!(f, "at-cursor {}", on(self.at_cursor))?;
        writeln!(f, "stripes {}", on(self.stripes))?;
        writeln!(f, "ask-delete {}", on(self.ask_delete))?;
        writeln!(f, "size {}x{}", self.size.0, self.size.1)?;
        writeln!(f, "skip-private {}", on(self.skip_private))?;
        writeln!(f, "memory-only {}", on(self.memory_only))?;
        writeln!(f, "items {}\nmegabytes {}\ndays {}", self.items, self.megabytes, self.days)?;
        writeln!(f, "ignore-programs {}", on(self.ignore_programs))?;
        writeln!(f, "pins-on-top {}", on(self.pins_on_top))?;
        writeln!(f, "skip-secrets {}", on(self.skip_secrets))?;
        self.ignored.iter().try_for_each(|program| writeln!(f, "ignore {program}"))?;
        self.ignore_regex.iter().try_for_each(|pattern| writeln!(f, "ignore-regex {pattern}"))
    }
}

/// What ctrl, alt, shift and win are called on the keyboard.
const HELD: [&str; 4] = if cfg!(target_os = "macos") {
    ["Ctrl", "Option", "Shift", "Cmd"]
} else if cfg!(target_os = "linux") {
    ["Ctrl", "Alt", "Shift", "Super"]
} else {
    ["Ctrl", "Alt", "Shift", "Win"]
};

/// Keys pressed together anywhere to open the list. Written as "Ctrl+Shift+F4".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: HotkeyKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyKey {
    /// A to Z or 0 to 9.
    Char(char),
    /// F1 to F24.
    F(u8),
}

impl Hotkey {
    const CTRL_OPTION_V: Hotkey = Hotkey { ctrl: true, alt: true, shift: false, win: false, key: HotkeyKey::Char('V') };
    pub const DEFAULT: Hotkey = if cfg!(target_os = "macos") { Hotkey::CTRL_OPTION_V } else { Hotkey::WIN_V };
    pub const WIN_V: Hotkey = Hotkey { ctrl: false, alt: false, shift: false, win: true, key: HotkeyKey::Char('V') };

    /// Whether it leaves typing alone, and Ctrl+V or Cmd+V, which Clept presses itself to paste.
    pub fn allowed(&self) -> bool {
        let known = match self.key {
            HotkeyKey::Char(char) => char.is_ascii_uppercase() || char.is_ascii_digit(),
            HotkeyKey::F(number) => (1..=24).contains(&number),
        };
        let types_nothing = self.ctrl || self.alt || self.win || matches!(self.key, HotkeyKey::F(_));
        let (with, without) = if cfg!(target_os = "macos") { (self.win, self.ctrl) } else { (self.ctrl, self.win) };
        let pastes = with && !self.alt && !without && self.key == HotkeyKey::Char('V');
        known && types_nothing && !pastes
    }

    pub fn parse(text: &str) -> Option<Hotkey> {
        let (held, key) = match text.rsplit_once('+') {
            Some((held, key)) if !held.is_empty() => (Some(held), key),
            Some(_) => return None,
            None => (None, text),
        };
        let mut chars = key.chars();
        let key = match (chars.next()?, chars.as_str()) {
            (char, "") => HotkeyKey::Char(char),
            ('F', number) if !number.is_empty() && !number.starts_with('0') && number.bytes().all(|b| b.is_ascii_digit()) => {
                HotkeyKey::F(number.parse().ok()?)
            }
            _ => return None,
        };
        let mut hotkey = Hotkey { ctrl: false, alt: false, shift: false, win: false, key };
        if let Some(held) = held {
            for name in held.split('+') {
                if name.is_empty() {
                    return None;
                }
                let slots = [&mut hotkey.ctrl, &mut hotkey.alt, &mut hotkey.shift, &mut hotkey.win];
                let slot = slots.into_iter().zip(HELD).find(|(_, held)| *held == name)?.0;
                if *slot {
                    return None;
                }
                *slot = true;
            }
        }
        hotkey.allowed().then_some(hotkey)
    }

    fn held(&self) -> [bool; 4] {
        [self.ctrl, self.alt, self.shift, self.win]
    }

    /// As the user reads it. Menus on macOS write "⌃⌥V", in Apple's order.
    pub fn shown(&self) -> String {
        if !cfg!(target_os = "macos") {
            return self.to_string();
        }
        let signs = self.held().into_iter().zip(["⌃", "⌥", "⇧", "⌘"]).filter(|(on, _)| *on).map(|(_, sign)| sign);
        signs.collect::<String>() + &self.key.to_string()
    }
}

impl Display for Hotkey {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        self.held().into_iter().zip(HELD).filter(|(on, _)| *on).try_for_each(|(_, name)| write!(f, "{name}+"))?;
        self.key.fmt(f)
    }
}

impl Display for HotkeyKey {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            HotkeyKey::Char(char) => write!(f, "{char}"),
            HotkeyKey::F(number) => write!(f, "F{number}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_the_file() {
        let dir = std::env::temp_dir().join(format!("clept-settings-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.txt");
        assert!(Settings::load(&file).unwrap().is_none());
        let settings = Settings {
            hotkey: Hotkey { ctrl: true, alt: false, shift: true, win: true, key: HotkeyKey::F(12) },
            stripes: true,
            pins_on_top: false,
            ask_delete: false,
            size: (1280, 240),
            memory_only: true,
            skip_secrets: true,
            ignore_programs: true,
            ignored: ["KeePass", "ms-teams: Microsoft Teams", "banco 2: Mi banco: 2"].map(Program::parse).into(),
            ignore_regex: vec![r"^OTP:\s*\d{6}$".into(), r"(?i)secret%20token".into()],
            ..Settings::default()
        };
        settings.save(&file).unwrap();
        assert_eq!(Settings::load(&file).unwrap(), Some(settings.clone()));
        assert!(settings.chose("MS-Teams") && !settings.chose("Microsoft Teams"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_file_is_never_guessed_at() {
        let good = Settings::default().to_string();
        assert_eq!(Settings::parse(&good), Ok(Settings::default()));
        for bad in [
            String::new(),
            good.replace("memory-only off", "memory-only maybe"),
            good.replace("memory-only off\n", ""),
            good.replace(&Hotkey::DEFAULT.to_string(), "V"),
            good.replace("items 500", "items many"),
            good.replace("size 560x420\n", ""),
            good.replace("560x420", "560"),
            good.replace("560x420", "359x420"),
            good.replace("560x420", "560x239"),
            good.replace("560x420", "560x-420"),
            good.replace("560x420", "560x70000"),
            good.replace("pins-on-top on", "pins-on-top maybe"),
            good.replace("pins-on-top on", "pins-on-top"),
            good.replace("pins-on-top on\n", "pins-on-top off\npins-on-top on\n"),
            format!("{good}pins-on-top off\n"),
            good.replace("skip-secrets off", "skip-secrets maybe"),
            good.clone() + "skip-secrets on\n",
            good.clone() + "skip-secrets\n",
            good.clone() + "ignore-regex \n",
            good.clone() + "ignore-regex\n",
            good.clone() + "ignore-regex [unclosed\n",
            good + "something else\n",
        ] {
            assert!(Settings::parse(&bad).is_err(), "{bad}");
        }
        // Existing 12-line settings.txt files (such as bench/windows/tools.json) remain valid.
        let legacy_12 = format!(
            concat!(
                "hotkey {}\n",
                "paste on\n",
                "at-cursor on\n",
                "stripes off\n",
                "ask-delete on\n",
                "size 560x420\n",
                "skip-private on\n",
                "memory-only off\n",
                "items 500\n",
                "megabytes 200\n",
                "days 30\n",
                "ignore-programs off\n",
            ),
            Hotkey::DEFAULT,
        );
        assert_eq!(Settings::parse(&legacy_12), Ok(Settings::default()));
        // Optional trailing lines may appear in any order after the 12 required base lines.
        let reordered = format!("{legacy_12}ignore KeePass\nignore-regex ^OTP:\\d+$\nskip-secrets on\n");
        assert_eq!(
            Settings::parse(&reordered),
            Ok(Settings {
                skip_secrets: true,
                ignored: vec![Program::parse("KeePass")],
                ignore_regex: vec![r"^OTP:\d+$".into()],
                ..Settings::default()
            }),
        );
    }

    #[test]
    fn pins_on_top_is_optional_for_twelve_line_files_and_strict_when_present() {
        let legacy = Settings::default()
            .to_string()
            .replace("pins-on-top on\n", "")
            .replace("skip-secrets off\n", "");
        assert_eq!(legacy.lines().count(), 12);
        assert_eq!(Settings::parse(&legacy), Ok(Settings::default()));

        let legacy_with_ignored = format!("{legacy}ignore KeePass\n");
        let parsed = Settings::parse(&legacy_with_ignored).unwrap();
        assert!(parsed.pins_on_top);
        assert_eq!(parsed.ignored, [Program::parse("KeePass")]);

        let alongside_off = format!("{legacy}ignore KeePass\npins-on-top off\nignore ms-teams: Microsoft Teams\n");
        let parsed = Settings::parse(&alongside_off).unwrap();
        assert!(!parsed.pins_on_top);
        assert_eq!(parsed.ignored, ["KeePass", "ms-teams: Microsoft Teams"].map(Program::parse));
        assert_eq!(Settings::parse(&parsed.to_string()), Ok(parsed));

        let alongside_on = format!("{legacy}ignore KeePass\npins-on-top on\nignore ms-teams: Microsoft Teams\n");
        let parsed = Settings::parse(&alongside_on).unwrap();
        assert!(parsed.pins_on_top);
        assert_eq!(parsed.ignored, ["KeePass", "ms-teams: Microsoft Teams"].map(Program::parse));
        assert_eq!(Settings::parse(&parsed.to_string()), Ok(parsed));
    }

    /// Cmd has on macOS the part that Ctrl has elsewhere.
    fn here(keys: &str) -> String {
        if !cfg!(target_os = "macos") {
            return if cfg!(target_os = "linux") { keys.replace("Win", "Super") } else { keys.to_owned() };
        }
        let name = |name| match name {
            "Ctrl" => "Cmd",
            "Win" => "Ctrl",
            "Alt" => "Option",
            other => other,
        };
        keys.split('+').map(name).collect::<Vec<_>>().join("+")
    }

    #[test]
    fn hotkeys_leave_typing_alone() {
        for good in ["Win+V", "Alt+V", "Ctrl+Alt+Shift+Win+9", "F13", "Shift+F1", "Ctrl+Shift+Alt+V"] {
            assert!(Hotkey::parse(&here(good)).is_some(), "{good}");
        }
        for bad in [
            "", "V", "Shift+V", "Ctrl+V", "Ctrl+Shift+V", "Alt+", "Alt+v", "Alt+é", "F25", "Hyper+V",
            "Ctrl+Ctrl+V", "Alt+Alt+V", "Ctrl++V", "+Alt+V", "Ctrl+F01", "Alt+F0", "F01",
        ] {
            assert!(Hotkey::parse(&here(bad)).is_none(), "{bad}");
        }
    }

    #[test]
    fn program_delimiters_and_concurrent_saves_survive() {
        let settings = Settings {
            ignored: vec![
                Program { file: "my: app".into(), name: "".into() },
                Program { file: "a%0A: b".into(), name: "bad\nline\r%25".into() },
                Program { file: "same: name".into(), name: "same: name".into() },
            ],
            ..Settings::default()
        };
        assert_eq!(Settings::parse(&settings.to_string()), Ok(settings.clone()));

        let dir = std::env::temp_dir().join(format!("clept-settings-race-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.txt");
        std::thread::scope(|scope| {
            for t in 0..4u64 {
                let file = &file;
                scope.spawn(move || {
                    for i in 0..25u64 {
                        let s = Settings { items: 100 + t * 100 + i, ..Settings::default() };
                        s.save(file).unwrap();
                    }
                });
            }
        });
        assert!(Settings::load(&file).unwrap().is_some());
        fs::remove_dir_all(dir).unwrap();
    }
}
