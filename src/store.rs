//! The history, kept by the Blood core in core/. core/src/store.blood describes the files and
//! core/src/clip.blood the bytes of a clip.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::files::{Files, Revision, Secret};

/// Bumped on every in-process store creation or mutation so a running picker can tell in one
/// atomic load whether its last delivered list is already up to date with this process.
static STORE_GENERATION: AtomicU64 = AtomicU64::new(1);

unsafe extern "C" {
    // `files` is a pointer to a Files, which the core passes on to the functions in files.rs.
    fn clept_open(files: u64) -> i64;
    fn clept_save(files: u64, clip: *mut u8, clip_len: usize, time: u64, items: u64, bytes: u64, age_ms: u64) -> i64;
    fn clept_promote(files: u64, hash: u64, time: u64, items: u64, bytes: u64, age_ms: u64) -> i64;
    fn clept_repair(files: u64, index: *const u8, len: usize, out: u64) -> i64;
    fn clept_read(files: u64, hash: u64, out: u64) -> i64;
    fn clept_read_at(files: u64, time: u64, pinned: u32, out: u64) -> i64;
    fn clept_image(bytes: *const u8, len: usize, hash: u64, bounds: *mut u64, count: usize) -> i64;
    fn clept_change(files: u64, hashes: *const u64, count: usize, what: u32) -> i64;
    fn clept_clear(files: u64) -> i64;
    fn clept_rows(index: *const u8, index_len: usize, offsets: *mut u32, count: usize) -> i64;
    fn clept_search(
        index: *const u8, index_len: usize, query: *const u8, query_len: usize,
        out: *mut u32, out_len: usize, starts: *mut u16, starts_len: usize, known: u64,
    ) -> i64;
    /// Why the last call on this thread stopped, or 0. A stopped call answers 0 too.
    fn blood_last_trap_code() -> i32;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// A file could not be read or written.
    Io,
    /// The clip's bytes do not add up.
    BadClip,
    /// The clip is no longer there.
    Missing,
    /// A bug in the core stopped the call.
    Trap(i32),
}

fn check(answer: i64) -> Result<usize, Error> {
    match answer {
        0 => match unsafe { blood_last_trap_code() } {
            0 => Ok(0),
            code => Err(Error::Trap(code)),
        },
        -2 => Err(Error::BadClip),
        -3 => Err(Error::Missing),
        n if n > 0 => Ok(n as usize),
        _ => Err(Error::Io),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text = 1,
    Image = 2,
    Files = 3,
}

// How formats are named in a clip. The first three say what it is and come first.
pub const TEXT: &str = "text";
pub const PNG: &str = "png";
/// One full path per line.
pub const FILES: &str = "files";

const NEWLINE: &str = if cfg!(windows) { "\r\n" } else { "\n" };

/// A copy as it came from the clipboard. The first format says which clip it is: copying the
/// same first format again moves the clip to the top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    pub kind: Kind,
    /// Pixels, for an image. For files, how many there are, and 0.
    pub size: (u32, u32),
    /// What to show and search. The core keeps the first 2 KB.
    pub text: String,
    pub formats: Vec<(String, Vec<u8>)>,
}

impl Clip {
    /// Text past this is neither shown in the list nor searched.
    pub const TEXT_MAX: usize = 4096;

    /// Makes one clip of neighbours that can be pasted as one: texts, a line each and without their
    /// formatting, and lists of files. Pictures stay on their own.
    pub fn joined(clips: Vec<Clip>) -> Vec<Clip> {
        let mut out: Vec<Clip> = Vec::new();
        for clip in clips {
            let between = match clip.kind {
                Kind::Text => NEWLINE,
                Kind::Files => "\n",
                Kind::Image => "",
            };
            match out.last_mut() {
                Some(last)
                    if last.kind == clip.kind
                        && clip.kind != Kind::Image
                        && !last.formats.is_empty()
                        && !clip.formats.is_empty() =>
                {
                    last.formats.truncate(1);
                    last.formats[0].1.extend(between.as_bytes());
                    last.formats[0].1.extend(&clip.formats[0].1);
                    if clip.kind == Kind::Files {
                        last.size.0 = last.size.0.saturating_add(clip.size.0);
                    }
                    if !clip.text.is_empty() {
                        if !last.text.is_empty() {
                            last.text.push_str(between);
                        }
                        last.text.push_str(&clip.text);
                    }
                }
                _ => out.push(clip),
            }
        }
        out
    }

