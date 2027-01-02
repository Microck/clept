//! Canonical search helpers shared across Windows, Linux, and macOS:
//! type filtering, inline `type:` prefix parsing, Latin accent folding, and match-range highlighting.

use std::borrow::Cow;
use std::ops::Range;

use crate::store::Kind;

/// Optional clip-kind scope applied alongside text search.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum KindFilter {
    #[default]
    All,
    Text,
    Image,
    Files,
}

impl KindFilter {
    /// Cycles forward: All -> Text -> Images -> Files -> All.
    pub const fn next(self) -> Self {
        match self {
            Self::All => Self::Text,
            Self::Text => Self::Image,
            Self::Image => Self::Files,
            Self::Files => Self::All,
        }
    }

    /// Cycles backward: All -> Files -> Images -> Text -> All.
    pub const fn prev(self) -> Self {
        match self {
            Self::All => Self::Files,
            Self::Text => Self::All,
            Self::Image => Self::Text,
            Self::Files => Self::Image,
        }
    }

    /// Short display label for filter chips and tooltips.
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Text => "Text",
            Self::Image => "Images",
            Self::Files => "Files",
        }
    }

    /// Whether a clip of `kind` passes this filter.
    pub const fn matches(self, kind: Kind) -> bool {
        match self {
            Self::All => true,
            Self::Text => matches!(kind, Kind::Text),
            Self::Image => matches!(kind, Kind::Image),
            Self::Files => matches!(kind, Kind::Files),
        }
    }

    /// Parses an inline prefix token such as `type:images`, `type:file`, or `type:text`.
    /// Unknown `type:` values return `None` so code searches like `type:string` stay literal.
    pub fn from_prefix(token: &str) -> Option<Self> {
        let (key, value) = token.split_once(':')?;
        if !key.eq_ignore_ascii_case("type") {
            return None;
        }
        if value.eq_ignore_ascii_case("text") {
            Some(Self::Text)
        } else if value.eq_ignore_ascii_case("image") || value.eq_ignore_ascii_case("images") {
            Some(Self::Image)
        } else if value.eq_ignore_ascii_case("file") || value.eq_ignore_ascii_case("files") {
            Some(Self::Files)
        } else {
            None
        }
    }

    /// Resolves the effective filter from a manual selection and any inline `type:` prefix.
    pub fn effective(self, query: &str) -> Self {
        parse_query(query).kind.unwrap_or(self)
    }

    /// Cycles from the effective filter, returning `(next_kind, stripped_query_if_changed)`.
    pub fn cycled(self, query: &str, forward: bool) -> (Self, Option<String>) {
        let parsed = parse_query(query);
        let current = parsed.kind.unwrap_or(self);
        let next = if forward { current.next() } else { current.prev() };
        (next, parsed.kind.map(|_| parsed.text.into_owned()))
    }

    /// Clears any active manual or inline filter, returning `Some(stripped_query_if_changed)` when
    /// a filter was active, or `None` when already unfiltered (`All` with no inline prefix).
    pub fn cleared(self, query: &str) -> Option<Option<String>> {
        let parsed = parse_query(query);
        if self == Self::All && parsed.kind.is_none() {
            return None;
        }
        Some(parsed.kind.map(|_| parsed.text.into_owned()))
    }
}

/// A search box string split into its optional inline `type:` directive and remaining text query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedQuery<'a> {
    pub kind: Option<KindFilter>,
    pub text: Cow<'a, str>,
}

/// Extracts recognized `type:` prefix tokens (`type:text`, `type:image(s)`, `type:file(s)`)
/// from `raw`, returning the last specified kind and the remaining text query.
///
/// Splits strictly on ASCII space (`' '`) to match the Blood core's word splitter so literal
/// control characters like `\n` remain searchable. Avoids allocation when no prefix is present.
pub fn parse_query(raw: &str) -> ParsedQuery<'_> {
    let mut kind = None;
    for token in raw.split(' ') {
        if let Some(parsed) = KindFilter::from_prefix(token) {
            kind = Some(parsed);
        }
    }
    let Some(kind) = kind else {
        return ParsedQuery { kind: None, text: Cow::Borrowed(raw) };
    };
    let mut text = String::with_capacity(raw.len());
    for token in raw.split(' ') {
        if token.is_empty() || KindFilter::from_prefix(token).is_some() {
            continue;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(token);
    }
    ParsedQuery { kind: Some(kind), text: Cow::Owned(text) }
}

const fn is_combining_diacritic(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}')
}

