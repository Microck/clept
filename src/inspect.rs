//! On-demand full item inspection for the preview overlay.
//!
//! Nothing is preloaded at startup or while browsing the list. Only when the user
//! explicitly asks to preview a clip does the tray read it from the store, extract
//! displayable text/paths or a scaled image, and send the result once.

use std::fmt::{self, Display, Formatter};

use crate::preview::{self, Preview};
use crate::store::{Clip, Kind, Store};

/// Maximum UTF-8 byte length sent for a text or file-list preview.
pub const TEXT_PREVIEW_MAX: usize = 64 * 1024;

/// Request from the picker window to lazily load the full content of one clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InspectRequest {
    pub hash: u64,
    /// Maximum pixel dimensions for an image preview inside the overlay.
    pub fit: (u32, u32),
}

impl Display for InspectRequest {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        write!(out, "{:x} {} {}", self.hash, self.fit.0, self.fit.1)
    }
}

/// Answer to `InspectRequest`, matched back to the open overlay by `hash`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectedClip {
    pub hash: u64,
    pub content: InspectedContent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InspectedContent {
    Text {
        text: String,
        total_chars: u64,
        total_lines: u64,
        total_bytes: u64,
        truncated: bool,
    },
    Files {
        paths: String,
        count: u32,
        truncated: bool,
    },
    Image {
        original_size: (u32, u32),
        /// Decoded scaled image, or `None` when the PNG is interlaced or unreadable.
        preview: Option<Preview>,
    },
    Missing,
}

/// Shared UI state machine for the preview modal across Rune (Windows/Linux) and AppKit (macOS).
/// Parameterized over the renderer-specific decoded image handle `I`.
#[derive(Debug)]
pub enum PreviewBody<I> {
    Loading,
    Text {
        content: String,
        meta: String,
        truncation_note: Option<String>,
    },
    Image {
        meta: String,
        image: Option<I>,
    },
    Missing,
}

#[derive(Debug)]
pub struct PreviewOverlay<I> {
    pub hash: u64,
    pub kind: Kind,
    pub body: PreviewBody<I>,
}

impl<I> PreviewOverlay<I> {
    pub fn loading(hash: u64, kind: Kind) -> Self {
        Self { hash, kind, body: PreviewBody::Loading }
    }

    pub fn apply(&mut self, content: InspectedContent, decode: impl FnOnce(Preview) -> Option<I>) {
        let meta = format_meta(&content);
        let truncation_note = truncation_note(&content);
        self.body = match content {
            InspectedContent::Text { text, .. } => {
                self.kind = Kind::Text;
                PreviewBody::Text { content: text, meta, truncation_note }
            }
            InspectedContent::Files { paths, .. } => {
                self.kind = Kind::Files;
                PreviewBody::Text { content: paths, meta, truncation_note }
            }
            InspectedContent::Image { preview, .. } => {
                self.kind = Kind::Image;
                PreviewBody::Image { meta, image: preview.and_then(decode) }
            }
            InspectedContent::Missing => PreviewBody::Missing,
        };
    }

    pub fn title(&self) -> &'static str {
        if self.is_missing() { "Item unavailable" } else { kind_title(self.kind) }
    }

    pub fn meta(&self) -> &str {
        match &self.body {
            PreviewBody::Loading => "Loading…",
            PreviewBody::Text { meta, .. } | PreviewBody::Image { meta, .. } => meta.as_str(),
            PreviewBody::Missing => "",
        }
    }

    pub fn is_missing(&self) -> bool {
        matches!(self.body, PreviewBody::Missing)
    }
}

/// Reads and inspects `request.hash` from `store`. Returns `None` only when `cancelled`
/// aborts an in-flight image decode because a newer request superseded it.
pub fn inspect_store(
    store: &Store,
    request: InspectRequest,
    cancelled: impl FnMut() -> bool,
) -> Option<InspectedClip> {
    let content = match store.read(request.hash) {
        Ok(clip) => inspect_clip(&clip, request.fit, cancelled)?,
        Err(_) => InspectedContent::Missing,
    };
    Some(InspectedClip { hash: request.hash, content })
}