    fn into_bytes(self) -> Option<Vec<u8>> {
        let format_count = u16::try_from(self.formats.len()).ok()?;
        let text = &self.text[..self.text.floor_char_boundary(Self::TEXT_MAX)];
        // Build only the part before the largest payload separately, then prepend it
        // to that buffer. Screenshots usually need just a few extra bytes.
        let mut total = 20 + text.len();
        let mut prefix = total;
        let (mut largest, mut longest) = (0, 0);
        for (i, (name, data)) in self.formats.iter().enumerate() {
            total += 10 + name.len();
            if i == 0 || data.len() > longest {
                (largest, longest, prefix) = (i, data.len(), total);
            }
            total += data.len();
        }
        let mut out = Vec::with_capacity(prefix);
        out.extend(b"CLP1");
        out.extend([self.kind as u8, 0]);
        out.extend(format_count.to_le_bytes());
        out.extend(self.size.0.to_le_bytes());
        out.extend(self.size.1.to_le_bytes());
        out.extend((text.len() as u32).to_le_bytes());
        out.extend(text.as_bytes());
        for (i, (name, mut data)) in self.formats.into_iter().enumerate() {
            let name_len = u16::try_from(name.len()).ok()?;
            out.extend(name_len.to_le_bytes());
            out.extend((data.len() as u64).to_le_bytes());
            out.extend(name.as_bytes());
            if i == largest {
                data.reserve_exact(total - longest);
                data.splice(..0, out);
                out = data;
            } else {
                out.extend_from_slice(&data);
            }
        }
        Some(out)
    }

    /// The core checked these bytes when it saved them. A file damaged since then is `None`.
    fn from_bytes(mut bytes: Vec<u8>) -> Option<Clip> {
        let mut rest = bytes.as_slice();
        let head = rest.split_off(..20)?;
        if &head[0..4] != b"CLP1" {
            return None;
        }
        let kind = kind_of(head[4])?;
        let count = u16::from_le_bytes([head[6], head[7]]);
        let text = rest.split_off(..u32_at(head, 16) as usize)?;
        let size = (u32_at(head, 8), u32_at(head, 12));
        let mut parts = Vec::new();
        for _ in 0..count {
            let lens = rest.split_off(..10)?;
            let name = rest.split_off(..u16::from_le_bytes([lens[0], lens[1]]) as usize)?;
            let start = bytes.len() - rest.len();
            let payload = rest.split_off(..usize::try_from(u64_at(lens, 2)).ok()?)?;
            parts.push((String::from_utf8_lossy(name).into_owned(), start..start + payload.len()));
        }
        if !rest.is_empty() { return None }

        // A clip has at least one format. Keep the largest in the file buffer so a paste
        // does not need a second allocation the size of a screenshot.
        let largest = parts.iter().enumerate().max_by_key(|(_, (_, range))| range.len())?.0;
        let text = String::from_utf8_lossy(text).into_owned();
        let keep = std::mem::take(&mut parts[largest].1);
        let mut formats: Vec<_> = parts.into_iter().map(|(name, range)| (name, bytes[range].to_vec())).collect();
        bytes.truncate(keep.end);
        bytes.drain(..keep.start);
        bytes.shrink_to_fit();
        formats[largest].1 = bytes;
        Some(Clip { kind, size, text, formats })
    }
}

fn kind_of(byte: u8) -> Option<Kind> {
    [Kind::Text, Kind::Image, Kind::Files].into_iter().find(|k| *k as u8 == byte)
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub items: u64,
    pub bytes: u64,
    pub age_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Remove = 0,
    Pin = 1,
    Unpin = 2,
}

/// The list as the core wrote it, and four bytes per row to find it again without parsing it.
/// The default is an empty list.
#[derive(Default)]
pub struct Index {
    bytes: Vec<u8>,
    offsets: Vec<u32>,
    query: String,
    filtered: Vec<u32>,
    /// Where the final word first matched in each filtered row, in bytes.
    starts: Vec<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row<'a> {
    pub time: u64,
    pub hash: u64,
    /// Bytes on disk.
    pub bytes: u64,
    pub kind: Kind,
    pub pinned: bool,
    pub size: (u32, u32),
    /// The first characters, on one line.
    pub preview: &'a str,
}

const ROW: usize = 40;

impl Index {
    /// What Store::list answered, here or in another process.
    pub fn from_bytes(bytes: Vec<u8>) -> Index {
        const INDEX_HEAD: usize = 16;
        if bytes.len() < INDEX_HEAD || bytes.len() > u32::MAX as usize {
            return Index::default();
        }
        let count = u32_at(&bytes, 4) as usize;
        if count == 0 || count > (bytes.len() - INDEX_HEAD) / ROW {
            return Index::default();
        }
        let mut offsets = vec![0; count];
        let checked = unsafe { clept_rows(bytes.as_ptr(), bytes.len(), offsets.as_mut_ptr(), count) };
        if checked == count as i64 { Index { bytes, offsets, ..Index::default() } } else { Index::default() }
    }

