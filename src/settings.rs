//! What the user can change. It is a text file with a line for each setting, `name value`, and goes
//! through the pipe to the window and back as the same text.

use std::fmt::{self, Display, Formatter};
use std::fs;
use std::io::{Error, ErrorKind};
use std::path::Path;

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
    /// Ask before an item is deleted from the list.
    pub ask_delete: bool,
    /// The width and height of the list at 100% scaling, as the user last dragged it. On a screen with
    /// less room it opens smaller, and this stays.
    pub size: (u16, u16),
    /// Leave out copies that their program marked as private.
    pub skip_private: bool,
    /// Save nothing to disk.
    pub memory_only: bool,
    pub items: u64,
    pub megabytes: u64,
    pub days: u64,
    /// Whether `ignored` counts. The names stay when it does not, for when it does again.
    pub ignore_programs: bool,
    /// Programs whose copies are not kept.
    pub ignored: Vec<Program>,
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

impl Program {
    pub fn parse(text: &str) -> Program {
        let (file, name) = text.split_once(": ").unwrap_or((text, text));
        Program { file: file.to_owned(), name: name.to_owned() }
    }
}

impl Display for Program {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        if self.name == self.file { f.write_str(&self.file) } else { write!(f, "{}: {}", self.file, self.name) }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            hotkey: Hotkey::DEFAULT,
            paste: true,
            at_cursor: true,
            stripes: false,
            ask_delete: true,
            size: (560, 420),
            skip_private: true,
            memory_only: false,
            items: 500,
            megabytes: 200,
            days: 30,
            ignore_programs: false,
            ignored: Vec::new(),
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
        // Moved into place once it is whole, so a crash cannot leave half of it.
        let half = file.with_extension("half-written");
        fs::write(&half, self.to_string())?;
        fs::rename(half, file)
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
        Ok(Settings {
            hotkey: Hotkey::parse(hotkey).ok_or(hotkey)?,
            paste: on(value("paste")?)?,
            at_cursor: on(value("at-cursor")?)?,
            stripes: on(value("stripes")?)?,
            ask_delete: on(value("ask-delete")?)?,
            size: value("size").and_then(|value| size(value).ok_or(value))?,
            skip_private: on(value("skip-private")?)?,
            memory_only: on(value("memory-only")?)?,
            items: number(value("items")?)?,
            megabytes: number(value("megabytes")?)?,
            days: number(value("days")?)?,
            ignore_programs: on(value("ignore-programs")?)?,
            ignored: lines
                .map(|line| line.strip_prefix("ignore ").map(Program::parse).ok_or(line.to_owned()))
                .collect::<Result<_, _>>()?,
        })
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
        self.ignored.iter().try_for_each(|program| writeln!(f, "ignore {program}"))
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
        let (held, key) = text.rsplit_once('+').unwrap_or(("", text));
        let mut chars = key.chars();
        let key = match (chars.next()?, chars.as_str()) {
            (char, "") => HotkeyKey::Char(char),
            ('F', number) => HotkeyKey::F(number.parse().ok()?),
            _ => return None,
        };
        let mut hotkey = Hotkey { ctrl: false, alt: false, shift: false, win: false, key };
        for name in held.split('+').filter(|name| !name.is_empty()) {
            let held = [&mut hotkey.ctrl, &mut hotkey.alt, &mut hotkey.shift, &mut hotkey.win];
            *held.into_iter().zip(HELD).find(|(_, held)| *held == name)?.0 = true;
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
            ask_delete: false,
            size: (1280, 240),
            memory_only: true,
            ignore_programs: true,
            ignored: ["KeePass", "ms-teams: Microsoft Teams", "banco 2: Mi banco: 2"].map(Program::parse).into(),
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
            good + "something else\n",
        ] {
            assert!(Settings::parse(&bad).is_err(), "{bad}");
        }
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
        for bad in ["", "V", "Shift+V", "Ctrl+V", "Ctrl+Shift+V", "Alt+", "Alt+v", "Alt+é", "F25", "Hyper+V"] {
            assert!(Hotkey::parse(&here(bad)).is_none(), "{bad}");
        }
    }
}
