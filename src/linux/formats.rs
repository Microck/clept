//! What Clept reads from a Linux clipboard and writes to it: clips as the types Linux programs use.
//! Wayland and X11 name them alike, so both share this file.

use std::sync::Arc;

use clept::preview::decoder;
use clept::store::{Clip, FILES, Kind, PNG, TEXT};

use super::clipboard::Types;
use crate::tray::ITEM_MAX;

/// Only Clept offers this one, so it knows its own copies again.
pub const OWN: &str = "application/x-clept";

/// KeePassXC, KWallet and others offer it with "secret" in it when nothing may keep the copy.
const PRIVATE: &str = "x-kde-passwordManagerHint";

/// The first that is offered is read. X11 programs from before MIME types know only the last three.
const TEXTS: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "TEXT", "STRING"];

/// Kept as the program gave them, beside the text.
const RICH: [&str; 2] = ["text/html", "text/rtf"];

const URIS: &str = "text/uri-list";
const IMAGE: &str = "image/png";
/// What file managers read, as only this one says whether the files were cut or copied.
const GNOME_FILES: &str = "x-special/gnome-copied-files";

/// X11 assigns numbers to these names when the clipboard connects.
pub fn readable() -> impl Iterator<Item = &'static str> {
    [OWN, PRIVATE, URIS, IMAGE].into_iter().chain(TEXTS).chain(RICH)
}

/// The types that another program offers, and a way to read one: None when it does not deliver, or
/// more than ITEM_MAX.
pub struct Offer<'a> {
    pub types: &'a [String],
    pub read: &'a mut dyn FnMut(&str) -> Option<Vec<u8>>,
}

impl Offer<'_> {
    fn has(&self, name: &str) -> bool {
        self.types.iter().any(|offered| offered == name)
    }

    pub fn is_own(&self) -> bool {
        self.has(OWN)
    }

    /// Whether the program that copied asked that nothing keeps it, as password managers do. Anything
    /// but a clear no counts as yes.
    pub fn is_private(&mut self) -> bool {
        self.has(PRIVATE) && (self.read)(PRIVATE).is_none_or(|hint| hint.trim_ascii() != b"public")
    }

    /// Files and text come before pictures, as office programs add a picture to text.
    pub fn clip(&mut self) -> Option<Clip> {
        // Browsers offer links as URIs too. Those are text.
        if self.has(URIS)
            && let Some(clip) = (self.read)(URIS).and_then(|uris| files(&uris))
        {
            return Some(clip);
        }
        if let Some(name) = TEXTS.into_iter().find(|name| self.has(name)) {
            return self.text(name);
        }
        let png = self.has(IMAGE).then(|| (self.read)(IMAGE)).flatten()?;
        let size = decoder(&png).map(|reader| (reader.info().width, reader.info().height))?;
        Some(Clip { kind: Kind::Image, size, text: String::new(), formats: vec![(PNG.to_owned(), png)] })
    }

    fn text(&mut self, name: &str) -> Option<Clip> {
        let bytes = (self.read)(name)?;
        let mut text = match String::from_utf8(bytes) {
            Ok(text) => text,
            // By its definition STRING is Latin-1, whose bytes are the first 256 characters.
            Err(wrong) if name == "STRING" => wrong.as_bytes().iter().map(|&byte| byte as char).collect(),
            Err(wrong) => String::from_utf8_lossy(wrong.as_bytes()).into_owned(),
        };
        // Some programs count the zero of C as part of the text.
        text.truncate(text.trim_end_matches('\0').len());
        if text.is_empty() {
            return None;
        }
        // Only the start is shown and searched, so a big copy is not in memory twice.
        let start = text[..text.floor_char_boundary(Clip::TEXT_MAX)].to_owned();
        let mut total = text.len();
        let mut formats = vec![(TEXT.to_owned(), text.into_bytes())];
        for name in RICH {
            if self.has(name)
                && let Some(bytes) = (self.read)(name)
                && total + bytes.len() <= ITEM_MAX
            {
                total += bytes.len();
                formats.push((name.to_owned(), bytes));
            }
        }
        Some(Clip { kind: Kind::Text, size: (0, 0), text: start, formats })
    }
}

/// None unless every line is a file on this computer.
fn files(uris: &[u8]) -> Option<Clip> {
    let uris = std::str::from_utf8(uris).ok()?;
    let lines = uris.lines().map(|line| line.trim_end_matches('\0')).filter(|line| !line.is_empty() && !line.starts_with('#'));
    let paths = lines.map(path).collect::<Option<Vec<_>>>()?;
    let text = paths.join("\n");
    (!text.is_empty()).then(|| Clip {
        kind: Kind::Files,
        size: (paths.len() as u32, 0),
        // The names first, as the list shows only them. The slash, which no name can have, ends them.
        text: paths.iter().map(|path| name(path)).collect::<Vec<_>>().join(", ") + " / " + &text,
        formats: vec![(FILES.to_owned(), text.into_bytes())],
    })
}

/// The root has no name, so it shows as what it is.
fn name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or(path)
}

/// file:///home/me/a%20b, or with this computer's name after the two slashes. A path with a line break
/// in it could not be told from two paths, so it is none.
fn path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let mut bytes = rest[rest.find('/')?..].bytes();
    let mut path = Vec::new();
    while let Some(byte) = bytes.next() {
        path.push(match byte {
            b'%' => {
                let digit = |byte: Option<u8>| (byte? as char).to_digit(16);
                (digit(bytes.next())? * 16 + digit(bytes.next())?) as u8
            }
            other => other,
        });
    }
    String::from_utf8(path).ok().filter(|path| !path.contains(['\n', '\r', '\0']))
}

