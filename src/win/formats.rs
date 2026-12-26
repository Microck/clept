//! What Clept reads from the Windows clipboard and writes to it: the clipboard itself, and clips as
//! the formats Windows programs use.

use std::ptr::null_mut;

use clept::preview::{PIXELS_MAX, decoder, png_size};
use clept::store::{Clip, FILES, Kind, PNG, TEXT};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Ole::{CF_BITMAP, CF_DIB, CF_HDROP, CF_UNICODETEXT};
use windows_sys::Win32::UI::Shell::{DROPFILES, DragQueryFileW, HDROP};

use super::text16;
use crate::tray::ITEM_MAX;

/// Kept as Windows has them, beside the text.
const RICH: [&str; 2] = ["HTML Format", "Rich Text Format"];

/// The clipboard, open. Only one program can have it at a time.
pub struct Clipboard;

impl Clipboard {
    pub fn open(hwnd: HWND) -> Option<Clipboard> {
        (unsafe { OpenClipboard(hwnd) } != 0).then_some(Clipboard)
    }

    fn has(&self, format: u32) -> bool {
        unsafe { IsClipboardFormatAvailable(format) != 0 }
    }

    /// The bytes of a format, or None when it is missing or the program that copied does not deliver.
    fn read(&self, format: u32) -> Option<Vec<u8>> {
        unsafe {
            let memory = GetClipboardData(format);
            if memory.is_null() {
                return None;
            }
            let size = GlobalSize(memory);
            if size > ITEM_MAX {
                return None;
            }
            let start = GlobalLock(memory) as *const u8;
            if start.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(start, size).to_vec();
            GlobalUnlock(memory);
            Some(bytes)
        }
    }

    /// Replaces everything on it. False when Windows refused some of it.
    pub fn replace(&self, formats: &[(u32, Vec<u8>)]) -> bool {
        unsafe { EmptyClipboard() };
        formats.iter().all(|(format, bytes)| self.write(*format, bytes))
    }

    fn write(&self, format: u32, bytes: &[u8]) -> bool {
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if memory.is_null() {
                return false;
            }
            if !bytes.is_empty() {
                let dest = GlobalLock(memory);
                if dest.is_null() {
                    GlobalFree(memory);
                    return false;
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), dest.cast(), bytes.len());
                GlobalUnlock(memory);
            }
            // From here the memory is Windows' own, unless it was refused.
            if SetClipboardData(format, memory).is_null() {
                GlobalFree(memory);
                return false;
            }
        }
        true
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

fn named(format: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(text16(format).as_ptr()) }
}

/// Whether the program that copied asked that nothing keeps it, as password managers do. This
/// looks at names only, except for the one marker whose value matters.
pub fn is_private(clipboard: &Clipboard) -> bool {
    let history = named("CanIncludeInClipboardHistory");
    clipboard.has(named("ExcludeClipboardContentFromMonitorProcessing"))
        || clipboard.has(named("Clipboard Viewer Ignore"))
        // Anything but a clear yes counts as no.
        || clipboard.has(history) && !clipboard.read(history).is_some_and(|value| value.starts_with(&[1, 0, 0, 0]))
}

/// What a program copied. Files and text come before pictures, as Office adds a picture to text.
pub enum Copied {
    Clip(Clip),
    /// Blue, green, red, unused; top row first.
    Pixels { size: (u32, u32), bytes: Vec<u8> },
}

pub fn read(clipboard: &Clipboard) -> Option<Copied> {
    if clipboard.has(CF_HDROP as u32) {
        return read_files(clipboard).map(Copied::Clip);
    }
    if clipboard.has(CF_UNICODETEXT as u32) {
        return read_text(clipboard).map(Copied::Clip);
    }
    // Only PNG keeps see-through parts, so it is the first choice.
    if let Some(bytes) = clipboard.read(named("PNG"))
        && let Some(size) = png_size(&bytes)
    {
        return Some(Copied::Clip(picture(size, bytes)));
    }
    clipboard.has(CF_BITMAP as u32).then(|| read_pixels(clipboard)).flatten()
}

