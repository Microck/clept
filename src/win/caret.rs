//! Where the user types: at the text cursor of the program in front, or else at the mouse pointer. The
//! window opens the list there (window/src/main.rs).
//!
//! Windows has no single way to ask for a text cursor. Most programs have the old system caret,
//! browsers tell only accessibility, and some of Windows' own programs tell only UI Automation. The
//! places and times of each are in docs/build-record.md.

use std::ffi::c_void;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{LazyLock, Once};
use std::time::{Duration, Instant};

use clept::picker::Spot;
// windows-sys has only the functions of Windows, and these are objects.
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoIncrementMTAUsage};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::core::{BOOL, Interface};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{file_name, program_of};
use crate::tray::at_cursor;

/// The longest that a program can keep the user waiting. Then the list opens at the pointer.
const PATIENCE: Duration = Duration::from_millis(40);
/// For a program that tells only where the line starts. At 100% scaling.
const LINE: i32 = 20;

/// The windows of Chrome, Firefox and every program built on them. These get a text cursor ready for
/// others only when somebody first asks, and that can take longer than PATIENCE.
const SLOW_AT_FIRST: [&str; 2] = ["Chrome_WidgetWin_1", "MozillaWindowClass"];
/// After such a window came forward. By then the keyboard is in the field where the user will type.
const SETTLED: Duration = Duration::from_millis(200);

/// The programs that are asked through UI Automation, as nothing else works there. Never add a browser:
/// Firefox stops for a second and gives worse answers afterwards. Others also took up to a second.
const AUTOMATION: [&str; 6] = ["explorer", "SearchApp", "SearchHost", "StartMenuExperienceHost", "SystemSettings", "WindowsTerminal"];

/// An answer that may still be on its way.
pub enum Asked {
    Here(Spot),
    Waiting(Instant, Receiver<Option<Spot>>),
}

/// Asks each browser once when it comes forward and drops the answer, so that the one the user waits
/// for comes in time. The thread that calls this has to handle messages.
pub fn ask_browsers_early() {
    unsafe extern "system" fn came_forward(_: HWINEVENTHOOK, _: u32, front: windows::Win32::Foundation::HWND, _: i32, _: i32, _: u32, _: u32) {
        let mut class = [0u16; 32];
        let length = unsafe { GetClassNameW(front.0, class.as_mut_ptr(), class.len() as i32) };
        let class = String::from_utf16_lossy(&class[..length as usize]);
        if SLOW_AT_FIRST.contains(&class.as_str()) && at_cursor() {
            let front = front.0 as isize;
            std::thread::spawn(move || {
                std::thread::sleep(SETTLED);
                let front = front as HWND;
                if let (focus, None) = system_caret(front) {
                    assisted_caret(front, focus);
                }
            });
        }
    }
    // From now until Clept ends.
    unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(came_forward), 0, 0, WINEVENT_OUTOFCONTEXT) };
}

/// Ask before Clept takes the keyboard. Windows already has a system caret's coordinates.
/// Only calls into another program's accessibility provider can hang.
pub fn ask(front: HWND) -> Asked {
    let since = Instant::now();
    let (focus, caret) = system_caret(front);
    if let Some(spot) = caret {
        return Asked::Here(spot);
    }
    let (say, answer) = channel();
    let (front, focus) = (front as isize, focus as isize);
    std::thread::spawn(move || say.send(assisted_caret(front as HWND, focus as HWND)));
    Asked::Waiting(since, answer)
}

impl Asked {
    /// Waits no longer than PATIENCE since the question.
    pub fn spot(self) -> Spot {
        match self {
            Self::Here(spot) => spot,
            Self::Waiting(since, answer) => {
                #[cfg(windows)]
                clept::stamp("waiting");
                let left = PATIENCE.saturating_sub(since.elapsed());
                answer.recv_timeout(left).ok().flatten().unwrap_or_else(pointer)
            }
        }
    }
}

pub fn pointer() -> Spot {
    let mut at = POINT::default();
    unsafe { GetCursorPos(&mut at) };
    Spot { x: at.x, top: at.y, bottom: at.y }
}

fn middle(spot: Spot) -> POINT {
    POINT { x: spot.x, y: (spot.top + spot.bottom) / 2 }
}

/// None when the text cursor of a program in the window `front` cannot be there.
fn spot_at(at: RECT, front: HWND) -> Option<Spot> {
    let mut window = RECT::default();
    let dpi = unsafe {
        if GetWindowRect(front, &mut window) == 0 {
            return None;
        }
        let dpi = GetDpiForWindow(front) as i32;
        if dpi > 0 { dpi } else { 96 }
    };
    // Qt gives a cursor of two pixels, and so do some fields while text is selected.
    let bottom = if at.bottom.saturating_sub(at.top) > 2 {
        at.bottom
    } else {
        at.top.saturating_add(LINE * dpi / 96)
    };
    let spot = Spot { x: at.left, top: at.top, bottom };
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let seen = unsafe {
        let screen = MonitorFromPoint(middle(spot), MONITOR_DEFAULTTONULL);
        !screen.is_null() && PtInRect(&window, middle(spot)) != 0 && GetMonitorInfoW(screen, &mut info) != 0
    };
    // Something this tall is a whole selection, or a whole field.
    (at.bottom > at.top
        && bottom.saturating_sub(at.top) < info.rcWork.bottom.saturating_sub(info.rcWork.top) / 3
        && seen)
        .then_some(spot)
}