fn uri(path: &str) -> String {
    let mut uri = "file://".to_owned();
    for byte in path.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => uri.push(byte as char),
            other => uri += &format!("%{other:02X}"),
        }
    }
    uri
}

/// A clip as Linux programs expect it, with Clept's own type at the end. Its bytes move there, as a picture
/// may be big.
pub fn for_linux(clip: Clip, plain: bool) -> Types {
    let mut types = Vec::new();
    for (name, mut bytes) in clip.formats.into_iter().filter(|(name, _)| !plain || !RICH.contains(&name.as_str())) {
        // Joined texts can have spare room, which would stay until the next copy.
        bytes.shrink_to_fit();
        let shared = Arc::new(bytes);
        match name.as_str() {
            TEXT => types.extend(TEXTS.map(|name| (name.to_owned(), shared.clone()))),
            FILES => {
                let paths = String::from_utf8_lossy(&shared);
                let uris: Vec<String> = paths.split('\n').filter(|path| !path.is_empty()).map(uri).collect();
                types.push((URIS.to_owned(), Arc::new(uris.iter().flat_map(|uri| [uri, "\r\n"]).collect::<String>().into_bytes())));
                types.push((GNOME_FILES.to_owned(), Arc::new(format!("copy\n{}", uris.join("\n")).into_bytes())));
                // Terminals and editors get the paths.
                types.extend(TEXTS.map(|name| (name.to_owned(), shared.clone())));
            }
            PNG => types.push((IMAGE.to_owned(), shared)),
            _ => types.push((name, shared)),
        }
    }
    types.push((OWN.to_owned(), Arc::default()));
    types
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(offered: &[(&str, &[u8])]) -> (bool, Option<Clip>) {
        let types: Vec<String> = offered.iter().map(|(name, _)| name.to_string()).collect();
        let mut read = |name: &str| offered.iter().find(|(offered, _)| *offered == name).map(|(_, bytes)| bytes.to_vec());
        let mut offer = Offer { types: &types, read: &mut read };
        (offer.is_private(), offer.clip())
    }

    #[test]
    fn only_a_clear_no_makes_a_marked_copy_public() {
        for (hint, private) in [("secret", true), ("", true), ("public", false), ("public\n", false)] {
            assert_eq!(read(&[("text/plain", b"x"), (PRIVATE, hint.as_bytes())]).0, private, "{hint}");
        }
        assert!(!read(&[("text/plain", b"x")]).0);
    }

    #[test]
    fn text_keeps_its_formatting() {
        let (_, clip) = read(&[("image/png", b"?"), ("STRING", b"?"), ("text/html", b"<b>\xc3\xa1</b>"), ("UTF8_STRING", "á\0".as_bytes())]);
        let clip = clip.unwrap();
        assert_eq!((clip.kind, clip.text.as_str()), (Kind::Text, "á"));
        assert_eq!(clip.formats, [("text".to_owned(), "á".into()), ("text/html".to_owned(), b"<b>\xc3\xa1</b>".to_vec())]);
        let names = |plain| for_linux(clip.clone(), plain).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        assert!(names(false).contains(&"text/html".to_owned()) && !names(true).contains(&"text/html".to_owned()));
        assert_eq!(read(&[("STRING", b"\xe1")]).1.unwrap().text, "á");
    }

    #[test]
    fn files_survive_both_ways() {
        let copied = b"# comment\r\nfile:///tmp/a%20b%C3%A1.txt\r\nfile://pc/tmp/50%25\r\n";
        let clip = read(&[("text/plain", b"x"), (URIS, copied)]).1.unwrap();
        assert_eq!((clip.kind, clip.size.0), (Kind::Files, 2));
        assert_eq!(clip.text, "a bá.txt, 50% / /tmp/a bá.txt\n/tmp/50%");
        let types = for_linux(clip.clone(), false);
        let of = |name: &str| String::from_utf8(types.iter().find(|(offered, _)| offered == name).unwrap().1.to_vec()).unwrap();
        assert_eq!(of(URIS), "file:///tmp/a%20b%C3%A1.txt\r\nfile:///tmp/50%25\r\n");
        assert_eq!(of(GNOME_FILES), "copy\nfile:///tmp/a%20b%C3%A1.txt\nfile:///tmp/50%25");
        assert_eq!(read(&[(URIS, of(URIS).as_bytes())]).1.unwrap(), clip);
    }

    #[test]
    fn bytes_move_without_a_copy_or_spare_room() {
        let clip = |kind, name: &str, bytes| Clip { kind, size: (1, 1), text: String::new(), formats: vec![(name.to_owned(), bytes)] };
        let png = vec![7; 100_000];
        let at = png.as_ptr();
        assert_eq!(for_linux(clip(Kind::Image, PNG, png), false)[0].1.as_ptr(), at);
        let mut joined = Vec::with_capacity(100_000);
        joined.extend(b"a\nb");
        let text = &for_linux(clip(Kind::Text, TEXT, joined), false)[0].1;
        assert_eq!(text.as_slice(), b"a\nb");
        // The allocator may leave a little.
        assert!(text.capacity() < 1000, "kept {} bytes", text.capacity());
    }

    #[test]
    fn a_link_is_text() {
        let clip = read(&[(URIS, b"https://example.com/"), ("text/plain", b"https://example.com/")]).1.unwrap();
        assert_eq!(clip.kind, Kind::Text);
        for not_a_file in ["file://", "file:///a%2", "file:///a%zz", "file:///a%0Ab", "file:///a%0Db", "/tmp/a"] {
            assert_eq!(path(not_a_file), None, "{not_a_file}");
        }
    }
}
