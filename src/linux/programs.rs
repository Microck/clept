//! What the desktop knows of programs, in their desktop files: how they are called, which of them are
//! terminals, and which start when the user signs in. Clept's own messages are here too.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use clept::settings::Program;
use rune_dbus::{Connection, MatchRule, ObjectPath, Value, VarDict};

use super::ID;

const PORTAL_SERVICE: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_BACKGROUND: &str = "org.freedesktop.portal.Background";
const PORTAL_REQUEST: &str = "org.freedesktop.portal.Request";
const PORTAL_REPLY: Duration = Duration::from_secs(10);
const PORTAL_ANSWER: Duration = Duration::from_secs(60);

/// Flatpak writes this file at the root of every sandbox instance (flatpak-metadata(5)).
fn is_flatpak() -> bool {
    Path::new("/.flatpak-info").exists()
}

/// A folder from the environment, or the one the standard gives under the user's home.
fn base(variable: &str, home: &str) -> Option<PathBuf> {
    let absolute = |path: OsString| Some(PathBuf::from(path)).filter(|path| path.is_absolute());
    std::env::var_os(variable).and_then(absolute).or_else(|| Some(std::env::home_dir()?.join(home)))
}

/// Where programs keep what belongs to the user and to this computer.
pub fn local_data() -> Option<PathBuf> {
    base("XDG_DATA_HOME", ".local/share")
}

/// Where the desktop files are, the most important first.
fn folders() -> Vec<PathBuf> {
    let system = std::env::var_os("XDG_DATA_DIRS").filter(|dirs| !dirs.is_empty()).unwrap_or("/usr/local/share:/usr/share".into());
    folders_for(is_flatpak(), std::env::home_dir().as_deref(), local_data(), &system)
}

/// In Flatpak, XDG_DATA_HOME and XDG_DATA_DIRS point at the sandbox runtime rather than the host,
/// so search the read-only host desktop-entry directories first.
fn folders_for(flatpak: bool, home: Option<&Path>, local: Option<PathBuf>, system: &OsStr) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if flatpak {
        if let Some(home) = home {
            dirs.push(home.join(".local/share/applications"));
            dirs.push(home.join(".local/share/flatpak/exports/share/applications"));
        }
        dirs.push(PathBuf::from("/run/host/usr/local/share/applications"));
        dirs.push(PathBuf::from("/run/host/usr/share/applications"));
    }
    for dir in local.into_iter().chain(std::env::split_paths(system)).map(|dir| dir.join("applications")) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

struct Entry {
    name: String,
    terminal: bool,
    /// What the program calls its windows when that is not the name of the file.
    class: String,
}

/// The languages of the user, as desktop files write them: "pt_BR", then "pt".
fn languages() -> Vec<String> {
    let set = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().filter_map(|name| std::env::var(name).ok()).find(|value| !value.is_empty());
    let set = set.unwrap_or_default();
    let whole = set.split(['.', '@']).next().unwrap_or_default();
    let language = whole.split('_').next().unwrap_or_default();
    [whole, language].into_iter().filter(|name| !name.is_empty()).map(str::to_owned).collect()
}

fn entry(text: &str, languages: &[String]) -> Option<Entry> {
    // The parts after the first are what the program's menu offers, with names of their own.
    let lines = text.lines().skip_while(|line| line.trim() != "[Desktop Entry]").skip(1).take_while(|line| !line.starts_with('['));
    let pairs: Vec<(&str, &str)> = lines.filter_map(|line| line.split_once('=')).map(|(key, value)| (key.trim(), value.trim())).collect();
    let value = |wanted: &str| pairs.iter().find(|(key, _)| *key == wanted).map(|(_, value)| *value);
    let translated = languages.iter().find_map(|language| value(&format!("Name[{language}]")));
    Some(Entry {
        name: translated.or_else(|| value("Name"))?.to_owned(),
        terminal: value("Categories").is_some_and(|all| all.split(';').any(|one| one == "TerminalEmulator")),
        class: value("StartupWMClass").unwrap_or_default().to_owned(),
    })
}

/// The desktop file of a program that calls its windows this. Most name them like the file. The rest
/// say so in the file, or differ in upper and lower case.
fn find(program: &str) -> Option<Entry> {
    if program.is_empty() {
        return None;
    }
    let (folders, languages) = (folders(), languages());
    let read = |path: &Path| entry(&std::fs::read_to_string(path).ok()?, &languages);
    // A name with a slash in it would lead out of the folder.
    if !program.contains('/')
        && let Some(found) = folders.iter().find_map(|folder| read(&folder.join(format!("{program}.desktop"))))
    {
        return Some(found);
    }
    let files = folders.iter().filter_map(|folder| folder.read_dir().ok()).flatten().filter_map(|file| Some(file.ok()?.path()));
    files.filter(|path| path.extension().is_some_and(|end| end == "desktop")).find_map(|path| {
        let same = path.file_stem().is_some_and(|name| name.eq_ignore_ascii_case(program));
        read(&path).filter(|entry| same || entry.class.eq_ignore_ascii_case(program))
    })
}

