//! The history, kept by the Blood core in core/. core/src/store.blood describes the files and
//! core/src/clip.blood the bytes of a clip.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::files::{Files, Revision, Secret};
use crate::search::{KindFilter, parse_query};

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
    fn clept_clear_since(files: u64, since_ms: u64) -> i64;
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
    pins_on_top: bool,
    kind: KindFilter,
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

const INDEX_MAGIC: &[u8; 4] = b"CLX3";
const ROW: usize = 40;
const INDEX_HEAD: usize = 16;
const PINNED_AT: usize = 25;

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn raw_row_count(bytes: &[u8]) -> Option<usize> {
    (bytes.len() >= INDEX_HEAD && &bytes[0..4] == INDEX_MAGIC).then(|| u32_at(bytes, 4) as usize)
}

fn raw_row_end(bytes: &[u8], at: usize) -> Option<usize> {
    if bytes.len().saturating_sub(at) < ROW {
        return None;
    }
    let end = at + ROW + usize::from(u16_at(bytes, at + 38));
    (end <= bytes.len()).then_some(end)
}

fn sort_rows(bytes: &[u8], rows: &mut [u32], pins_on_top: bool) -> bool {
    let key = |at: u32| (pins_on_top && bytes[at as usize + PINNED_AT] != 1, at);
    if rows.is_sorted_by_key(|&at| key(at)) {
        return false;
    }
    rows.sort_unstable_by_key(|&at| key(at));
    true
}

/// Standard XXH64 with seed, matching `std.hash.xxh64` in the Blood core.
fn xxh64(data: &[u8], seed: u64) -> u64 {
    const P1: u64 = 0x9E37_79B1_85EB_CA87;
    const P2: u64 = 0xC2B2_AE3D_27D4_EB4F;
    const P3: u64 = 0x1656_67B1_9E37_79F9;
    const P4: u64 = 0x85EB_CA77_C2B2_AE63;
    const P5: u64 = 0x27D4_EB2F_1656_67C5;
    let round = |acc: u64, lane: u64| acc.wrapping_add(lane.wrapping_mul(P2)).rotate_left(31).wrapping_mul(P1);
    let merge = |acc: u64, val: u64| (acc ^ round(0, val)).wrapping_mul(P1).wrapping_add(P4);

    let mut i = 0;
    let mut h = if data.len() >= 32 {
        let mut v1 = seed.wrapping_add(P1).wrapping_add(P2);
        let mut v2 = seed.wrapping_add(P2);
        let mut v3 = seed;
        let mut v4 = seed.wrapping_sub(P1);
        while i + 32 <= data.len() {
            v1 = round(v1, u64_at(data, i));
            v2 = round(v2, u64_at(data, i + 8));
            v3 = round(v3, u64_at(data, i + 16));
            v4 = round(v4, u64_at(data, i + 24));
            i += 32;
        }
        let h = v1
            .rotate_left(1)
            .wrapping_add(v2.rotate_left(7))
            .wrapping_add(v3.rotate_left(12))
            .wrapping_add(v4.rotate_left(18));
        merge(merge(merge(merge(h, v1), v2), v3), v4)
    } else {
        seed.wrapping_add(P5)
    };
    h = h.wrapping_add(data.len() as u64);
    while i + 8 <= data.len() {
        h = (h ^ round(0, u64_at(data, i))).rotate_left(27).wrapping_mul(P1).wrapping_add(P4);
        i += 8;
    }
    if i + 4 <= data.len() {
        h = (h ^ (u64::from(u32_at(data, i)).wrapping_mul(P1))).rotate_left(23).wrapping_mul(P2).wrapping_add(P3);
        i += 4;
    }
    while i < data.len() {
        h = (h ^ (u64::from(data[i]).wrapping_mul(P5))).rotate_left(11).wrapping_mul(P1);
        i += 1;
    }
    h ^= h >> 33;
    h = h.wrapping_mul(P2);
    h ^= h >> 29;
    h = h.wrapping_mul(P3);
    h ^ (h >> 32)
}