/// Extracts displayable content and metadata from an already-read `Clip`.
/// Returns `None` only when `cancelled` aborts an image decode.
pub fn inspect_clip(
    clip: &Clip,
    fit: (u32, u32),
    mut cancelled: impl FnMut() -> bool,
) -> Option<InspectedContent> {
    let payload = clip.formats.first().map_or(&[][..], |(_, bytes)| bytes.as_slice());
    Some(match clip.kind {
        Kind::Text => inspect_text(payload),
        Kind::Files => inspect_files(payload, clip.size.0),
        Kind::Image => {
            let original_size = if clip.size.0 > 0 && clip.size.1 > 0 {
                clip.size
            } else {
                preview::png_size(payload).unwrap_or((0, 0))
            };
            let mut was_cancelled = false;
            let preview = preview::preview(payload, fit, || {
                if cancelled() {
                    was_cancelled = true;
                    true
                } else {
                    false
                }
            });
            if was_cancelled {
                return None;
            }
            InspectedContent::Image { original_size, preview }
        }
    })
}

/// Single-pass UTF-8 chunk scanner: normalizes CRLF/CR to LF, caps output at `TEXT_PREVIEW_MAX`
/// on a valid UTF-8 boundary without ever allocating the full payload, and counts exact chars/lines.
fn inspect_text(raw: &[u8]) -> InspectedContent {
    let mut text = String::new();
    let mut total_chars = 0u64;
    let mut total_lines = 0u64;
    let mut truncated = false;
    let mut saw_any = false;
    let mut ended_with_break = false;
    let mut pending_cr = false;

    let mut push_piece = |piece: &str| {
        if truncated || piece.is_empty() {
            return;
        }
        let room = TEXT_PREVIEW_MAX.saturating_sub(text.len());
        if piece.len() <= room {
            text.push_str(piece);
        } else {
            let cut = piece.floor_char_boundary(room);
            text.push_str(&piece[..cut]);
            truncated = true;
        }
    };

    for chunk in raw.utf8_chunks() {
        let valid = chunk.valid();
        if !valid.is_empty() {
            saw_any = true;
            total_chars += if valid.is_ascii() { valid.len() } else { valid.chars().count() } as u64;
            let bytes = valid.as_bytes();
            let mut seg_start = 0;
            for (i, &b) in bytes.iter().enumerate() {
                match b {
                    b'\r' => {
                        push_piece(&valid[seg_start..i]);
                        total_lines += 1;
                        ended_with_break = true;
                        pending_cr = true;
                        push_piece("\n");
                        seg_start = i + 1;
                    }
                    b'\n' => {
                        push_piece(&valid[seg_start..i]);
                        if !pending_cr {
                            total_lines += 1;
                            push_piece("\n");
                        }
                        ended_with_break = true;
                        pending_cr = false;
                        seg_start = i + 1;
                    }
                    _ => {
                        pending_cr = false;
                        ended_with_break = false;
                    }
                }
            }
            push_piece(&valid[seg_start..]);
        }
        if !chunk.invalid().is_empty() {
            saw_any = true;
            total_chars += 1;
            pending_cr = false;
            ended_with_break = false;
            push_piece("\u{FFFD}");
        }
    }
    if saw_any && !ended_with_break {
        total_lines += 1;
    }

    InspectedContent::Text {
        text,
        total_chars,
        total_lines,
        total_bytes: raw.len() as u64,
        truncated,
    }
}

/// Streams newline-separated paths into a capped buffer, preferring complete lines over mid-path cuts.
fn inspect_files(raw: &[u8], stored_count: u32) -> InspectedContent {
    let mut paths = String::new();
    let mut line_count = 0u32;
    let mut truncated = false;

    for raw_line in raw.split(|&b| b == b'\n') {
        let raw_line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if raw_line.is_empty() {
            continue;
        }
        line_count = line_count.saturating_add(1);
        if truncated {
            continue;
        }
        let line = String::from_utf8_lossy(raw_line);
        let sep = usize::from(!paths.is_empty());
        if paths.len() + sep + line.len() <= TEXT_PREVIEW_MAX {
            if sep == 1 {
                paths.push('\n');
            }
            paths.push_str(&line);
        } else {
            if paths.is_empty() {
                let cut = line.floor_char_boundary(TEXT_PREVIEW_MAX);
                paths.push_str(&line[..cut]);
            }
            truncated = true;
        }
    }

    let count = if stored_count > 0 { stored_count } else { line_count };
    InspectedContent::Files { paths, count, truncated }
}