fn read_text(clipboard: &Clipboard) -> Option<Clip> {
    let bytes = clipboard.read(CF_UNICODETEXT as u32)?;
    let units = bytes.as_chunks().0.iter().map(|&pair| u16::from_le_bytes(pair)).take_while(|&unit| unit != 0);
    let text: String = char::decode_utf16(units).map(|part| part.unwrap_or(char::REPLACEMENT_CHARACTER)).collect();
    if text.is_empty() {
        return None;
    }
    // Only the start is shown and searched, so a big copy is not in memory twice.
    let start = text[..text.floor_char_boundary(Clip::TEXT_MAX)].to_owned();
    let mut total = text.len();
    let mut formats = vec![(TEXT.to_owned(), text.into_bytes())];
    for name in RICH {
        if let Some(bytes) = clipboard.read(named(name))
            && total + bytes.len() <= ITEM_MAX
        {
            total += bytes.len();
            formats.push((name.to_owned(), bytes));
        }
    }
    Some(Clip { kind: Kind::Text, size: (0, 0), text: start, formats })
}

fn read_files(_open: &Clipboard) -> Option<Clip> {
    let paths = unsafe {
        let drop = GetClipboardData(CF_HDROP as u32) as HDROP;
        if drop.is_null() {
            return None;
        }
        let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
        (0..count)
            .filter_map(|at| {
                let chars = DragQueryFileW(drop, at, null_mut(), 0);
                if chars == 0 || chars == u32::MAX {
                    return None;
                }
                let mut path = vec![0u16; chars as usize + 1];
                let copied = DragQueryFileW(drop, at, path.as_mut_ptr(), path.len() as u32);
                (copied > 0 && (copied as usize) < path.len())
                    .then(|| String::from_utf16_lossy(&path[..copied as usize]))
            })
            .collect::<Vec<_>>()
    };
    let text = paths.join("\n");
    (!text.is_empty()).then(|| Clip {
        kind: Kind::Files,
        size: (paths.len() as u32, 0),
        // The names first, as the list shows only them. The slash, which no name can have, ends them.
        text: paths.iter().map(|path| path.rsplit('\\').next().unwrap_or(path)).collect::<Vec<_>>().join(", ") + " / " + &text,
        formats: vec![(FILES.to_owned(), text.into_bytes())],
    })
}

/// Windows turns every kind of picture it knows into CF_BITMAP, so there is only one to read.
fn read_pixels(_open: &Clipboard) -> Option<Copied> {
    unsafe {
        let bitmap = GetClipboardData(CF_BITMAP as u32);
        let mut about = BITMAP::default();
        if bitmap.is_null() || GetObjectW(bitmap, size_of::<BITMAP>() as i32, (&raw mut about).cast()) == 0 {
            return None;
        }
        let size = (u32::try_from(about.bmWidth).ok()?, u32::try_from(about.bmHeight).ok()?);
        if !(1..=PIXELS_MAX).contains(&(size.0 as u64 * size.1 as u64)) {
            return None;
        }
        let mut bytes = vec![0; size.0 as usize * size.1 as usize * 4];
        let mut info = BITMAPINFO { bmiHeader: header(size, true), ..Default::default() };
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return None;
        }
        let rows = GetDIBits(screen, bitmap, 0, size.1, bytes.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
        ReleaseDC(null_mut(), screen);
        (rows != 0).then_some(Copied::Pixels { size, bytes })
    }
}

/// 32 bits a pixel, with the top or the bottom row first.
fn header(size: (u32, u32), top_first: bool) -> BITMAPINFOHEADER {
    BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: size.0 as i32,
        biHeight: if top_first { -(size.1 as i32) } else { size.1 as i32 },
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..Default::default()
    }
}