    /// Where the rows that hold every word of the query start, newest first. All of them when
    /// the query is empty.
    pub fn search(&self, query: &str) -> Vec<u32> {
        let mut found = self.offsets.clone();
        Self::filter_rows(&self.bytes, query, &mut found, &mut Vec::new(), 0);
        found
    }

    fn filter_rows(bytes: &[u8], query: &str, found: &mut Vec<u32>, starts: &mut Vec<u16>, known: usize) {
        if query.is_empty() || found.is_empty() {
            return;
        }
        starts.resize(found.len(), 0);
        let count = unsafe {
            clept_search(
                bytes.as_ptr(), bytes.len(), query.as_ptr(), query.len(),
                found.as_mut_ptr(), found.len(), starts.as_mut_ptr(), starts.len(), known as u64,
            )
        };
        found.truncate(count.max(0) as usize);
    }

    /// Appending to an ASCII query can only exclude rows. For other edits start
    /// from the whole list, since lowercasing can depend on the following letter.
    /// Returns whether the ordered set of matches may have changed.
    pub fn filter(&mut self, query: &str) -> bool {
        let before = self.matches().len();
        let narrows = self.query.is_ascii() && query.starts_with(&self.query);
        if !query.is_empty() {
            let mut terms = query;
            let mut known = 0;
            if self.query.is_empty() || !narrows {
                self.filtered.clone_from(&self.offsets);
                self.starts.clear();
            } else if self.query.ends_with(' ') || query[self.query.len()..].starts_with(' ') {
                terms = query[self.query.len()..].trim_start_matches(' ');
                self.starts.clear();
            } else {
                let start = self.query.rfind(' ').map_or(0, |space| space + 1);
                terms = &query[start..];
                // Removing a row discards the positions, even if the query stays the same.
                if !self.starts.is_empty() {
                    known = self.query.len() - start;
                }
            }
            Self::filter_rows(&self.bytes, terms, &mut self.filtered, &mut self.starts, known);
        } else {
            self.filtered.clear();
        }
        query.clone_into(&mut self.query);
        !narrows || self.matches().len() != before
    }

    pub fn matches(&self) -> &[u32] {
        if self.query.is_empty() { &self.offsets } else { &self.filtered }
    }

    /// Keep a deletion visible even if the user edits the search before the new list arrives.
    pub fn retain(&mut self, keep: impl Fn(u64) -> bool) {
        let keep_row = |&at: &u32| keep(u64_at(&self.bytes, at as usize + 8));
        self.offsets.retain(keep_row);
        self.filtered.retain(keep_row);
        self.starts.clear();
    }

    pub fn kind(&self, at: u32) -> Kind {
        kind_of(self.bytes[at as usize + 24]).unwrap_or(Kind::Text)
    }

    pub fn hash(&self, at: u32) -> u64 {
        u64_at(&self.bytes, at as usize + 8)
    }

    pub fn time(&self, at: u32) -> u64 {
        u64_at(&self.bytes, at as usize)
    }

    pub fn row(&self, at: u32) -> Row<'_> {
        let row = &self.bytes[at as usize..];
        let preview = u16::from_le_bytes([row[26], row[27]]) as usize;
        Row {
            time: self.time(at),
            hash: self.hash(at),
            bytes: u64_at(row, 16),
            kind: self.kind(at),
            pinned: row[25] == 1,
            size: (u32_at(row, 28), u32_at(row, 32)),
            preview: std::str::from_utf8(&row[ROW..ROW + preview]).unwrap_or(""),
        }
    }
}

/// The clips, in a folder or in memory. Any number of threads and processes may use the same folder.
pub struct Store {
    files: Mutex<Files>,
    /// What startup found, before the clipboard thread can save a new copy.
    pub(crate) opened_with_clips: bool,
}

/// One per window. A replacement window always gets a complete list.
#[derive(Default)]
pub struct ListCursor {
    revision: Option<Revision>,
    generation: u64,
}

impl ListCursor {
    pub(crate) const fn new() -> Self {
        Self { revision: None, generation: 0 }
    }

    /// True when this cursor has already synced with `store` and no in-process mutation has
    /// occurred since. Callers may still run `refresh` afterward to observe external disk edits.
    pub fn matches_generation(&self, _store: &Store) -> bool {
        self.revision.is_some() && self.generation == STORE_GENERATION.load(Ordering::Acquire)
    }

    /// None means the previous list still applies. Take the stamp and read the index under
    /// the same lock so that a concurrent save cannot make a newer list look delivered.
    pub fn refresh(&mut self, store: &Store) -> Result<Option<Vec<u8>>, Error> {
        let previous = self.revision.take();
        self.generation = 0;
        store.locked(|files| {
            let generation = STORE_GENERATION.load(Ordering::Acquire);
            if previous.is_some() && files.revision() == previous {
                self.revision = previous;
                self.generation = generation;
                return Ok(None);
            }
            let list = list(files)?;
            // A read may have repaired a damaged index.
            self.revision = files.revision();
            self.generation = STORE_GENERATION.load(Ordering::Acquire);
            Ok(Some(list))
        })
    }
}

