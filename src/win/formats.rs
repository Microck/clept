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

    /// Replaces everything on it. False when Windows refused some of it. The old content is gone then, as only
    /// emptying the clipboard gives Clept the right to write to it.
    pub fn replace(&self, formats: Vec<(u32, Block)>) -> bool {
        unsafe { EmptyClipboard() };
        formats.into_iter().all(|(format, block)| self.hand_over(format, block))
    }

    fn hand_over(&self, format: u32, block: Block) -> bool {
        // When Windows refuses the memory, it stays Clept's, and `block` frees it.
        if unsafe { SetClipboardData(format, block.memory) }.is_null() {
            return false;
        }
        // From here it is Windows' own.
        std::mem::forget(block);
        true
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

/// Windows had no memory for a block, or would not lock it.
#[derive(Debug)]
pub struct NoMemory;

/// Memory as the clipboard takes it, which may move while nobody has it locked. This owns it until Windows does.
pub struct Block {
    memory: HGLOBAL,
    /// What was asked for. Windows may give more, and says nothing about what is in there.
    len: usize,
}

impl Block {
    /// All zero. An empty one is fine for the clipboard, but Windows cannot lock it.
    fn new(len: usize) -> Result<Block, NoMemory> {
        let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, len) };
        if memory.is_null() { Err(NoMemory) } else { Ok(Block { memory, len }) }
    }

    fn of(bytes: &[u8]) -> Result<Block, NoMemory> {
        let mut block = Block::new(bytes.len())?;
        if !bytes.is_empty() {
            block.with(|to| to.copy_from_slice(bytes))?;
        }
        Ok(block)
    }

    /// `head`, then the text in UTF-16 with `line` for each line end, then `zeros` units of zero. A part of the text is
    /// valid UTF-8, and whether something broken comes after it. They are gone through twice, to count and to write,
    /// so a long text needs no second buffer of its size.
    fn of_text<'a>(head: &[u8], parts: impl Iterator<Item = (&'a str, bool)> + Clone, line: u8, zeros: usize) -> Result<Block, NoMemory> {
        let count: usize = parts.clone().map(|(text, broken)| units(text) + usize::from(broken)).sum();
        let mut block = Block::new(head.len() + (count + zeros) * 2)?;
        block.with(|to| {
            let (start, rest) = to.split_at_mut(head.len());
            start.copy_from_slice(head);
            let mut rest = rest.as_chunks_mut().0;
            for (text, broken) in parts {
                let (to, after) = rest.split_at_mut(units(text));
                // Only ASCII has a unit for each byte. The compiler makes this loop write many at once.
                if to.len() == text.len() {
                    to.iter_mut().zip(text.bytes()).for_each(|(to, byte)| *to = [if byte == b'\n' { line } else { byte }, 0]);
                } else {
                    let unit = |unit| if unit == b'\n' as u16 { line as u16 } else { unit };
                    to.iter_mut().zip(text.encode_utf16()).for_each(|(to, of)| *to = unit(of).to_le_bytes());
                }
                rest = after;
                if broken {
                    rest[0] = (char::REPLACEMENT_CHARACTER as u16).to_le_bytes();
                    rest = &mut rest[1..];
                }
            }
            // The block was zero already, so what is left is right.
        })?;
        Ok(block)
    }

    /// Locks the bytes for as long as `run` takes. It borrows the block, so nothing can grow, free or hand it over
    /// meanwhile, and no reference to the bytes can outlive the lock.
    fn with<T>(&mut self, run: impl FnOnce(&mut [u8]) -> T) -> Result<T, NoMemory> {
        let start = unsafe { GlobalLock(self.memory) } as *mut u8;
        if start.is_null() {
            return Err(NoMemory);
        }
        // new() and grow() had Windows zero all of these, and locked memory stays where it is.
        let done = run(unsafe { std::slice::from_raw_parts_mut(start, self.len) });
        unsafe { GlobalUnlock(self.memory) };
        Ok(done)
    }

    /// Keeps the bytes and adds zeros. Windows may move it, and needs room for both sizes then. When it cannot, the
    /// block stays as it was.
    fn grow(&mut self, len: usize) -> Result<(), NoMemory> {
        let memory = unsafe { GlobalReAlloc(self.memory, len, GMEM_MOVEABLE | GMEM_ZEROINIT) };
        if memory.is_null() {
            return Err(NoMemory);
        }
        // The old handle may not be used again.
        self.memory = memory;
        self.len = len;
        Ok(())
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        unsafe { GlobalFree(self.memory) };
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

/// A clip as Windows programs expect it, ready for the clipboard. All of it, or an error when there is no memory
/// for one of the formats.
pub fn for_windows(clip: &Clip, plain: bool) -> Result<Vec<(u32, Block)>, NoMemory> {
    let mut formats = Vec::new();
    for (name, bytes) in &clip.formats {
        if !plain || !RICH.contains(&name.as_str()) {
            formats.extend(format_for_windows(name, bytes)?);
        }
    }
    Ok(formats)
}

/// How many units of UTF-16 the text has: one for each byte that starts a character, and one more for one of four bytes.
/// Every 127 bytes have at most 254, so a byte can count them, which is several times faster.
fn units(text: &str) -> usize {
    if text.is_ascii() {
        return text.len();
    }
    let of = |bytes: &[u8]| bytes.iter().map(|&byte| u8::from(byte & 0xC0 != 0x80) + u8::from(byte >= 0xF0)).sum::<u8>();
    text.as_bytes().chunks(127).map(|bytes| usize::from(of(bytes))).sum()
}

/// What String::from_utf8_lossy makes of the bytes, as UTF-16 and without making the string. See Block::of_text.
fn text_block(head: &[u8], bytes: &[u8], line: u8, zeros: usize) -> Result<Block, NoMemory> {
    // utf8_chunks alone would do, but it looks at each byte by itself. Nearly every text is whole, and this is far faster.
    match str::from_utf8(bytes) {
        Ok(text) => Block::of_text(head, std::iter::once((text, false)), line, zeros),
        Err(_) => Block::of_text(head, bytes.utf8_chunks().map(|part| (part.valid(), !part.invalid().is_empty())), line, zeros),
    }
}

fn format_for_windows(name: &str, bytes: &[u8]) -> Result<Vec<(u32, Block)>, NoMemory> {
    Ok(match name {
        TEXT => vec![(CF_UNICODETEXT as u32, text_block(&[], bytes, b'\n', 1)?)],
        FILES => {
            // The head, then each path with a zero after it, then one more zero.
            let head = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, fWide: 1, ..Default::default() };
            vec![(CF_HDROP as u32, text_block(&unsafe { bytes_of(&head) }, bytes, 0, 2)?)]
        }
        PNG => {
            let mut formats = vec![(named("PNG"), Block::of(bytes)?)];
            // Many programs still read only the old bitmap.
            formats.extend(bitmap(bytes)?.map(|dib| (CF_DIB as u32, dib)));
            formats
        }
        rich => vec![(named(rich), Block::of(bytes)?)],
    })
}