// ---- Shared overlay geometry and formatting ---------------------------------------

/// Size of the preview modal card inside a list window of `(width, height)` points.
pub fn overlay_size(window: (f32, f32)) -> (f32, f32) {
    let max_w = (window.0 - 16.0).max(160.0);
    let max_h = (window.1 - 16.0).max(120.0);
    let w = (window.0 - 40.0).clamp(280.0_f32.min(max_w), 760.0_f32.min(max_w));
    let h = (window.1 - 40.0).clamp(180.0_f32.min(max_h), 620.0_f32.min(max_h));
    (w.floor(), h.floor())
}

/// Maximum pixel dimensions for an inspected image given the window size (points) and display scale.
pub fn image_fit(window: (f32, f32), scale: f32) -> (u32, u32) {
    let (card_w, card_h) = overlay_size(window);
    let scale = if scale.is_finite() { scale.clamp(1.0, 4.0) } else { 1.0 };
    // Leave room for horizontal padding (32 pt) and header + dividers + footer (96 pt).
    let room_w = (card_w - 32.0).max(64.0);
    let room_h = (card_h - 96.0).max(64.0);
    ((room_w * scale).round() as u32, (room_h * scale).round() as u32)
}

/// Scales a decoded preview `image_px` (in physical pixels at `scale`) to fit inside `room` points
/// without upscaling past its 1:1 logical size.
pub fn fit_within(image_px: (u32, u32), scale: f32, room: (f32, f32)) -> (f32, f32) {
    if image_px.0 == 0 || image_px.1 == 0 || room.0 <= 0.0 || room.1 <= 0.0 {
        return (0.0, 0.0);
    }
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let logical_w = image_px.0 as f32 / scale;
    let logical_h = image_px.1 as f32 / scale;
    let ratio = (room.0 / logical_w).min(room.1 / logical_h).min(1.0);
    ((logical_w * ratio).max(1.0), (logical_h * ratio).max(1.0))
}

pub fn kind_title(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => "Text",
        Kind::Image => "Image",
        Kind::Files => "Files",
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < MB {
        let tenths = (bytes * 10 + KB / 2) / KB;
        if tenths.is_multiple_of(10) || tenths >= 1000 {
            format!("{} KB", (bytes + KB / 2) / KB)
        } else {
            format!("{}.{} KB", tenths / 10, tenths % 10)
        }
    } else {
        let tenths = (bytes * 10 + MB / 2) / MB;
        if tenths.is_multiple_of(10) {
            format!("{} MB", (bytes + MB / 2) / MB)
        } else {
            format!("{}.{} MB", tenths / 10, tenths % 10)
        }
    }
}

fn plural(count: u64, singular: &str, plural: &str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
}

/// Compact header metadata for an inspected clip.
pub fn format_meta(content: &InspectedContent) -> String {
    match content {
        InspectedContent::Text { total_chars, total_lines, total_bytes, .. } => format!(
            "{} · {} · {}",
            plural(*total_chars, "char", "chars"),
            plural(*total_lines, "line", "lines"),
            format_bytes(*total_bytes),
        ),
        InspectedContent::Files { count, .. } => plural(u64::from(*count), "file", "files"),
        InspectedContent::Image { original_size: (w, h), .. } => format!("{w} × {h}"),
        InspectedContent::Missing => String::new(),
    }
}

/// Optional footer note shown when the preview text or file list was capped.
pub fn truncation_note(content: &InspectedContent) -> Option<String> {
    match content {
        InspectedContent::Text { total_bytes, truncated: true, .. } => Some(format!(
            "Showing first {} of {}",
            format_bytes(TEXT_PREVIEW_MAX as u64),
            format_bytes(*total_bytes),
        )),
        InspectedContent::Files { count, truncated: true, .. } => Some(format!(
            "Showing first {} of {}",
            format_bytes(TEXT_PREVIEW_MAX as u64),
            plural(u64::from(*count), "file", "files"),
        )),
        _ => None,
    }
}