fn picture(size: (u32, u32), png: Vec<u8>) -> Clip {
    Clip { kind: Kind::Image, size, text: String::new(), formats: vec![(PNG.to_owned(), png)] }
}

impl Copied {
    pub fn into_clip(self) -> Option<Clip> {
        match self {
            Copied::Clip(clip) => Some(clip),
            Copied::Pixels { size, mut bytes } => {
                // Red, green, blue. The fourth byte means nothing here: some programs leave it 0 on
                // solid pictures. Done in place, as a 4K screen is 33 MB already.
                let count = bytes.len() / 4;
                for at in 0..count {
                    let [blue, green, red] = [bytes[at * 4], bytes[at * 4 + 1], bytes[at * 4 + 2]];
                    bytes[at * 3..at * 3 + 3].copy_from_slice(&[red, green, blue]);
                }
                bytes.truncate(count * 3);
                let mut out = Vec::new();
                let mut encoder = png::Encoder::new(&mut out, size.0, size.1);
                encoder.set_color(png::ColorType::Rgb);
                encoder.set_compression(png::Compression::Fast);
                encoder.write_header().ok()?.write_image_data(&bytes).ok()?;
                Some(picture(size, out))
            }
        }
    }
}

/// A clip as Windows programs expect it.
pub fn for_windows(clip: &Clip, plain: bool) -> Vec<(u32, Vec<u8>)> {
    clip.formats
        .iter()
        .filter(|(name, _)| !plain || !RICH.contains(&name.as_str()))
        .flat_map(|(name, bytes)| format_for_windows(name, bytes))
        .collect()
}

fn format_for_windows(name: &str, bytes: &[u8]) -> Vec<(u32, Vec<u8>)> {
    // With a zero after it.
    let utf16 = |text: &str| text16(text).into_iter().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    match name {
        TEXT => vec![(CF_UNICODETEXT as u32, utf16(&String::from_utf8_lossy(bytes)))],
        FILES => {
            // The head, then each path with a zero after it, then one more zero.
            let head = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, fWide: 1, ..Default::default() };
            let mut out = unsafe { bytes_of(&head) };
            out.extend(utf16(&String::from_utf8_lossy(bytes).replace('\n', "\0")));
            out.extend([0; 2]);
            vec![(CF_HDROP as u32, out)]
        }
        // Many programs still read only the old bitmap.
        PNG => std::iter::once((named("PNG"), bytes.to_vec())).chain(bitmap(bytes).map(|dib| (CF_DIB as u32, dib))).collect(),
        rich => vec![(named(rich), bytes.to_vec())],
    }
}

/// Safe only for a struct without padding, as the Windows ones here are.
unsafe fn bytes_of<T>(head: &T) -> Vec<u8> {
    unsafe { std::slice::from_raw_parts(std::ptr::from_ref(head).cast(), size_of::<T>()) }.to_vec()
}

/// A PNG as the bytes of CF_DIB: a header, then blue, green, red, alpha with the bottom row first.
fn bitmap(png: &[u8]) -> Option<Vec<u8>> {
    let mut reader = decoder(png)?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut pixels).ok()?;
    if frame.width == 0 || frame.height == 0 || frame.line_size == 0 {
        return None;
    }
    let size = (frame.width, frame.height);
    if !(1..=PIXELS_MAX).contains(&(size.0 as u64 * size.1 as u64)) {
        return None;
    }
    let mut out = unsafe { bytes_of(&header(size, false)) };
    out.reserve(size.0 as usize * size.1 as usize * 4);
    for line in pixels[..frame.buffer_size()].rchunks_exact(frame.line_size) {
        match frame.color_type {
            png::ColorType::Rgba => out.extend(line.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]])),
            png::ColorType::GrayscaleAlpha => out.extend(line.as_chunks::<2>().0.iter().flat_map(|p| [p[0], p[0], p[0], p[1]])),
            _ => return None,
        }
    }
    Some(out)
}