impl Index {
    /// Builds a valid `CLX3` index holding only the first `max_rows` visible rows of `full`, so a
    /// cold picker can paint its first page without waiting on a multi-megabyte pipe transfer or
    /// thousands of off-screen virtual row keys. Returns `None` when `full` already has at most
    /// `max_rows` rows or is malformed.
    pub fn prefix_bytes(full: &[u8], max_rows: usize, pins_on_top: bool) -> Option<Vec<u8>> {
        let total = raw_row_count(full)?;
        if max_rows == 0 || total <= max_rows {
            return None;
        }
        let mut out = if !pins_on_top {
            let mut at = INDEX_HEAD;
            for _ in 0..max_rows {
                at = raw_row_end(full, at)?;
            }
            full[..at].to_vec()
        } else {
            let mut pinned = Vec::new();
            let mut unpinned = Vec::new();
            let mut at = INDEX_HEAD;
            for _ in 0..total {
                let end = raw_row_end(full, at)?;
                if full[at + PINNED_AT] == 1 {
                    pinned.push((at, end));
                    if pinned.len() == max_rows {
                        break;
                    }
                } else if unpinned.len() < max_rows - pinned.len() {
                    unpinned.push((at, end));
                }
                at = end;
            }
            unpinned.truncate(max_rows - pinned.len());
            // Preserve chronological CLX3 row order so byte offsets remain monotonic under toggle.
            pinned.extend(unpinned);
            pinned.sort_unstable_by_key(|&(start, _)| start);
            let payload_len: usize = pinned.iter().map(|&(start, end)| end - start).sum();
            let mut out = Vec::with_capacity(INDEX_HEAD + payload_len);
            out.extend_from_slice(&full[..INDEX_HEAD]);
            for (start, end) in pinned {
                out.extend_from_slice(&full[start..end]);
            }
            out
        };
        let sum = xxh64(&out[INDEX_HEAD..], 0);
        out[4..8].copy_from_slice(&(max_rows as u32).to_le_bytes());
        out[8..16].copy_from_slice(&sum.to_le_bytes());
        Some(out)
    }

    /// Walks raw `CLX3` index bytes and returns `(hash, time, pinned)` for every image row that
    /// fits on the first page of a list window of `height` points, without parsing the full index.
    pub fn first_page_images(bytes: &[u8], height: f32, pins_on_top: bool) -> Vec<(u64, u64, bool)> {
        let mut images = Vec::new();
        let Some(count) = raw_row_count(bytes) else { return images };
        let mut room = height - 52.0;
        let mut unpinned_room = room;
        let mut unpinned = Vec::new();
        let mut at = INDEX_HEAD;
        for _ in 0..count {
            if room <= 0.0 {
                break;
            }
            let Some(end) = raw_row_end(bytes, at) else { break };
            let kind = kind_of(bytes[at + 24]).unwrap_or(Kind::Text);
            let row_h = if kind == Kind::Image { 64.0 } else { 34.0 };
            let pinned = bytes[at + PINNED_AT] == 1;
            let image = (kind == Kind::Image).then(|| (u64_at(bytes, at + 8), u64_at(bytes, at), pinned));
            if !pins_on_top || pinned {
                if let Some(img) = image {
                    images.push(img);
                }
                room -= row_h;
            } else if unpinned_room > 0.0 {
                unpinned.push((row_h, image));
                unpinned_room -= row_h;
            }
            at = end;
        }
        for (row_h, image) in unpinned {
            if room <= 0.0 {
                break;
            }
            if let Some(img) = image {
                images.push(img);
            }
            room -= row_h;
        }
        images
    }