impl Store {
    /// Makes the folder if needed and repairs what a crash left behind.
    pub fn open(dir: &Path, secret: &Secret) -> Result<Store, Error> {
        Store::with(Files::folder(dir, secret).map_err(|_| Error::Io)?)
    }

    /// Starts empty and is gone when it is dropped.
    pub fn memory() -> Store {
        Store::with(Files::memory()).expect("files in memory do not fail")
    }

    fn with(files: Files) -> Result<Store, Error> {
        let mut store = Store { files: Mutex::new(files), opened_with_clips: false };
        store.opened_with_clips = store.call(|files| check(unsafe { clept_open(files) }))? != 0;
        STORE_GENERATION.fetch_add(1, Ordering::AcqRel);
        Ok(store)
    }

    /// One call at a time, here and in other processes.
    fn locked<T>(&self, call: impl FnOnce(&mut Files) -> Result<T, Error>) -> Result<T, Error> {
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        let _held = files.hold().map_err(|_| Error::Io)?;
        call(&mut files)
    }

    fn call<T>(&self, call: impl FnOnce(u64) -> Result<T, Error>) -> Result<T, Error> {
        self.locked(|files| call(&raw mut *files as u64))
    }

    fn mutate(&self, call: impl FnOnce(u64) -> Result<usize, Error>) -> Result<(), Error> {
        self.locked(|files| {
            let result = call(&raw mut *files as u64);
            STORE_GENERATION.fetch_add(1, Ordering::AcqRel);
            result.map(drop)
        })
    }

    pub fn save(&self, clip: Clip, time: u64, limits: Limits) -> Result<(), Error> {
        let mut bytes = clip.into_bytes().ok_or(Error::BadClip)?;
        self.mutate(|files| check(unsafe {
            clept_save(files, bytes.as_mut_ptr(), bytes.len(), time, limits.items, limits.bytes, limits.age_ms)
        }))
    }

    /// Move a pasted item to the front without reading or rewriting its contents.
    pub fn promote(&self, hash: u64, time: u64, limits: Limits) -> Result<(), Error> {
        self.mutate(|files| check(unsafe { clept_promote(files, hash, time, limits.items, limits.bytes, limits.age_ms) }))
    }

    /// The bytes of an Index.
    pub fn list(&self) -> Result<Vec<u8>, Error> {
        self.locked(list)
    }

    pub fn read(&self, hash: u64) -> Result<Clip, Error> {
        let bytes = self.call(|files| filled(|out| unsafe { clept_read(files, hash, out) }))?;
        Clip::from_bytes(bytes).ok_or(Error::BadClip)
    }

    /// Borrow the PNG from the decrypted clip so decoding needs no second copy or folder lock.
    pub fn with_image<T>(&self, hash: u64, time: u64, pinned: bool, decode: impl FnOnce(&[u8]) -> T) -> Result<T, Error> {
        let bytes = self.call(|files| filled(|out| unsafe { clept_read_at(files, time, pinned.into(), out) }))?;
        let mut bounds = [0; 2];
        check(unsafe { clept_image(bytes.as_ptr(), bytes.len(), hash, bounds.as_mut_ptr(), bounds.len()) })?;
        Ok(decode(&bytes[bounds[0] as usize..bounds[1] as usize]))
    }

    /// Applies all selected changes before reporting a missing or inaccessible clip.
    pub fn change(&self, hashes: &[u64], what: Change) -> Result<(), Error> {
        self.mutate(|files| check(unsafe { clept_change(files, hashes.as_ptr(), hashes.len(), what as u32) }))
    }

    /// Removes everything that is not pinned.
    pub fn clear(&self) -> Result<(), Error> {
        self.mutate(|files| check(unsafe { clept_clear(files) }))
    }
}

fn list(files: &mut Files) -> Result<Vec<u8>, Error> {
    let index = files.load("index").unwrap_or_default();
    let repaired = filled(|out| unsafe { clept_repair(&raw mut *files as u64, index.as_ptr(), index.len(), out) })?;
    // Even an empty history has a header, so no reply means the index was intact.
    Ok(if repaired.is_empty() { index } else { repaired })
}

fn filled(call: impl FnOnce(u64) -> i64) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    check(call(&raw mut out as u64))?;
    Ok(out)
}

/// Blood returns this pointer to the vector in filled() while the bytes are still live.
#[unsafe(no_mangle)]
unsafe extern "C" fn clept_answer(out: &mut Vec<u8>, bytes: *const u8, len: usize) {
    if len != 0 {
        out.extend_from_slice(unsafe { std::slice::from_raw_parts(bytes, len) });
    }
}