/// Safe only for a struct without padding, as the Windows ones here are.
unsafe fn bytes_of<T>(head: &T) -> Vec<u8> {
    unsafe { std::slice::from_raw_parts(std::ptr::from_ref(head).cast(), size_of::<T>()) }.to_vec()
}

/// A PNG as the bytes of CF_DIB: a header, then blue, green, red, alpha with the bottom row first. None when the
/// decoder refuses it.
///
/// All of it happens in one block, as a 4K screen is 33 MB already. The decoder first writes its own order behind
/// the head: red, green, blue, alpha, or only gray and alpha with the top row first. Gray needs twice the room, but
/// the block grows only after a good decode. A broken picture may claim any size.
fn bitmap(png: &[u8]) -> Result<Option<Block>, NoMemory> {
    const HEAD: usize = size_of::<BITMAPINFOHEADER>();
    let Some(mut reader) = decoder(png) else { return Ok(None) };
    let Some(decoded) = reader.output_buffer_size() else { return Ok(None) };
    let mut block = Block::new(HEAD + decoded)?;
    let Some(frame) = block.with(|bytes| reader.next_frame(&mut bytes[HEAD..]).ok())? else { return Ok(None) };
    // decoder() checked the size, and the png crate refuses a first frame of another one. So the rows fill the block.
    let gray = match frame.color_type {
        png::ColorType::Rgba => false,
        png::ColorType::GrayscaleAlpha => true,
        _ => return Ok(None),
    };
    if gray {
        block.grow(HEAD + decoded * 2)?;
    }
    block.with(|bytes| {
        let (head, pixels) = bytes.split_at_mut(HEAD);
        head.copy_from_slice(&unsafe { bytes_of(&header((frame.width, frame.height), false)) });
        if gray {
            // From the end, or a pixel would cover the next ones before they are read.
            for at in (0..pixels.len() / 4).rev() {
                let [value, alpha] = [pixels[at * 2], pixels[at * 2 + 1]];
                pixels[at * 4..at * 4 + 4].copy_from_slice(&[value, value, value, alpha]);
            }
        } else {
            pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.swap(0, 2));
        }
        let mut rows = pixels.chunks_exact_mut(frame.width as usize * 4);
        while let (Some(top), Some(bottom)) = (rows.next(), rows.next_back()) {
            top.swap_with_slice(bottom);
        }
    })?;
    Ok(Some(block))
}