/// Wraps newline-separated text into display lines of at most `max_cols` visual columns,
/// preferring whitespace boundaries and falling back to character boundaries for long tokens.
/// Used by the macOS CoreText overlay to paint only visible viewport lines.
pub fn wrap_lines(text: &str, max_cols: usize) -> Vec<&str> {
    let max_cols = max_cols.max(8);
    let mut lines = Vec::new();
    for raw_line in text.split('\n') {
        if raw_line.is_empty() {
            lines.push("");
            continue;
        }
        let mut rest = raw_line;
        while !rest.is_empty() {
            let mut cols = 0usize;
            let mut split_at = rest.len();
            let mut last_space = None;
            for (idx, ch) in rest.char_indices() {
                let w = char_cols(ch);
                if cols + w > max_cols && idx > 0 {
                    split_at = idx;
                    break;
                }
                cols += w;
                if ch.is_whitespace() {
                    last_space = Some((idx, idx + ch.len_utf8()));
                }
            }
            if split_at == rest.len() {
                lines.push(rest);
                break;
            }
            if let Some((space_start, space_end)) = last_space
                && space_start > 0
            {
                lines.push(&rest[..space_start]);
                rest = &rest[space_end..];
            } else {
                lines.push(&rest[..split_at]);
                rest = &rest[split_at..];
            }
        }
    }
    lines
}

