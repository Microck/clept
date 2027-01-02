//! Numbered quick-paste rules shared by Windows, Linux (X11 + Wayland), and macOS.

use crate::store::Index;

/// Number of leading matching rows reachable by a single numbered chord (`1`..`9`).
pub const SLOTS: usize = 9;

/// The nine ASCII digit characters corresponding to slots `0..9`.
pub const DIGITS: [char; SLOTS] = ['1', '2', '3', '4', '5', '6', '7', '8', '9'];

/// Static display labels for row hints, avoiding per-frame allocations during paint.
const LABELS: [&str; SLOTS] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];

/// Resolves the clip hash for quick-paste `slot` (`0..SLOTS`) in `index.matches()`.
///
/// Returns `None` when `slot` is out of range or fewer than `slot + 1` rows match.
pub fn target_hash(index: &Index, slot: usize) -> Option<u64> {
    if slot >= SLOTS {
        return None;
    }
    index.matches().get(slot).map(|&at| index.hash(at))
}

/// Returns the subtle row-index hint (`"1"`..`"9"`) for `row` when no rows are marked.
pub fn row_label(row: usize, marked_empty: bool) -> Option<&'static str> {
    if marked_empty { LABELS.get(row).copied() } else { None }
}

/// Canonical shortcut-overlay action labels for quick-paste, shared by all platform pickers.
pub fn shortcut_labels(paste: bool) -> (&'static str, &'static str) {
    if paste {
        ("Paste 1–9", "Paste 1–9 plain text")
    } else {
        ("Copy 1–9", "Copy 1–9 plain text")
    }
}

/// Maps macOS ANSI top-row digit hardware keycodes (`kVK_ANSI_1`..`kVK_ANSI_9`) to slot `0..8`.
///
/// Matching physical keycodes keeps `Cmd+1..9` and `Cmd+Shift+1..9` working across keyboard
/// layouts (such as AZERTY) and when Shift changes the character produced by the key.
pub fn slot_from_macos_keycode(code: u16) -> Option<usize> {
    match code {
        18 => Some(0), // KEY_1
        19 => Some(1), // KEY_2
        20 => Some(2), // KEY_3
        21 => Some(3), // KEY_4
        23 => Some(4), // KEY_5
        22 => Some(5), // KEY_6
        26 => Some(6), // KEY_7
        28 => Some(7), // KEY_8
        25 => Some(8), // KEY_9
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Clip, Kind, Limits, Store};

    fn index_of(names: &[&str]) -> Index {
        let store = Store::memory();
        let limits = Limits { items: u64::MAX, bytes: u64::MAX, age_ms: u64::MAX };
        for name in names {
            let clip = Clip {
                kind: Kind::Text,
                size: (0, 0),
                text: (*name).into(),
                formats: vec![("text".into(), name.as_bytes().to_vec())],
            };
            store.save(clip, 1, limits).unwrap();
        }
        Index::from_bytes(store.list().unwrap())
    }

    #[test]
    fn target_hash_resolves_first_nine_matches_and_respects_filters() {
        let empty = Index::default();
        assert_eq!(target_hash(&empty, 0), None);

        let names: Vec<String> = (0..12).map(|i| format!("clip {i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut index = index_of(&refs);
        for slot in 0..SLOTS {
            let expected = index.hash(index.matches()[slot]);
            assert_eq!(target_hash(&index, slot), Some(expected), "slot {slot}");
        }
        assert_eq!(target_hash(&index, SLOTS), None);
        assert_eq!(target_hash(&index, 11), None);

        // Filtered down to three rows ("clip 11", "clip 10", "clip 1"): slots 0..3 resolve, 3+ do not.
        index.filter("clip 1");
        let matching: Vec<u64> = index.matches().iter().map(|&at| index.hash(at)).collect();
        assert_eq!(matching.len(), 3);
        assert_eq!(target_hash(&index, 0), Some(matching[0]));
        assert_eq!(target_hash(&index, 1), Some(matching[1]));
        assert_eq!(target_hash(&index, 2), Some(matching[2]));
        assert_eq!(target_hash(&index, 3), None);
    }

    #[test]
    fn row_label_shows_digits_only_for_first_nine_rows_when_unmarked() {
        for (row, &label) in LABELS.iter().enumerate() {
            assert_eq!(row_label(row, true), Some(label));
            assert_eq!(row_label(row, false), None);
        }
        assert_eq!(row_label(SLOTS, true), None);
        assert_eq!(row_label(100, true), None);
    }

    #[test]
    fn macos_keycodes_map_ansi_digits_one_through_nine() {
        let expected = [(18, 0), (19, 1), (20, 2), (21, 3), (23, 4), (22, 5), (26, 6), (28, 7), (25, 8)];
        for (code, slot) in expected {
            assert_eq!(slot_from_macos_keycode(code), Some(slot), "keycode {code}");
        }
        // Keycode 29 is ANSI 0, 24 is '=', 27 is '-', 0 is 'A', 35 is 'P', 43 is ','.
        for other in [0, 17, 24, 27, 29, 35, 43, 83, u16::MAX] {
            assert_eq!(slot_from_macos_keycode(other), None, "keycode {other}");
        }
    }
}
