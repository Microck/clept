//! Where the user types: at the text cursor of the program in front, or else at the mouse pointer. The
//! window opens the list there (window/src/main.rs).
//!
//! Clept's input method (palette/) knows the text cursor. Accessibility would tell it too, but only with
//! the permission to control the whole Mac, and it is slower and wrong more often.

use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use clept::palette::{Answer, Request, ask as ask_palette};
use clept::picker::Spot;
use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use objc2::rc::autoreleasepool;
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{CGDisplayBounds, CGEvent, CGMainDisplayID, CGRectContainsPoint};

use super::{identifier, is_open};

/// The longest that a program can keep the user waiting. Then the list opens at the pointer. An answer
/// takes 1 to 8 ms, and longer only when the program hangs or the Mac is so busy that the list is late
/// anyway. In the wrong place it would disturb more than a little later.
const PATIENCE: Duration = Duration::from_millis(100);

/// An answer that may still be on its way.
pub struct Asked {
    since: Instant,
    answer: Receiver<Option<Spot>>,
}

/// Has to happen before Clept takes the keyboard, as the text cursor is gone then.
pub fn ask() -> Asked {
    let since = Instant::now();
    let (say, answer) = channel();
    let queue = DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(DispatchQoS::UserInteractive));
    queue.exec_async(move || {
        let _ = say.send(autoreleasepool(|_| find()));
    });
    Asked { since, answer }
}

impl Asked {
    /// Waits no longer than PATIENCE since the question.
    pub fn spot(self) -> Spot {
        let left = PATIENCE.saturating_sub(self.since.elapsed());
        self.answer.recv_timeout(left).ok().flatten().unwrap_or_else(pointer)
    }
}

pub fn pointer() -> Spot {
    let at = CGEvent::location(CGEvent::new(None).as_deref());
    Spot { x: at.x as i32, top: at.y as i32, bottom: at.y as i32 }
}

fn find() -> Option<Spot> {
    let Ok(Answer::Cursor { program, at: [left, bottom, _, height] }) = ask_palette(&Request::Where, PATIENCE) else {
        return None;
    };
    // AppKit counts from the bottom of the main screen, and everything else from its top.
    let screen = CGDisplayBounds(CGMainDisplayID()).size.height;
    let (top, bottom) = (screen - bottom - height, screen - bottom);
    let middle = CGPoint::new(left, (top + bottom) / 2.0);
    // Programs that do not know answer with nothing, and Finder with a place where it has no window.
    // Something this tall is a whole selection.
    let plausible = (4.0..=200.0).contains(&height)
        && is_open(|process, _, window| CGRectContainsPoint(window, middle) && identifier(process).as_deref() == Some(&program));
    plausible.then_some(Spot { x: left as i32, top: top as i32, bottom: bottom as i32 })
}