/// Maps lowercase Latin-1 Supplement and Latin Extended-A diacritic or stroked letters to
/// their ASCII base. Kept in sync with `fold_latin` in `core/src/clip.blood`.
const fn fold_latin(c: char) -> char {
    match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ð' | 'ď' | 'đ' => 'd',
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' | 'ſ' => 's',
        'ţ' | 'ť' | 'ŧ' => 't',
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        _ => c,
    }
}

/// Folds `text` identically to `core/src/clip.blood::folded`: lowercase, Latin accents folded
/// to ASCII bases, and Unicode combining diacritical marks (`U+0300..=U+036F`) removed.
pub fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if is_combining_diacritic(c) {
            continue;
        }
        for lo in c.to_lowercase() {
            if is_combining_diacritic(lo) {
                continue;
            }
            out.push(fold_latin(lo));
        }
    }
    out
}

/// Returns sorted, merged, non-empty UTF-8 byte ranges in `preview` matching every word of
/// `query` under the same case and accent-folding rules as the Blood core.
///
/// Inline `type:` directives are ignored for highlighting, multi-byte UTF-8 characters are never
/// sliced mid-character, and trailing combining diacritical marks stay attached to their base
/// character so renderers never split a grapheme cluster.
pub fn match_ranges(preview: &str, query: &str) -> Vec<Range<usize>> {
    if preview.is_empty() || query.is_empty() {
        return Vec::new();
    }
    let parsed = parse_query(query);
    if parsed.text.is_empty() {
        return Vec::new();
    }
    let folded_query = fold(&parsed.text);
    let words: Vec<&str> = folded_query.split(' ').filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        return Vec::new();
    }

    let mut folded = String::with_capacity(preview.len());
    // Maps each UTF-8 byte index of `folded` back to its source char/grapheme byte span in `preview`.
    let mut map: Vec<(usize, usize)> = Vec::with_capacity(preview.len());
    let mut last_folded_start = 0usize;

    for (start, ch) in preview.char_indices() {
        let end = start + ch.len_utf8();
        if is_combining_diacritic(ch) {
            // Attach decomposed accents to the preceding base character's span.
            if last_folded_start < map.len() {
                for entry in &mut map[last_folded_start..] {
                    entry.1 = end;
                }
            }
            continue;
        }
        last_folded_start = map.len();
        for lo in ch.to_lowercase() {
            if is_combining_diacritic(lo) {
                continue;
            }
            let folded_ch = fold_latin(lo);
            let before = folded.len();
            folded.push(folded_ch);
            for _ in before..folded.len() {
                map.push((start, end));
            }
        }
    }

    if folded.is_empty() {
        return Vec::new();
    }

    let mut ranges: Vec<Range<usize>> = Vec::new();
    for word in words {
        let mut cursor = 0;
        while let Some(rel) = folded[cursor..].find(word) {
            let hit_start = cursor + rel;
            let hit_end = hit_start + word.len();
            let orig_start = map[hit_start].0;
            let orig_end = map[hit_end - 1].1;
            if orig_start < orig_end {
                ranges.push(orig_start..orig_end);
            }
            cursor = hit_end;
        }
    }

    if ranges.len() <= 1 {
        return ranges;
    }
    ranges.sort_unstable_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        if let Some(last) = merged.last_mut()
            && r.start <= last.end
        {
            last.end = last.end.max(r.end);
        } else {
            merged.push(r);
        }
    }
    merged
}

/// Converts sorted, non-overlapping UTF-8 byte ranges in `text` into UTF-16 code-unit ranges
/// (for macOS `CFAttributedString` / CoreText `CFRange`).
pub fn utf8_ranges_to_utf16(text: &str, ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut out = Vec::with_capacity(ranges.len());
    let mut byte_pos = 0usize;
    let mut utf16_pos = 0usize;
    for r in ranges {
        if r.start < byte_pos || r.end > text.len() || r.start >= r.end {
            continue;
        }
        utf16_pos += text[byte_pos..r.start].encode_utf16().count();
        let start16 = utf16_pos;
        utf16_pos += text[r.start..r.end].encode_utf16().count();
        byte_pos = r.end;
        out.push(start16..utf16_pos);
    }
    out
}