/// How the settings show a program.
pub fn program(file: &str) -> Program {
    let name = find(file).map_or(file.to_owned(), |entry| entry.name);
    Program { file: file.to_owned(), name }
}

/// Terminals paste with Ctrl+Shift+V, as Ctrl+V is one of the keys they pass on.
pub fn is_terminal(file: &str) -> bool {
    find(file).is_some_and(|entry| entry.terminal)
}

// ---- start at sign-in ------------------------------------------------------------

fn sign_in_file() -> Result<PathBuf, Error> {
    let folder = base("XDG_CONFIG_HOME", ".config").ok_or(Error::other("there is no home folder"))?;
    Ok(folder.join("autostart").join(format!("{ID}.desktop")))
}

/// What the file for this copy of the program holds.
fn sign_in_entry() -> Result<String, Error> {
    // These have a meaning inside quotes, and a percent sign everywhere.
    let mut program = String::new();
    for char in std::env::current_exe()?.display().to_string().chars() {
        match char {
            // The file's own rules want the backslash twice, and those of the command twice again.
            '\\' => program += r"\\\\",
            '"' | '`' | '$' => program += &format!(r"\\{char}"),
            '%' => program += "%%",
            other => program.push(other),
        }
    }
    Ok(format!("[Desktop Entry]\nType=Application\nName=Clept\nIcon={ID}\nExec=\"{program}\"\n"))
}

fn portal_state_file() -> Result<PathBuf, Error> {
    let folder = base("XDG_CONFIG_HOME", ".config").ok_or(Error::other("there is no home folder"))?;
    Ok(folder.join("clept").join("portal-autostart"))
}

fn write_portal_state(path: &Path, enabled: bool) -> Result<(), Error> {
    if enabled {
        std::fs::create_dir_all(path.parent().expect("it is in a folder"))?;
        return std::fs::write(path, "1\n");
    }
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(why) if why.kind() == ErrorKind::NotFound => Ok(()),
        Err(why) => Err(why),
    }
}

fn portal_request_path(unique_name: &str, token: &str) -> String {
    let sender = unique_name.trim_start_matches(':').replace('.', "_");
    format!("/org/freedesktop/portal/desktop/request/{sender}/{token}")
}

#[derive(Debug, PartialEq, Eq)]
enum PortalResponse {
    Completed(bool),
    Cancelled,
}

fn parse_portal_response(code: u32, results: &VarDict) -> Result<PortalResponse, Error> {
    match code {
        0 => {
            let granted = matches!(results.get("autostart").map(Value::unwrap_variants), Some(Value::Bool(true)));
            Ok(PortalResponse::Completed(granted))
        }
        1 => Ok(PortalResponse::Cancelled),
        other => Err(Error::other(format!("the desktop portal rejected the autostart request ({other})"))),
    }
}

/// Asks the host desktop via xdg-desktop-portal to register or remove autostart for this Flatpak.
fn request_portal_autostart(want: bool) -> Result<PortalResponse, Error> {
    static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
    let dbus_err = |why: rune_dbus::Error| Error::other(why.to_string());
    let bus = Connection::session_timeout(PORTAL_REPLY).map_err(dbus_err)?;
    let unique = bus.unique_name().ok_or_else(|| Error::other("session bus has no unique name"))?.to_owned();
    let token = format!("clept_{}_{}", std::process::id(), NEXT_TOKEN.fetch_add(1, Relaxed));
    let expected = portal_request_path(&unique, &token);
    let rule = |path: &str| {
        MatchRule::signal().sender(PORTAL_SERVICE).path(path).interface(PORTAL_REQUEST).member("Response")
    };
    let sub = bus.subscribe(rule(&expected), PORTAL_REPLY).map_err(dbus_err)?;
    let options = HashMap::from([
        ("handle_token", Value::Str(token)),
        ("reason", Value::Str("Start Clept when you sign in".to_owned())),
        ("autostart", Value::Bool(want)),
    ]);
    let handle: ObjectPath = bus
        .call(Some(PORTAL_SERVICE), PORTAL_PATH, Some(PORTAL_BACKGROUND), "RequestBackground", &("", options), PORTAL_REPLY)
        .map_err(dbus_err)?;
    let sub = if handle.as_str() == expected {
        sub
    } else {
        bus.unsubscribe(sub);
        bus.subscribe(rule(handle.as_str()), PORTAL_REPLY).map_err(dbus_err)?
    };
    let signal = bus.wait_signal(sub, Some(PORTAL_ANSWER), None).map_err(dbus_err)?;
    let (code, results): (u32, VarDict) = signal.decode_body().map_err(dbus_err)?;
    parse_portal_response(code, &results)
}

fn toggle_portal_sign_in() -> Result<(), Error> {
    let state = portal_state_file()?;
    let want = !state.exists();
    match request_portal_autostart(want)? {
        PortalResponse::Cancelled => Ok(()),
        PortalResponse::Completed(granted) => {
            write_portal_state(&state, granted)?;
            if want && !granted {
                return Err(Error::other("the desktop did not allow Clept to start at sign-in"));
            }
            if !want && granted {
                return Err(Error::other("the desktop kept Clept starting at sign-in"));
            }
            Ok(())
        }
    }
}