#[cfg(test)]
mod tests {
    use super::*;
    use png::{BitDepth, ColorType};

    fn bytes(mut block: Block) -> Vec<u8> {
        if block.len == 0 { Vec::new() } else { block.with(|bytes| bytes.to_vec()).unwrap() }
    }

    fn png(size: (u32, u32), color: ColorType, depth: BitDepth, (palette, trns): (&[u8], &[u8]), rows: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, size.0, size.1);
        encoder.set_color(color);
        encoder.set_depth(depth);
        if !palette.is_empty() {
            encoder.set_palette(palette.to_vec());
        }
        if !trns.is_empty() {
            encoder.set_trns(trns.to_vec());
        }
        encoder.write_header().unwrap().write_image_data(rows).unwrap();
        out
    }

    /// CF_DIB written out by hand. The pixels are red, green, blue, alpha with the top row first.
    fn dib(size: (u32, u32), pixels: &[[u8; 4]]) -> Vec<u8> {
        let mut out = [40, size.0, size.1].map(u32::to_le_bytes).concat();
        out.extend([1, 0, 32, 0]);
        out.extend([0; 24]);
        for row in pixels.chunks(size.0 as usize).rev() {
            out.extend(row.iter().flat_map(|&[red, green, blue, alpha]| [blue, green, red, alpha]));
        }
        out
    }

    fn gray(value: u8) -> [u8; 4] {
        [value, value, value, 255]
    }

    /// 3 x 3 pixels in gray, 10 to 90, in the seven passes of an interlaced PNG. The png crate cannot write one.
    const INTERLACED: [u8; 83] = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 3,
        0, 0, 0, 3, 8, 0, 0, 0, 1, 4, 68, 218, 245, 0, 0, 0, 26, 73, 68, 65,
        84, 120, 1, 1, 15, 0, 240, 255, 0, 10, 0, 30, 0, 70, 90, 0, 20, 0, 80, 0,
        40, 50, 60, 11, 29, 1, 195, 211, 19, 60, 41, 0, 0, 0, 0, 73, 69, 78, 68, 174,
        66, 96, 130,
    ];

    #[test]
    fn a_picture_becomes_a_bitmap_of_every_byte() {
        let none: (&[u8], &[u8]) = (&[], &[]);
        let nine: Vec<u8> = (1..=9).map(|at| at * 10).collect();
        let grays: Vec<_> = nine.iter().map(|&value| gray(value)).collect();
        let cases = [
            ("one pixel", (1, 1), png((1, 1), ColorType::Rgba, BitDepth::Eight, none, &[1, 2, 3, 4]), vec![[1, 2, 3, 4]]),
            (
                "colour, odd rows", (1, 3), png((1, 3), ColorType::Rgb, BitDepth::Eight, none, &nine),
                vec![[10, 20, 30, 255], [40, 50, 60, 255], [70, 80, 90, 255]],
            ),
            (
                "colour with alpha, even rows", (2, 2),
                png((2, 2), ColorType::Rgba, BitDepth::Eight, none, &(1..=16).collect::<Vec<u8>>()),
                vec![[1, 2, 3, 4], [5, 6, 7, 8], [9, 10, 11, 12], [13, 14, 15, 16]],
            ),
            (
                "colour, 16 bits", (1, 1), png((1, 1), ColorType::Rgb, BitDepth::Sixteen, none, &[1, 99, 2, 99, 3, 99]),
                vec![[1, 2, 3, 255]],
            ),
            (
                "colour, one of them clear", (2, 1),
                png((2, 1), ColorType::Rgb, BitDepth::Eight, (&[], &[0, 4, 0, 5, 0, 6]), &[1, 2, 3, 4, 5, 6]),
                vec![[1, 2, 3, 255], [4, 5, 6, 0]],
            ),
            (
                "palette with alpha", (3, 1),
                png((3, 1), ColorType::Indexed, BitDepth::Two, (&[1, 2, 3, 4, 5, 6], &[7]), &[0b0100_0100]),
                vec![[4, 5, 6, 255], [1, 2, 3, 7], [4, 5, 6, 255]],
            ),
            ("gray, odd rows", (3, 3), png((3, 3), ColorType::Grayscale, BitDepth::Eight, none, &nine), grays.clone()),
            ("gray, interlaced", (3, 3), INTERLACED.to_vec(), grays),
            (
                "gray with alpha, even rows", (1, 2),
                png((1, 2), ColorType::GrayscaleAlpha, BitDepth::Eight, none, &[1, 2, 3, 4]),
                vec![[1, 1, 1, 2], [3, 3, 3, 4]],
            ),
            (
                "gray, 16 bits with alpha", (1, 1),
                png((1, 1), ColorType::GrayscaleAlpha, BitDepth::Sixteen, none, &[1, 99, 2, 99]), vec![[1, 1, 1, 2]],
            ),
            (
                "black and white", (9, 1),
                png((9, 1), ColorType::Grayscale, BitDepth::One, none, &[0b1010_0000, 0b1000_0000]),
                [255, 0, 255, 0, 0, 0, 0, 0, 255].map(gray).to_vec(),
            ),
            (
                "gray, one of them clear", (2, 1),
                png((2, 1), ColorType::Grayscale, BitDepth::Eight, (&[], &[0, 20]), &[10, 20]),
                vec![gray(10), [20, 20, 20, 0]],
            ),
        ];
        for (what, size, png, pixels) in cases {
            assert_eq!(bytes(bitmap(&png).unwrap().expect(what)), dib(size, &pixels), "{what}");
        }
    }

    /// A broken picture is no lack of memory: it goes on the clipboard as it is, without a bitmap.
    #[test]
    fn a_picture_that_is_cut_has_no_bitmap_or_the_whole_one() {
        let whole = png((2, 2), ColorType::Grayscale, BitDepth::Eight, (&[], &[]), &[1, 2, 3, 4]);
        let right = bytes(bitmap(&whole).unwrap().unwrap());
        let data = whole.windows(4).position(|name| name == b"IDAT").unwrap();
        for end in 0..whole.len() {
            let found = bitmap(&whole[..end]).unwrap().map(bytes);
            assert!(found.is_none() || end > data + 4 && found.as_ref() == Some(&right), "cut at {end}: {found:?}");
        }
        let clip = picture((2, 2), whole[..data].to_vec());
        let mut formats = for_windows(&clip, false).unwrap();
        let (format, block) = formats.pop().unwrap();
        assert_eq!((formats.len(), format, bytes(block)), (0, named("PNG"), whole[..data].to_vec()));
    }

    /// Windows itself refuses each of these.
    #[test]
    fn a_block_that_windows_refuses_is_an_error() {
        // More than any process can address.
        const TOO_MUCH: usize = isize::MAX as usize;
        assert!(Block::new(TOO_MUCH).is_err());
        let mut block = Block::of(&[1, 2, 3]).unwrap();
        assert!(block.grow(TOO_MUCH).is_err());
        assert_eq!(block.with(|bytes| bytes.to_vec()).unwrap(), [1, 2, 3]);
        block.grow(5).unwrap();
        // The low byte counts the locks.
        assert_eq!(unsafe { GlobalFlags(block.memory) } & 0xFF, 0);
        assert_eq!(bytes(block), [1, 2, 3, 0, 0]);
        assert!(Block::new(0).unwrap().with(|_| ()).is_err(), "an empty block cannot be locked");
    }

    #[test]
    fn text_and_files_keep_their_formats() {
        let clip = |formats: &[(&str, &[u8])]| Clip {
            kind: Kind::Text,
            size: (0, 0),
            text: String::new(),
            formats: formats.iter().map(|&(name, bytes)| (name.to_owned(), bytes.to_vec())).collect(),
        };
        let ready = |clip: &Clip, plain| -> Vec<(u32, Vec<u8>)> {
            for_windows(clip, plain).unwrap().into_iter().map(|(format, block)| (format, bytes(block))).collect()
        };
        let text = (CF_UNICODETEXT as u32, vec![b'a', 0, 0xE9, 0, 0, 0]);
        let rich = clip(&[(TEXT, "a\u{e9}".as_bytes()), (RICH[0], b"<b>"), (RICH[1], b"")]);
        assert_eq!(ready(&rich, false), [text.clone(), (named(RICH[0]), b"<b>".to_vec()), (named(RICH[1]), Vec::new())]);
        assert_eq!(ready(&rich, true), [text]);

        // Where the names start, no place, not from the edge of a window, UTF-16. Then the names.
        let mut files = [20u32, 0, 0, 0, 1].map(u32::to_le_bytes).concat();
        files.extend([b'a', 0, 0, 0, b'b', 0, 0, 0, 0, 0]);
        assert_eq!(ready(&clip(&[(FILES, b"a\nb")]), false), [(CF_HDROP as u32, files)]);
    }

    /// One format, without the 20 bytes before a list of files.
    fn encoded(name: &str, text: &[u8]) -> Vec<u8> {
        let (format, block) = format_for_windows(name, text).unwrap().pop().unwrap();
        let all = bytes(block);
        if name == TEXT {
            assert_eq!(format, CF_UNICODETEXT as u32);
            return all;
        }
        assert_eq!((format, &all[..20]), (CF_HDROP as u32, &[20u32, 0, 0, 0, 1].map(u32::to_le_bytes).concat()[..]));
        all[20..].to_vec()
    }

    #[test]
    fn text_and_files_have_these_units() {
        let cases: [(&[u8], &[u16]); 13] = [
            (b"", &[]),
            (b"a\r\nb\r\n", &[0x61, 13, 10, 0x62, 13, 10]),
            (b"\n\na\n", &[10, 10, 0x61, 10]),
            (b"\0a\0\0", &[0, 0x61, 0, 0]),
            ("\u{feff}\u{e9}\u{4e2d}".as_bytes(), &[0xFEFF, 0xE9, 0x4E2D]),
            // A line end is looked for in units: these two have its byte in one half.
            ("\u{10a}\u{a0a}".as_bytes(), &[0x10A, 0xA0A]),
            ("\u{ffff}\u{10000}\u{10ffff}".as_bytes(), &[0xFFFF, 0xD800, 0xDC00, 0xDBFF, 0xDFFF]),
            ("C:\\\u{1f600} \u{df}.txt\nD:\\b".as_bytes(), &[
                0x43, 0x3A, 0x5C, 0xD83D, 0xDE00, 0x20, 0xDF, 0x2E, 0x74, 0x78, 0x74, 10, 0x44, 0x3A, 0x5C, 0x62,
            ]),
            // No UTF-8: a character that is cut, at the end and before others, a surrogate, and one made too long.
            (b"a\xf0\x9f\x98", &[0x61, 0xFFFD]),
            (b"\xf0\x9f\x98\n\xe4\xb8b", &[0xFFFD, 10, 0xFFFD, 0x62]),
            (b"\xed\xa0\x80", &[0xFFFD; 3]),
            (b"\xc0\xaf", &[0xFFFD; 2]),
            (b"\xff\xff\n", &[0xFFFD, 0xFFFD, 10]),
        ];
        for (text, units) in cases {
            let right = |end: &[u16], line| -> Vec<u8> {
                units.iter().map(|&unit| if unit == 10 { line } else { unit }).chain(end.iter().copied()).flat_map(u16::to_le_bytes).collect()
            };
            assert_eq!(encoded(TEXT, text), right(&[0], 10), "{text:?}");
            assert_eq!(encoded(FILES, text), right(&[0, 0], 0), "{text:?}");
        }
    }

    /// Every four of these bytes, against the string that the standard library makes. They have one of each kind that
    /// UTF-8 tells apart, so every way to break a character is in there.
    #[test]
    fn broken_text_is_read_as_the_standard_library_does() {
        const BYTES: [u8; 16] = [10, 0x61, 0x80, 0x8F, 0x90, 0x9F, 0xA0, 0xBF, 0xC2, 0xE0, 0xE1, 0xED, 0xF0, 0xF1, 0xF4, 0xFF];
        for number in 0..1usize << 16 {
            let text = [12, 8, 4, 0].map(|shift| BYTES[number >> shift & 15]);
            let string = String::from_utf8_lossy(&text);
            let right = |text: &str| text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
            assert_eq!(encoded(TEXT, &text), right(&string), "{text:?}");
            assert_eq!(encoded(FILES, &text), right(&(string.replace('\n', "\0") + "\0")), "{text:?}");
        }
    }

    /// Longer texts, made the old way: a string, then its units. Each kind comes with ASCII before and between, so it
    /// starts at any byte of what a processor reads at once.
    #[test]
    fn long_text_is_what_the_old_way_made() {
        let kinds: [&[u8]; 7] = [
            b"a\nb\r\n",
            "\u{e9}\n".as_bytes(),
            "\u{4e2d}\u{a0a}".as_bytes(),
            "\u{1f600}\u{10ffff}\n".as_bytes(),
            b"\xff\n",
            b"\xf0\x9f\x98 \xed\xa0\x80",
            "\u{4e2d}\u{1f600}\u{e9}a\n".as_bytes(),
        ];
        for kind in kinds {
            for before in 0..=65 {
                for (between, count) in [(0, 1), (0, 200), (15, 20), (40, 9), (300, 2)] {
                    let mut text = b"line\n".repeat(13)[..before].to_vec();
                    for _ in 0..count {
                        text.extend(kind);
                        text.resize(text.len() + between, b'x');
                    }
                    // Also cut in the middle of the last character.
                    for text in [&text[..], &text[..text.len() - 1]] {
                        let string = String::from_utf8_lossy(text);
                        let old = |text: &str| text16(text).into_iter().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
                        assert!(encoded(TEXT, text) == old(&string), "{before} {between} {count} {kind:?}");
                        assert!(encoded(FILES, text) == old(&(string.replace('\n', "\0") + "\0")), "{before} {between} {count} {kind:?}");
                    }
                }
            }
        }
    }
}