/// Returns sorted, merged UTF-16 code-unit ranges in `preview` matching `query`.
pub fn match_ranges_utf16(preview: &str, query: &str) -> Vec<Range<usize>> {
    let ranges = match_ranges(preview, query);
    if ranges.is_empty() {
        return Vec::new();
    }
    utf8_ranges_to_utf16(preview, &ranges)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_filter_cycles_labels_matches_and_prefixes() {
        assert_eq!(KindFilter::All.next(), KindFilter::Text);
        assert_eq!(KindFilter::Text.next(), KindFilter::Image);
        assert_eq!(KindFilter::Image.next(), KindFilter::Files);
        assert_eq!(KindFilter::Files.next(), KindFilter::All);

        assert_eq!(KindFilter::All.prev(), KindFilter::Files);
        assert_eq!(KindFilter::Files.prev(), KindFilter::Image);
        assert_eq!(KindFilter::Image.prev(), KindFilter::Text);
        assert_eq!(KindFilter::Text.prev(), KindFilter::All);

        assert_eq!(KindFilter::All.label(), "All");
        assert_eq!(KindFilter::Text.label(), "Text");
        assert_eq!(KindFilter::Image.label(), "Images");
        assert_eq!(KindFilter::Files.label(), "Files");

        assert!(KindFilter::All.matches(Kind::Text));
        assert!(KindFilter::All.matches(Kind::Image));
        assert!(KindFilter::All.matches(Kind::Files));
        assert!(KindFilter::Text.matches(Kind::Text));
        assert!(!KindFilter::Text.matches(Kind::Image));
        assert!(KindFilter::Image.matches(Kind::Image));
        assert!(!KindFilter::Image.matches(Kind::Files));
        assert!(KindFilter::Files.matches(Kind::Files));
        assert!(!KindFilter::Files.matches(Kind::Text));

        assert_eq!(KindFilter::from_prefix("type:text"), Some(KindFilter::Text));
        assert_eq!(KindFilter::from_prefix("TYPE:TEXT"), Some(KindFilter::Text));
        assert_eq!(KindFilter::from_prefix("type:image"), Some(KindFilter::Image));
        assert_eq!(KindFilter::from_prefix("type:images"), Some(KindFilter::Image));
        assert_eq!(KindFilter::from_prefix("Type:File"), Some(KindFilter::Files));
        assert_eq!(KindFilter::from_prefix("type:files"), Some(KindFilter::Files));
        assert_eq!(KindFilter::from_prefix("type:string"), None);
        assert_eq!(KindFilter::from_prefix("type:"), None);
        assert_eq!(KindFilter::from_prefix("images"), None);
    }

    #[test]
    fn parse_query_strips_inline_prefixes_and_borrows_plain_queries() {
        let plain = parse_query("hello world");
        assert_eq!(plain.kind, None);
        assert!(matches!(plain.text, Cow::Borrowed("hello world")));

        let newline = parse_query("\n");
        assert_eq!(newline.kind, None);
        assert_eq!(newline.text, "\n");

        let unknown = parse_query("type:number 42");
        assert_eq!(unknown.kind, None);
        assert!(matches!(unknown.text, Cow::Borrowed("type:number 42")));

        let images = parse_query("type:images");
        assert_eq!(images.kind, Some(KindFilter::Image));
        assert_eq!(images.text, "");

        let files = parse_query("type:files budget report");
        assert_eq!(files.kind, Some(KindFilter::Files));
        assert_eq!(files.text, "budget report");

        let middle = parse_query("hello type:text world");
        assert_eq!(middle.kind, Some(KindFilter::Text));
        assert_eq!(middle.text, "hello world");

        let last_wins = parse_query("type:files type:images cat");
        assert_eq!(last_wins.kind, Some(KindFilter::Image));
        assert_eq!(last_wins.text, "cat");
    }

    #[test]
    fn fold_handles_latin_accents_extended_a_and_combining_marks() {
        assert_eq!(fold("Café résumé naïve über niño garçon"), "cafe resume naive uber nino garcon");
        assert_eq!(fold("ŁÓDŹ Žilina İstanbul Søren"), "lodz zilina istanbul soren");
        assert_eq!(fold("cafe\u{0301} pin\u{0303}ata u\u{0308}ber"), "cafe pinata uber");
        assert_eq!(fold("ΟΔΟΣ Α 日本語 😀"), "οδοσ α 日本語 😀");
    }

    #[test]
    fn match_ranges_covers_ascii_nfc_nfd_overlaps_and_multibyte_safely() {
        assert_eq!(match_ranges("hello", ""), Vec::<Range<usize>>::new());
        assert_eq!(match_ranges("", "hello"), Vec::<Range<usize>>::new());
        assert_eq!(match_ranges("hello", "   "), Vec::<Range<usize>>::new());
        assert_eq!(match_ranges("hello", "\u{0301}"), Vec::<Range<usize>>::new());
        assert_eq!(match_ranges("type:images cat", "type:images"), Vec::<Range<usize>>::new());

        let nfc = "Café menu";
        let ranges = match_ranges(nfc, "cafe");
        assert_eq!(ranges, vec![0..5]);
        assert_eq!(&nfc[ranges[0].clone()], "Café");

        let reverse = "plain cafe menu";
        let ranges = match_ranges(reverse, "CAFÉ");
        assert_eq!(ranges, vec![6..10]);
        assert_eq!(&reverse[ranges[0].clone()], "cafe");

        // Decomposed NFD: combining acute stays attached to 'e' so the range covers the full grapheme.
        let nfd = "Cafe\u{0301} menu";
        let ranges = match_ranges(nfd, "cafe");
        assert_eq!(ranges, vec![0..6]);
        assert_eq!(&nfd[ranges[0].clone()], "Cafe\u{0301}");

        // Multiple combining marks and a leading orphan combining mark.
        let multi_nfd = "\u{0301}Vie\u{0302}\u{0323}t Nam";
        let ranges = match_ranges(multi_nfd, "viet");
        assert_eq!(ranges, vec![2..10]);
        assert_eq!(&multi_nfd[ranges[0].clone()], "Vie\u{0302}\u{0323}t");

        // Overlapping and adjacent multi-word matches merge cleanly.
        let overlap = "pineapple pie";
        let ranges = match_ranges(overlap, "pine app apple");
        assert_eq!(ranges, vec![0..9]);
        assert_eq!(&overlap[ranges[0].clone()], "pineapple");

        // Multiple occurrences + inline prefix stripped.
        let repeated = "Café & café";
        let ranges = match_ranges(repeated, "type:text cafe");
        assert_eq!(ranges, vec![0..5, 8..13]);
        assert_eq!(&repeated[ranges[0].clone()], "Café");
        assert_eq!(&repeated[ranges[1].clone()], "café");

        // Multi-byte emoji, CJK, and Turkish dotted I.
        let mixed = "😀 日本語 İstanbul";
        let ranges = match_ranges(mixed, "日本 istanbul");
        assert_eq!(ranges.len(), 2);
        assert_eq!(&mixed[ranges[0].clone()], "日本");
        assert_eq!(&mixed[ranges[1].clone()], "İstanbul");
    }

    #[test]
    fn match_ranges_utf16_handles_surrogate_pairs_and_accents() {
        // '😀' is 4 UTF-8 bytes / 2 UTF-16 code units; 'é' (NFC) is 2 UTF-8 bytes / 1 UTF-16 unit.
        let text = "😀 Café";
        let r16 = match_ranges_utf16(text, "cafe");
        assert_eq!(r16, vec![3..7]);
        let units: Vec<u16> = text.encode_utf16().collect();
        assert_eq!(String::from_utf16(&units[r16[0].clone()]).unwrap(), "Café");

        // NFD: 'e' + U+0301 is 2 UTF-16 code units.
        let nfd = "😀 Cafe\u{0301} ok";
        let r16 = match_ranges_utf16(nfd, "cafe");
        assert_eq!(r16, vec![3..8]);
        let units: Vec<u16> = nfd.encode_utf16().collect();
        assert_eq!(String::from_utf16(&units[r16[0].clone()]).unwrap(), "Cafe\u{0301}");
    }

    #[test]
    fn kind_filter_transitions_handle_manual_and_inline_state() {
        assert_eq!(KindFilter::Text.effective("hello"), KindFilter::Text);
        assert_eq!(KindFilter::Text.effective("type:files hello"), KindFilter::Files);

        assert_eq!(KindFilter::All.cycled("hello", true), (KindFilter::Text, None));
        assert_eq!(KindFilter::All.cycled("type:image logo", true), (KindFilter::Files, Some("logo".into())));
        assert_eq!(KindFilter::All.cycled("type:files logo", false), (KindFilter::Image, Some("logo".into())));

        assert_eq!(KindFilter::All.cleared("hello"), None);
        assert_eq!(KindFilter::Text.cleared("hello"), Some(None));
        assert_eq!(KindFilter::All.cleared("type:files logo"), Some(Some("logo".into())));
        assert_eq!(KindFilter::Text.cleared("type:images"), Some(Some(String::new())));
    }
}