    /// What Store::list answered, here or in another process.
    pub fn from_bytes(bytes: Vec<u8>) -> Index {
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
    /// the query is empty. Recognizes inline `type:` prefixes (`type:images`, `type:files`, `type:text`).
    pub fn search(&self, query: &str) -> Vec<u32> {
        self.search_with(KindFilter::All, query)
    }

    /// Same as `search`, scoped by `kind` unless `query` carries an inline `type:` prefix.
    pub fn search_with(&self, kind: KindFilter, query: &str) -> Vec<u32> {
        let parsed = parse_query(query);
        let effective_kind = parsed.kind.unwrap_or(kind);
        let mut found = Vec::new();
        Self::collect_for_kind(&self.bytes, &self.offsets, effective_kind, &mut found);
        Self::filter_rows(&self.bytes, &parsed.text, &mut found, &mut Vec::new(), 0);
        found
    }

    fn collect_for_kind(bytes: &[u8], offsets: &[u32], kind: KindFilter, out: &mut Vec<u32>) {
        out.clear();
        if kind == KindFilter::All {
            out.extend_from_slice(offsets);
        } else {
            out.extend(
                offsets.iter().copied().filter(|&at| kind.matches(kind_of(bytes[at as usize + 24]).unwrap_or(Kind::Text))),
            );
        }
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

    /// Appending to an ASCII query can only exclude rows. For other edits or kind changes,
    /// start from the kind-filtered list. Returns whether the ordered set of matches may have changed.
    pub fn filter(&mut self, query: &str) -> bool {
        self.filter_with(KindFilter::All, query)
    }

    /// Same as `filter`, scoped by `kind` unless `query` carries an inline `type:` prefix.
    pub fn filter_with(&mut self, kind: KindFilter, query: &str) -> bool {
        let parsed = parse_query(query);
        let effective_kind = parsed.kind.unwrap_or(kind);
        let text = parsed.text.as_ref();
        let before = self.matches().len();
        let same_kind = effective_kind == self.kind;
        let narrows = same_kind && self.query.is_ascii() && text.is_ascii() && text.starts_with(&self.query);
        if text.is_empty() {
            if effective_kind == KindFilter::All {
                self.filtered.clear();
            } else if !same_kind || !self.query.is_empty() {
                Self::collect_for_kind(&self.bytes, &self.offsets, effective_kind, &mut self.filtered);
            }
            self.starts.clear();
        } else {
            let mut terms = text;
            let mut known = 0;
            if !narrows {
                Self::collect_for_kind(&self.bytes, &self.offsets, effective_kind, &mut self.filtered);
                self.starts.clear();
            } else if self.query.is_empty() {
                if self.kind == KindFilter::All {
                    self.filtered.clone_from(&self.offsets);
                }
                self.starts.clear();
            } else if self.query.ends_with(' ') || text[self.query.len()..].starts_with(' ') {
                terms = text[self.query.len()..].trim_start_matches(' ');
                self.starts.clear();
            } else {
                let start = self.query.rfind(' ').map_or(0, |space| space + 1);
                terms = &text[start..];
                // Removing a row discards the positions, even if the query stays the same.
                if !self.starts.is_empty() {
                    known = self.query.len() - start;
                }
            }
            Self::filter_rows(&self.bytes, terms, &mut self.filtered, &mut self.starts, known);
        }
        self.kind = effective_kind;
        text.clone_into(&mut self.query);
        !narrows || self.matches().len() != before
    }

    /// Orders pinned rows ahead of unpinned rows (newest first within each group) when enabled, or
    /// newest first overall when disabled. Returns whether the visible match order changed.
    pub fn set_pins_on_top(&mut self, pins_on_top: bool) -> bool {
        if self.pins_on_top == pins_on_top {
            return false;
        }
        self.pins_on_top = pins_on_top;
        let offsets_changed = sort_rows(&self.bytes, &mut self.offsets, pins_on_top);
        if self.kind == KindFilter::All && self.query.is_empty() {
            offsets_changed
        } else {
            let filtered_changed = sort_rows(&self.bytes, &mut self.filtered, pins_on_top);
            if filtered_changed {
                self.starts.clear();
            }
            filtered_changed
        }
    }

    pub fn pins_on_top(&self) -> bool {
        self.pins_on_top
    }

    pub fn matches(&self) -> &[u32] {
        if self.kind == KindFilter::All && self.query.is_empty() { &self.offsets } else { &self.filtered }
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
            pinned: row[PINNED_AT] == 1,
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

    /// Removes unpinned items copied at or after `since_ms`.
    pub fn clear_since(&self, since_ms: u64) -> Result<(), Error> {
        self.mutate(|files| check(unsafe { clept_clear_since(files, since_ms) }))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xxh64_matches_standard_vectors() {
        assert_eq!(xxh64(b"", 0), 0xef46_db37_51d8_e999);
        assert_eq!(xxh64(b"a", 0), 0xd24e_c4f1_a98c_6e5b);
        assert_eq!(xxh64(b"abc", 0), 0x44bc_2cf5_ad77_0999);
        assert_eq!(xxh64(b"The quick brown fox jumps over the lazy dog", 0), 0x0b24_2d36_1fda_71bc);
    }

    #[test]
    fn prefix_and_first_page_images_validate_raw_bytes() {
        let mut full = Vec::new();
        full.extend_from_slice(INDEX_MAGIC);
        full.extend_from_slice(&4u32.to_le_bytes());
        full.extend_from_slice(&0u64.to_le_bytes());
        for i in 0u64..4 {
            let is_img = i % 2 == 0;
            let text = if is_img { &b""[..] } else { &b"hello"[..] };
            full.extend_from_slice(&(1000 + i).to_le_bytes()); // time
            full.extend_from_slice(&(0x100 + i).to_le_bytes()); // hash
            full.extend_from_slice(&10u64.to_le_bytes()); // size
            full.push(if is_img { Kind::Image as u8 } else { Kind::Text as u8 });
            full.push(u8::from(i == 2)); // pinned
            full.extend_from_slice(&(text.len() as u16).to_le_bytes()); // preview len
            full.extend_from_slice(&640u32.to_le_bytes());
            full.extend_from_slice(&360u32.to_le_bytes());
            full.extend_from_slice(&0u16.to_le_bytes()); // search offset
            full.extend_from_slice(&(text.len() as u16).to_le_bytes()); // text len
            full.extend_from_slice(text);
        }
        let sum = xxh64(&full[16..], 0);
        full[8..16].copy_from_slice(&sum.to_le_bytes());

        assert!(Index::prefix_bytes(&full, 4, false).is_none());
        assert!(Index::prefix_bytes(&full, 5, false).is_none());
        let prefix = Index::prefix_bytes(&full, 2, false).unwrap();
        assert_eq!(u32_at(&prefix, 4), 2);
        assert_eq!(u64_at(&prefix, 8), xxh64(&prefix[16..], 0));
        assert_eq!(Index::first_page_images(&full, 420.0, false), vec![(0x100, 1000, false), (0x102, 1002, true)]);
        assert_eq!(Index::first_page_images(&full, 120.0, false), vec![(0x100, 1000, false)]);
        // With pins_on_top, the pinned image at row 2 moves ahead of unpinned row 0.
        assert_eq!(Index::first_page_images(&full, 420.0, true), vec![(0x102, 1002, true), (0x100, 1000, false)]);
        assert_eq!(Index::first_page_images(&full, 116.0, true), vec![(0x102, 1002, true)]);
        let pinned_prefix = Index::prefix_bytes(&full, 2, true).unwrap();
        assert_eq!(u32_at(&pinned_prefix, 4), 2);
        assert_eq!(u64_at(&pinned_prefix, 8), xxh64(&pinned_prefix[16..], 0));
        // Prefix preserves chronological row order (0x100 then 0x102) while selecting the pinned row.
        assert_eq!(Index::first_page_images(&pinned_prefix, 420.0, false), vec![(0x100, 1000, false), (0x102, 1002, true)]);
        assert_eq!(Index::first_page_images(&pinned_prefix, 420.0, true), vec![(0x102, 1002, true), (0x100, 1000, false)]);
    }

    #[test]
    fn pins_on_top_orders_live_and_preserves_search_filtering() {
        let store = Store::memory();
        let limits = Limits { items: 100, bytes: 1_000_000, age_ms: u64::MAX };
        let save = |name: &str, time: u64| {
            let clip = Clip { kind: Kind::Text, size: (0, 0), text: name.into(), formats: vec![("text".into(), name.into())] };
            store.save(clip, time, limits).unwrap();
            Index::from_bytes(store.list().unwrap()).row(INDEX_HEAD as u32).hash
        };
        let a = save("alpha one", 10);
        let _b = save("beta one", 20);
        let c = save("alpha two", 30);
        let _d = save("gamma one", 40);
        let _e = save("alpha three", 50);
        store.change(&[a, c], Change::Pin).unwrap();

        let previews = |index: &Index| {
            index.matches().iter().map(|&at| index.row(at).preview.to_owned()).collect::<Vec<_>>()
        };

        let mut index = Index::from_bytes(store.list().unwrap());
        assert!(!index.pins_on_top());
        assert_eq!(previews(&index), ["alpha three", "gamma one", "alpha two", "beta one", "alpha one"]);

        // Toggling on orders pinned rows newest-first ahead of unpinned rows newest-first.
        assert!(index.set_pins_on_top(true));
        assert!(index.pins_on_top());
        assert!(!index.set_pins_on_top(true));
        assert_eq!(previews(&index), ["alpha two", "alpha one", "alpha three", "gamma one", "beta one"]);

        // Search filtering preserves pins-on-top order across narrowing and widening edits.
        index.filter("al");
        assert_eq!(previews(&index), ["alpha two", "alpha one", "alpha three"]);
        index.filter("alpha");
        assert_eq!(previews(&index), ["alpha two", "alpha one", "alpha three"]);
        assert_eq!(index.matches(), index.search("alpha"));

        // Toggling off while filtered reorders both filtered matches and underlying offsets cleanly.
        assert!(index.set_pins_on_top(false));
        assert_eq!(previews(&index), ["alpha three", "alpha two", "alpha one"]);
        assert_eq!(index.matches(), index.search("alpha"));
        index.filter("alpha t");
        assert_eq!(previews(&index), ["alpha three", "alpha two"]);

        // Toggling back on while filtered keeps incremental search accurate.
        assert!(index.set_pins_on_top(true));
        assert_eq!(previews(&index), ["alpha two", "alpha three"]);
        index.filter("alpha tw");
        assert_eq!(previews(&index), ["alpha two"]);

        // Clearing the query exposes the full pins-on-top order, then toggling off restores time order.
        index.filter("");
        assert_eq!(previews(&index), ["alpha two", "alpha one", "alpha three", "gamma one", "beta one"]);
        assert!(index.set_pins_on_top(false));
        assert_eq!(previews(&index), ["alpha three", "gamma one", "alpha two", "beta one", "alpha one"]);
    }

    #[test]
    fn kind_filter_and_inline_prefixes_scope_matches() {
        let store = Store::memory();
        let limits = Limits { items: 10, bytes: 10_000, age_ms: 100_000 };
        store.save(Clip { kind: Kind::Text, size: (0, 0), text: "Café notes".into(), formats: vec![(TEXT.into(), b"Cafe notes".to_vec())] }, 1, limits).unwrap();
        store.save(Clip { kind: Kind::Image, size: (640, 480), text: String::new(), formats: vec![(PNG.into(), vec![1, 2, 3])] }, 2, limits).unwrap();
        store.save(Clip { kind: Kind::Files, size: (1, 0), text: "résumé.pdf /docs/résumé.pdf".into(), formats: vec![(FILES.into(), b"/docs/resume.pdf".to_vec())] }, 3, limits).unwrap();
        store.save(Clip { kind: Kind::Text, size: (0, 0), text: "résumé draft".into(), formats: vec![(TEXT.into(), b"resume draft".to_vec())] }, 4, limits).unwrap();

        let mut index = Index::from_bytes(store.list().unwrap());
        assert_eq!(index.matches().len(), 4);

        // Image filter shows ONLY images even with an empty text query.
        assert!(index.filter_with(KindFilter::Image, ""));
        assert_eq!(index.matches().len(), 1);
        assert_eq!(index.row(index.matches()[0]).kind, Kind::Image);
        assert_eq!(index.matches(), index.search_with(KindFilter::Image, ""));
        // Re-filtering with identical kind & empty query reports unchanged.
        assert!(!index.filter_with(KindFilter::Image, ""));

        // Files filter + accent-folded text query matches only the file row, not the text row.
        assert!(index.filter_with(KindFilter::Files, "resume"));
        assert_eq!(index.matches().len(), 1);
        assert_eq!(index.row(index.matches()[0]).kind, Kind::Files);
        assert_eq!(index.matches(), index.search_with(KindFilter::Files, "resume"));

        // Narrowing incrementally under Files filter preserves exact parity with fresh search.
        assert!(!index.filter_with(KindFilter::Files, "resume.p"));
        assert_eq!(index.matches().len(), 1);
        assert!(index.filter_with(KindFilter::Files, "resume.png"));
        assert!(index.matches().is_empty());

        // Inline prefixes work through filter() and override the active KindFilter.
        assert!(index.filter("type:images"));
        assert_eq!(index.matches().len(), 1);
        assert_eq!(index.row(index.matches()[0]).kind, Kind::Image);

        assert!(index.filter_with(KindFilter::Image, "type:text cafe"));
        assert_eq!(index.matches().len(), 1);
        assert_eq!(index.row(index.matches()[0]).preview, "Café notes");

        // Returning to All + empty restores every row.
        assert!(index.filter_with(KindFilter::All, ""));
        assert_eq!(index.matches().len(), 4);

        // Pin the older text clip ("Café notes") and verify pins_on_top works across type filters and search.
        let older_text = index.row(index.matches()[3]).hash;
        store.change(&[older_text], Change::Pin).unwrap();
        let mut pinned = Index::from_bytes(store.list().unwrap());
        assert!(pinned.filter_with(KindFilter::Text, ""));
        assert_eq!(pinned.matches().iter().map(|&at| pinned.row(at).preview).collect::<Vec<_>>(), ["résumé draft", "Café notes"]);
        // Toggling pins_on_top with an active type filter and empty query reorders filtered matches live.
        assert!(pinned.set_pins_on_top(true));
        assert_eq!(pinned.matches().iter().map(|&at| pinned.row(at).preview).collect::<Vec<_>>(), ["Café notes", "résumé draft"]);
        assert_eq!(pinned.matches(), pinned.search_with(KindFilter::Text, ""));
        // Toggling off restores chronological order inside the active type filter.
        assert!(pinned.set_pins_on_top(false));
        assert_eq!(pinned.matches().iter().map(|&at| pinned.row(at).preview).collect::<Vec<_>>(), ["résumé draft", "Café notes"]);
        // Inline prefix + accent-folded search + pins_on_top preserves pinned-first order.
        assert!(pinned.filter(""));
        assert!(pinned.set_pins_on_top(true));
        assert!(pinned.filter("type:text e"));
        assert_eq!(pinned.matches().iter().map(|&at| pinned.row(at).preview).collect::<Vec<_>>(), ["Café notes", "résumé draft"]);
        assert_eq!(pinned.matches(), pinned.search("type:text e"));
    }
}