fn assisted_caret(front: HWND, focus: HWND) -> Option<Spot> {
    #[cfg(windows)]
    clept::stamp("assist");
    // These need COM, and this is all it takes for every thread from now on.
    static COM: Once = Once::new();
    COM.call_once(|| _ = unsafe { CoIncrementMTAUsage() });
    let spot = |at: RECT| spot_at(at, front);
    accessible_caret(focus).and_then(spot).or_else(|| {
        let program = file_name(&program_of(focus)?);
        AUTOMATION.iter().any(|name| name.eq_ignore_ascii_case(&program)).then(automation_caret)?.and_then(spot)
    })
}

/// The window with the keyboard, and the caret that Windows itself draws, if it has one.
fn system_caret(front: HWND) -> (HWND, Option<Spot>) {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe {
        // Windows enlarges programs that know nothing of scaling, so their places are not in pixels.
        let mine = SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(front));
        // 0 is the thread in front. A console's window names the thread of the program inside it, which
        // has no caret.
        let found = GetGUIThreadInfo(0, &mut info) != 0;
        let caret = if found && !info.hwndCaret.is_null() {
            let RECT { left, top, right, bottom } = info.rcCaret;
            let mut corners = [POINT { x: left, y: top }, POINT { x: right, y: bottom }];
            for corner in &mut corners {
                ClientToScreen(info.hwndCaret, corner);
                // Fails in any other context than that of the window.
                LogicalToPhysicalPointForPerMonitorDPI(info.hwndCaret, corner);
            }
            let [from, to] = corners;
            Some(RECT { left: from.x, top: from.y, right: to.x, bottom: to.y })
        } else {
            None
        };
        if !mine.is_null() {
            SetThreadDpiAwarenessContext(mine);
        }
        let focus = if !found || info.hwndFocus.is_null() { front } else { info.hwndFocus };
        (focus, caret.and_then(|at| spot_at(at, front)))
    }
}

/// The caret that a program draws itself and tells screen readers. One that says it is invisible is
/// still at the right place.
fn accessible_caret(focus: HWND) -> Option<RECT> {
    let mut found: *mut c_void = std::ptr::null_mut();
    let (mut left, mut top, mut width, mut height) = (0, 0, 0, 0);
    unsafe {
        let window = windows::Win32::Foundation::HWND(focus);
        AccessibleObjectFromWindow(window, OBJID_CARET as u32, &IAccessible::IID, &mut found).ok()?;
        if found.is_null() {
            return None;
        }
        IAccessible::from_raw(found).accLocation(&mut left, &mut top, &mut width, &mut height, &VARIANT::from(0)).ok()?;
    }
    Some(RECT { left, top, right: left.saturating_add(width), bottom: top.saturating_add(height) })
}

fn automation_caret() -> Option<RECT> {
    struct Automation(Option<IUIAutomation>);
    // Any thread may use it, as COM was started for all of them together.
    unsafe impl Send for Automation {}
    unsafe impl Sync for Automation {}
    // Kept, as making it takes longer than asking.
    static AUTOMATION: LazyLock<Automation> =
        LazyLock::new(|| Automation(unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }.ok()));
    unsafe {
        let focus = AUTOMATION.0.as_ref()?.GetFocusedElement().ok()?;
        let caret = || focus.GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)?.GetCaretRange(&mut BOOL::default());
        let selection = || focus.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)?.GetSelection()?.GetElement(0);
        let range = caret().or_else(|_| selection()).ok()?;
        // Often there is no place for a cursor between two letters, but there is for a letter beside it.
        let beside = |end, by| {
            let wider = range.Clone().ok()?;
            wider.MoveEndpointByUnit(end, TextUnit_Character, by).ok()?;
            lines(&wider)
        };
        lines(&range)
            .or_else(|| beside(TextPatternRangeEndpoint_End, 1))
            .and_then(|lines| lines.first().copied())
            .or_else(|| {
                let before = *beside(TextPatternRangeEndpoint_Start, -1)?.last()?;
                Some(RECT { left: before.right, ..before })
            })
    }
}

/// Where each line of a text is. None when it is nowhere.
fn lines(text: &IUIAutomationTextRange) -> Option<Vec<RECT>> {
    unsafe {
        let array = text.GetBoundingRectangles().ok()?;
        if array.is_null() {
            return None;
        }
        // Four numbers for each: left, top, width and height.
        let count = match (SafeArrayGetLBound(array, 1), SafeArrayGetUBound(array, 1)) {
            (Ok(first), Ok(last)) if last >= first => usize::try_from(last as i64 - first as i64 + 1).unwrap_or(0),
            _ => 0,
        };
        let mut numbers: *mut c_void = std::ptr::null_mut();
        let mut lines = Vec::new();
        if count > 0 && SafeArrayAccessData(array, &mut numbers).is_ok() {
            if !numbers.is_null() {
                let numbers = std::slice::from_raw_parts(numbers as *const f64, count);
                lines.extend(numbers.as_chunks().0.iter().map(|&[left, top, width, height]| {
                    let pixel = |edge: f64| edge.round() as i32;
                    RECT { left: pixel(left), top: pixel(top), right: pixel(left + width), bottom: pixel(top + height) }
                }));
            }
            _ = SafeArrayUnaccessData(array);
        }
        _ = SafeArrayDestroy(array);
        (!lines.is_empty()).then_some(lines)
    }
}
