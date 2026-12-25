//! What the desktop knows of programs, in their desktop files: how they are called, which of them are
//! terminals, and which start when the user signs in. Clept's own messages are here too.

use std::ffi::OsString;
use std::io::Error;
use std::path::{Path, PathBuf};
use std::process::Command;

use clept::settings::Program;

use super::ID;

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
    local_data().into_iter().chain(std::env::split_paths(&system)).map(|dir| dir.join("applications")).collect()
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

/// Only when the desktop would start this copy of the program.
pub fn starts_at_sign_in() -> bool {
    let (Ok(file), Ok(expected)) = (sign_in_file(), sign_in_entry()) else { return false };
    std::fs::read_to_string(file).is_ok_and(|text| text == expected)
}

pub fn toggle_sign_in() -> Result<(), Error> {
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
}