/// Only when the desktop would start this copy of the program.
pub fn starts_at_sign_in() -> bool {
    if is_flatpak() {
        return portal_state_file().is_ok_and(|path| path.exists());
    }
    let (Ok(file), Ok(expected)) = (sign_in_file(), sign_in_entry()) else { return false };
    std::fs::read_to_string(file).is_ok_and(|text| text == expected)
}

pub fn toggle_sign_in() -> Result<(), Error> {
    if is_flatpak() {
        return toggle_portal_sign_in();
    }
    let file = sign_in_file()?;
    if starts_at_sign_in() {
        return std::fs::remove_file(file);
    }
    std::fs::create_dir_all(file.parent().expect("it is in a folder"))?;
    std::fs::write(file, sign_in_entry()?)
}

// ---- messages --------------------------------------------------------------------

/// No desktop has a message box of its own, so the window's program shows it. Returns once the user has
/// answered: no lock may be held.
fn message(kind: &str, text: &str) -> bool {
    let shown = std::env::current_exe().and_then(|me| Command::new(me.with_file_name("clept-window")).args([kind, text]).status());
    // At least the desktop's log has it.
    shown.inspect_err(|_| eprintln!("clept: {text}")).is_ok_and(|status| status.success())
}

pub fn alert(text: &str) {
    message("--alert", text);
}

pub fn ask(text: &str) -> bool {
    message("--ask", text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_files_are_read_in_the_users_language() {
        let text = "# x\n[Desktop Entry]\nName=Files\nName[pt]=Arquivos\nCategories=System;TerminalEmulator;\nStartupWMClass=org.Files\n\n[Desktop Action new]\nName=New\n";
        let read = |languages: &[&str]| entry(text, &languages.iter().map(|&name| name.to_owned()).collect::<Vec<_>>()).unwrap();
        assert_eq!(read(&["pt_BR", "pt"]).name, "Arquivos");
        let english = read(&["de"]);
        assert_eq!((english.name.as_str(), english.terminal, english.class.as_str()), ("Files", true, "org.Files"));
        assert!(entry("[Desktop Action new]\nName=New\n", &[]).is_none());
    }

    #[test]
    fn flatpak_folders_search_host_desktop_entries_first() {
        let home = Path::new("/home/alice");
        let native = folders_for(false, Some(home), Some(home.join(".local/share")), OsStr::new("/usr/local/share:/usr/share"));
        assert_eq!(
            native,
            vec![
                PathBuf::from("/home/alice/.local/share/applications"),
                PathBuf::from("/usr/local/share/applications"),
                PathBuf::from("/usr/share/applications"),
            ]
        );
        let sandbox = folders_for(
            true,
            Some(home),
            Some(home.join(".var/app/io.github.microck.clept/data")),
            OsStr::new("/app/share:/usr/share"),
        );
        assert_eq!(
            sandbox,
            vec![
                PathBuf::from("/home/alice/.local/share/applications"),
                PathBuf::from("/home/alice/.local/share/flatpak/exports/share/applications"),
                PathBuf::from("/run/host/usr/local/share/applications"),
                PathBuf::from("/run/host/usr/share/applications"),
                PathBuf::from("/home/alice/.var/app/io.github.microck.clept/data/applications"),
                PathBuf::from("/app/share/applications"),
                PathBuf::from("/usr/share/applications"),
            ]
        );
    }

    #[test]
    fn portal_request_path_and_responses_follow_spec() {
        assert_eq!(
            portal_request_path(":1.42", "clept_9_1"),
            "/org/freedesktop/portal/desktop/request/1_42/clept_9_1"
        );
        let yes = HashMap::from([("autostart".to_owned(), Value::Bool(true))]);
        let no = HashMap::from([("autostart".to_owned(), Value::Bool(false))]);
        assert_eq!(parse_portal_response(0, &yes).unwrap(), PortalResponse::Completed(true));
        assert_eq!(parse_portal_response(0, &no).unwrap(), PortalResponse::Completed(false));
        assert_eq!(parse_portal_response(0, &HashMap::new()).unwrap(), PortalResponse::Completed(false));
        assert_eq!(parse_portal_response(1, &HashMap::new()).unwrap(), PortalResponse::Cancelled);
        assert!(parse_portal_response(2, &HashMap::new()).is_err());
    }

    #[test]
    fn portal_state_file_tracks_enabled_and_disabled() {
        let dir = std::env::temp_dir().join(format!("clept-portal-state-{}", std::process::id()));
        let state = dir.join("clept/portal-autostart");
        write_portal_state(&state, false).unwrap();
        assert!(!state.exists());
        write_portal_state(&state, true).unwrap();
        assert!(state.exists());
        write_portal_state(&state, false).unwrap();
        assert!(!state.exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
