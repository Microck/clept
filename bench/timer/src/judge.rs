//! When a list is drawn, judged from the pixels on the screen alone.
//!
//! The last frame shows the finished list. "Drawn" is the first frame that already looks like it and
//! goes on looking like it. A window that is up but still empty must not count, and an empty panel
//! already has most of its pixels right, as most of a list is plain ground. So the detail counts by
//! itself too: the pixels at the edge of a letter, an icon or a picture.

/// The screen at one moment, in shades of gray, row after row.
pub struct Frame {
    /// Since the key went down.
    pub ms: f64,
    pub gray: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub struct Drawn {
    /// The first frame with any part of the change in it. For people to read, no metric uses it.
    pub first_ms: f64,
    pub drawn_ms: f64,
    /// How many pixels differ from the screen before the key.
    pub changed: usize,
    /// How many of those are detail. An empty list has little.
    pub detail: usize,
    /// The middle of what changed.
    pub centre: (usize, usize),
}

/// Two shades further apart than this are different to the eye.
const DIFFERENT: u8 = 24;
/// Neighbours further apart than this are an edge.
const EDGE: u8 = 40;
/// A blinking text cursor or a clock changes fewer pixels than this.
pub const SMALL: usize = 500;
/// The part of the final picture that has to be there. Not all of it, for that same cursor.
const ENOUGH: f64 = 0.9;

pub fn difference(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > DIFFERENT).count()
}

/// None when nothing but a small change happened.
pub fn judge(before: &[u8], frames: &[Frame], width: usize) -> Option<Drawn> {
    let last = &frames.last()?.gray;
    let changed: Vec<usize> = (0..last.len()).filter(|&at| last[at].abs_diff(before[at]) > DIFFERENT).collect();
    if changed.len() < SMALL {
        return None;
    }
    let edge = |at: usize, other: usize| last[at].abs_diff(last[other]) > EDGE;
    let is_detail = |at: usize| (!at.is_multiple_of(width) && edge(at, at - 1)) || (at >= width && edge(at, at - width));
    let detail: Vec<usize> = changed.iter().copied().filter(|&at| is_detail(at)).collect();

    let there = |frame: &Frame, pixels: &[usize]| {
        let same = pixels.iter().filter(|&&at| frame.gray[at].abs_diff(last[at]) <= DIFFERENT).count();
        same as f64 >= pixels.len() as f64 * ENOUGH
    };
    let finished = |frame: &&Frame| there(frame, &changed) && there(frame, &detail);
    let drawn = frames.iter().rev().take_while(finished).last()?;
    let first = frames.iter().find(|frame| difference(&frame.gray, before) >= SMALL)?;

    let mut columns: Vec<usize> = changed.iter().map(|at| at % width).collect();
    let middle = columns.len() / 2;
    let column = *columns.select_nth_unstable(middle).1;
    Some(Drawn {
        first_ms: first.ms,
        drawn_ms: drawn.ms,
        changed: changed.len(),
        detail: detail.len(),
        centre: (column, changed[middle] / width),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 200;
    const GROUND: u8 = 128;

    fn screen() -> Vec<u8> {
        vec![GROUND; WIDTH * 100]
    }

    /// A white panel of 100 by 60 pixels at (50, 20). Every other column of its rows of text is
    /// `ink`; without ink it is empty.
    fn panel(ink: Option<u8>, rows: usize) -> Vec<u8> {
        let mut gray = screen();
        for y in 20..80 {
            for x in 50..150 {
                let text = y % 10 < 5 && (y - 20) / 10 < rows && x % 2 == 0;
                gray[y * WIDTH + x] = ink.filter(|_| text).unwrap_or(255);
            }
        }
        gray
    }

    fn frame(ms: f64, gray: Vec<u8>) -> Frame {
        Frame { ms, gray }
    }

    fn times(before: &[u8], frames: &[Frame]) -> Option<(f64, f64)> {
        judge(before, frames, WIDTH).map(|drawn| (drawn.first_ms, drawn.drawn_ms))
    }

    #[test]
    fn a_list_shown_whole_counts_at_once() {
        assert_eq!(times(&screen(), &[frame(16.0, panel(Some(0), 6))]), Some((16.0, 16.0)));
    }

    #[test]
    fn an_empty_panel_is_not_a_list_yet() {
        let frames = [frame(16.0, panel(None, 0)), frame(120.0, panel(Some(0), 6))];
        assert_eq!(times(&screen(), &frames), Some((16.0, 120.0)));
    }

    #[test]
    fn half_the_rows_are_not_the_list() {
        let frames = [frame(16.0, panel(Some(0), 3)), frame(50.0, panel(Some(0), 6))];
        assert_eq!(times(&screen(), &frames), Some((16.0, 50.0)));
    }

    #[test]
    fn text_that_fades_in_counts_once_it_can_be_read() {
        let shades = [200, 120, 60, 10, 0];
        let frames: Vec<Frame> = (1..).zip(shades).map(|(at, ink)| frame(at as f64 * 16.0, panel(Some(ink), 6))).collect();
        assert_eq!(times(&screen(), &frames), Some((16.0, 64.0)));
    }

    #[test]
    fn a_list_that_comes_and_goes_counts_when_it_stays() {
        let frames = [frame(16.0, panel(Some(0), 6)), frame(32.0, screen()), frame(48.0, panel(Some(0), 6))];
        assert_eq!(times(&screen(), &frames), Some((16.0, 48.0)));
    }

    #[test]
    fn a_blinking_cursor_is_no_change_and_does_not_delay_a_list() {
        let blink = |mut gray: Vec<u8>| {
            (0..20).for_each(|y| gray[y * WIDTH] = 0);
            gray
        };
        assert_eq!(times(&screen(), &[frame(16.0, blink(screen()))]), None);
        let frames = [frame(16.0, panel(Some(0), 6)), frame(530.0, blink(panel(Some(0), 6)))];
        assert_eq!(times(&screen(), &frames), Some((16.0, 16.0)));
    }

    #[test]
    fn nothing_is_nothing() {
        assert_eq!(times(&screen(), &[]), None);
    }

    #[test]
    fn a_search_counts_when_the_old_rows_are_gone() {
        // The new row is drawn first and the old ones below it are wiped after that. The row alone is
        // too small a change to be the first one.
        let old = panel(Some(60), 6);
        let done = panel(Some(0), 1);
        let mut both = old.clone();
        both[20 * WIDTH..30 * WIDTH].copy_from_slice(&done[20 * WIDTH..30 * WIDTH]);
        assert_eq!(times(&old, &[frame(10.0, both), frame(40.0, done)]), Some((40.0, 40.0)));
    }

    #[test]
    fn the_centre_is_inside_the_list() {
        let drawn = judge(&screen(), &[frame(16.0, panel(Some(0), 6))], WIDTH).unwrap();
        assert!((90..110).contains(&drawn.centre.0) && (40..60).contains(&drawn.centre.1), "{drawn:?}");
        assert!(drawn.detail > SMALL, "{drawn:?}");
    }
}