fn char_cols(ch: char) -> usize {
    match ch {
        '\t' => 4,
        // Wide CJK, Hangul, fullwidth forms, and common emoji blocks occupy ~2 Latin columns.
        '\u{1100}'..='\u{115F}'
        | '\u{2E80}'..='\u{A4CF}'
        | '\u{AC00}'..='\u{D7A3}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{FE10}'..='\u{FE6F}'
        | '\u{FF01}'..='\u{FF60}'
        | '\u{FFE0}'..='\u{FFE6}'
        | '\u{1F300}'..='\u{1FAFF}'
        | '\u{20000}'..='\u{3FFFF}' => 2,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{FILES, Limits, PNG, TEXT};

    fn encode_png(size: (u32, u32), color: png::ColorType, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, size.0, size.1);
        encoder.set_color(color);
        encoder.write_header().unwrap().write_image_data(pixels).unwrap();
        out
    }

    #[test]
    fn text_inspection_normalizes_newlines_and_counts_accurately() {
        let raw = "first line\r\nsecond line\rthird — café";
        let clip = Clip {
            kind: Kind::Text,
            size: (0, 0),
            text: "first line".into(),
            formats: vec![(TEXT.into(), raw.as_bytes().to_vec())],
        };
        let inspected = inspect_clip(&clip, (400, 300), || false).unwrap();
        assert_eq!(
            inspected,
            InspectedContent::Text {
                text: "first line\nsecond line\nthird — café".into(),
                total_chars: raw.chars().count() as u64,
                total_lines: 3,
                total_bytes: raw.len() as u64,
                truncated: false,
            }
        );
        assert_eq!(format_meta(&inspected), format!("{} chars · 3 lines · {} B", raw.chars().count(), raw.len()));
        assert_eq!(truncation_note(&inspected), None);
    }

    #[test]
    fn text_over_cap_truncates_on_char_and_crlf_boundaries() {
        // Place a 4-byte emoji straddling the exact 64 KiB boundary.
        let mut huge = "a".repeat(TEXT_PREVIEW_MAX - 2);
        huge.push('🦀');
        huge.push_str("\ntail");
        let clip = Clip {
            kind: Kind::Text,
            size: (0, 0),
            text: "a".into(),
            formats: vec![(TEXT.into(), huge.as_bytes().to_vec())],
        };
        let inspected = inspect_clip(&clip, (400, 300), || false).unwrap();
        let InspectedContent::Text { text, total_chars, total_lines, total_bytes, truncated } = &inspected else {
            panic!("expected text");
        };
        assert!(*truncated);
        assert_eq!(text.len(), TEXT_PREVIEW_MAX - 2);
        assert_eq!(*total_chars, (TEXT_PREVIEW_MAX - 2 + 1 + 5) as u64);
        assert_eq!(*total_lines, 2);
        assert_eq!(*total_bytes, huge.len() as u64);
        assert!(truncation_note(&inspected).unwrap().starts_with("Showing first 64 KB of "));

        // Place CRLF straddling the exact 64 KiB boundary; normalized LF fits cleanly and tail triggers truncation.
        let mut crlf = "x".repeat(TEXT_PREVIEW_MAX - 1);
        crlf.push_str("\r\nnext");
        let inspected = inspect_text(crlf.as_bytes());
        let InspectedContent::Text { text, total_lines, truncated, .. } = inspected else {
            panic!("expected text");
        };
        assert!(truncated);
        assert_eq!(text.len(), TEXT_PREVIEW_MAX);
        assert!(text.ends_with('\n'));
        assert!(!text.contains('\r'));
        assert_eq!(total_lines, 2);
    }

    #[test]
    fn invalid_utf8_text_is_inspected_lossily_without_panicking() {
        let mut raw = b"hello\r\n".to_vec();
        raw.extend_from_slice(&[0xff, 0xfe]);
        raw.extend_from_slice(b"world");
        let clip = Clip {
            kind: Kind::Text,
            size: (0, 0),
            text: String::new(),
            formats: vec![(TEXT.into(), raw.clone())],
        };
        let inspected = inspect_clip(&clip, (400, 300), || false).unwrap();
        let InspectedContent::Text { text, total_lines, total_bytes, truncated, .. } = inspected else {
            panic!("expected text");
        };
        assert!(!truncated);
        assert_eq!(text, "hello\n\u{FFFD}\u{FFFD}world");
        assert_eq!(total_lines, 2);
        assert_eq!(total_bytes, raw.len() as u64);
    }

    #[test]
    fn files_inspection_preserves_paths_and_caps_on_line_boundary() {
        let paths = "/home/user/one.txt\n/home/user/two.txt\n/home/user/three.txt";
        let clip = Clip {
            kind: Kind::Files,
            size: (3, 0),
            text: "one.txt, two.txt, three.txt / ...".into(),
            formats: vec![(FILES.into(), paths.as_bytes().to_vec())],
        };
        let inspected = inspect_clip(&clip, (400, 300), || false).unwrap();
        assert_eq!(
            inspected,
            InspectedContent::Files { paths: paths.into(), count: 3, truncated: false }
        );
        assert_eq!(format_meta(&inspected), "3 files");
        assert_eq!(truncation_note(&inspected), None);

        // Many paths exceeding 64 KiB cap cleanly on a newline boundary.
        let many: Vec<String> = (0..2500).map(|i| format!("/var/data/archive/item_{i:04}.txt")).collect();
        let joined = many.join("\n");
        let huge = Clip {
            kind: Kind::Files,
            size: (many.len() as u32, 0),
            text: String::new(),
            formats: vec![(FILES.into(), joined.into_bytes())],
        };
        let inspected = inspect_clip(&huge, (400, 300), || false).unwrap();
        let InspectedContent::Files { paths, count, truncated } = &inspected else {
            panic!("expected files");
        };
        assert!(*truncated);
        assert_eq!(*count, 2500);
        assert!(paths.len() <= TEXT_PREVIEW_MAX);
        assert!(paths.ends_with(".txt"));
        assert_eq!(truncation_note(&inspected).as_deref(), Some("Showing first 64 KB of 2500 files"));
    }

    #[test]
    fn image_inspection_scales_respects_cancellation_and_handles_invalid_png() {
        let image = encode_png((800, 400), png::ColorType::Rgb, &[120, 60, 30].repeat(800 * 400));
        let clip = Clip {
            kind: Kind::Image,
            size: (800, 400),
            text: String::new(),
            formats: vec![(PNG.into(), image)],
        };
        let inspected = inspect_clip(&clip, (400, 300), || false).unwrap();
        let InspectedContent::Image { original_size, preview } = &inspected else {
            panic!("expected image");
        };
        assert_eq!(*original_size, (800, 400));
        assert_eq!(preview.as_ref().unwrap().size, (400, 200));
        assert_eq!(format_meta(&inspected), "800 × 400");

        // Cancelled mid-decode returns None instead of Image { preview: None }.
        let mut calls = 0;
        let aborted = inspect_clip(&clip, (400, 300), || {
            calls += 1;
            calls >= 2
        });
        assert_eq!(aborted, None);

        // Corrupt PNG returns Image with preview: None (not Missing, and not hanging).
        let corrupt = Clip {
            kind: Kind::Image,
            size: (640, 480),
            text: String::new(),
            formats: vec![(PNG.into(), b"not a png".to_vec())],
        };
        assert_eq!(
            inspect_clip(&corrupt, (400, 300), || false),
            Some(InspectedContent::Image { original_size: (640, 480), preview: None })
        );
    }

    #[test]
    fn inspect_store_reads_saved_and_missing_clips() {
        let store = Store::memory();
        let limits = Limits { items: 10, bytes: 1024 * 1024, age_ms: 60_000 };
        let body = "line 1\nline 2\nline 3";
        store
            .save(
                Clip {
                    kind: Kind::Text,
                    size: (0, 0),
                    text: body.into(),
                    formats: vec![(TEXT.into(), body.as_bytes().to_vec())],
                },
                1000,
                limits,
            )
            .unwrap();
        let index = crate::store::Index::from_bytes(store.list().unwrap());
        let hash = index.hash(index.matches()[0]);

        let found = inspect_store(&store, InspectRequest { hash, fit: (400, 300) }, || false).unwrap();
        assert_eq!(found.hash, hash);
        assert!(matches!(found.content, InspectedContent::Text { ref text, total_lines: 3, .. } if text == body));

        let missing = inspect_store(&store, InspectRequest { hash: hash ^ 0xdead, fit: (400, 300) }, || false).unwrap();
        assert_eq!(missing, InspectedClip { hash: hash ^ 0xdead, content: InspectedContent::Missing });
    }

    #[test]
    fn preview_overlay_state_transitions_are_consistent() {
        let mut overlay: PreviewOverlay<(u32, u32)> = PreviewOverlay::loading(42, Kind::Text);
        assert_eq!(overlay.title(), "Text");
        assert_eq!(overlay.meta(), "Loading…");
        assert!(!overlay.is_missing());

        overlay.apply(
            InspectedContent::Image {
                original_size: (1920, 1080),
                preview: Some(Preview { size: (400, 225), rgba: vec![0; 400 * 225 * 4] }),
            },
            |p| Some(p.size),
        );
        assert_eq!(overlay.kind, Kind::Image);
        assert_eq!(overlay.title(), "Image");
        assert_eq!(overlay.meta(), "1920 × 1080");
        assert!(matches!(overlay.body, PreviewBody::Image { image: Some((400, 225)), .. }));

        overlay.apply(InspectedContent::Missing, |_| None);
        assert!(overlay.is_missing());
        assert_eq!(overlay.title(), "Item unavailable");
        assert_eq!(overlay.meta(), "");
    }

    #[test]
    fn geometry_and_line_wrapping_handle_edge_cases() {
        assert_eq!(overlay_size((560.0, 420.0)), (520.0, 380.0));
        assert_eq!(overlay_size((360.0, 240.0)), (320.0, 200.0));
        assert_eq!(overlay_size((1200.0, 900.0)), (760.0, 620.0));
        assert_eq!(image_fit((560.0, 420.0), 1.0), (488, 284));
        assert_eq!(image_fit((560.0, 420.0), 2.0), (976, 568));
        // Never upscales small icons.
        assert_eq!(fit_within((32, 32), 1.0, (488.0, 284.0)), (32.0, 32.0));
        assert_eq!(fit_within((1000, 500), 1.0, (400.0, 300.0)), (400.0, 200.0));

        assert_eq!(wrap_lines("short line\n\nhello world again", 12), vec!["short line", "", "hello world", "again"]);
        assert_eq!(wrap_lines("supercalifragilistic", 10), vec!["supercalif", "ragilistic"]);
        assert_eq!(wrap_lines("日本語テスト文字列", 10), vec!["日本語テス", "ト文字列"]);
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(64 * 1024), "64 KB");
        assert_eq!(format_bytes(2 * 1024 * 1024), "2 MB");
    }
}
