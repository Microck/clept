//! Highlight navigation for the history list, shared by the Rune window (Windows and Linux)
//! and the native macOS picker.

/// A movement of the highlighted row within the current filtered list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListMove {
    /// One row down (`Down`, `Alt+N` on Windows/Linux, `Ctrl+N` on macOS).
    Next,
    /// One row up (`Up`, `Alt+P` on Windows/Linux, `Ctrl+P` on macOS).
    Prev,
    /// First row (`Home` when the search field is empty, `Ctrl+Home`, or `Home` on macOS).
    First,
    /// Last row (`End` when the search field is empty, `Ctrl+End`, or `End` on macOS).
    Last,
}

/// Returns the target row index for `mv` in a list of `len` rows, clamped to `0..len`.
/// Returns `None` when the list is empty so callers never underflow `len - 1`.
#[must_use]
pub const fn target_row(current: usize, len: usize, mv: ListMove) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    let clamped = if current > last { last } else { current };
    Some(match mv {
        ListMove::Next => if clamped < last { clamped + 1 } else { last },
        ListMove::Prev => clamped.saturating_sub(1),
        ListMove::First => 0,
        ListMove::Last => last,
    })
}

#[cfg(test)]
mod tests {
    use super::{ListMove, target_row};

    #[test]
    fn empty_list_never_moves_or_underflows() {
        for mv in [ListMove::Next, ListMove::Prev, ListMove::First, ListMove::Last] {
            assert_eq!(target_row(0, 0, mv), None);
            assert_eq!(target_row(5, 0, mv), None);
        }
    }

    #[test]
    fn single_row_stays_at_zero() {
        for mv in [ListMove::Next, ListMove::Prev, ListMove::First, ListMove::Last] {
            assert_eq!(target_row(0, 1, mv), Some(0));
            assert_eq!(target_row(9, 1, mv), Some(0));
        }
    }

    #[test]
    fn steps_and_jumps_clamp_at_bounds() {
        assert_eq!(target_row(0, 5, ListMove::Prev), Some(0));
        assert_eq!(target_row(0, 5, ListMove::Next), Some(1));
        assert_eq!(target_row(2, 5, ListMove::Prev), Some(1));
        assert_eq!(target_row(2, 5, ListMove::Next), Some(3));
        assert_eq!(target_row(4, 5, ListMove::Next), Some(4));
        assert_eq!(target_row(4, 5, ListMove::Prev), Some(3));

        assert_eq!(target_row(3, 5, ListMove::First), Some(0));
        assert_eq!(target_row(0, 5, ListMove::First), Some(0));
        assert_eq!(target_row(0, 5, ListMove::Last), Some(4));
        assert_eq!(target_row(4, 5, ListMove::Last), Some(4));

        // Out-of-range current clamps before stepping.
        assert_eq!(target_row(99, 5, ListMove::Next), Some(4));
        assert_eq!(target_row(99, 5, ListMove::Prev), Some(3));
    }
}
