//! Native AppKit + CoreText + CoreGraphics history list and settings windows for the macOS
//! picker process (`clept picker`).
//!
//! Runs as a separate short-lived process spawned by the menu bar tray (`src/picker.rs`). Drawing
//! directly with CoreGraphics and CoreText avoids loading AppKit's `UIFoundation` text layout
//! stack (`NSStringDrawing` / `NSLayoutManager`) on cold start while preserving every keyboard
//! shortcut, preview, overlay, and settings control.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::io::Write;
use std::ptr::null;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication,
    NSApplicationActivationPolicy, NSBackingStoreType, NSColor, NSEvent, NSEventModifierFlags,
    NSEventType, NSFloatingWindowLevel, NSNormalWindowLevel, NSPanel, NSPasteboard,
    NSPasteboardTypeString, NSResponder, NSScreen, NSView, NSWindow, NSWindowAnimationBehavior,
    NSWindowCollectionBehavior, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_core_foundation::{CGAffineTransform, CFData, CGPoint, CFRange, CGRect, CFRetained, CGSize};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGContext, CGDataProvider, CGImage,
    CGImageAlphaInfo,
};
use objc2_foundation::{NSArray, NSNotification, NSPoint, NSRect, NSSize, NSString};

use crate::color::{composite_over_srgb, parse_hex_color};
use crate::inspect::{self, InspectRequest, PreviewBody, PreviewOverlay};
use crate::picker::{Page, Panel, PreviewRequest, Spot, ToTray, ToWindow};
use crate::preview::Preview;
use crate::search::{KindFilter, match_ranges_utf16};
use crate::settings::{Hotkey, Program, SIZE_MIN, Settings};
use crate::store::{Change, Index, Kind, Row};

use super::{Interaction, find_graphics, hotkey, on_main, promote_thread};

const GAP: f64 = 4.0;
const MARGIN: f64 = 160.0;
const FIELD_HEIGHT: f64 = 51.0;
const ROW_HEIGHT: f64 = 34.0;
const PICTURE_ROW_HEIGHT: f64 = 64.0;
const SWATCH_SIZE: f64 = 14.0;
const PREVIEW: (f32, f32) = (160.0, 56.0);
const PREVIEW_ROOM: f32 = 560.0;

const KEY_A: u16 = 0;
const KEY_X: u16 = 7;
const KEY_C: u16 = 8;
const KEY_V: u16 = 9;
const KEY_W: u16 = 13;
const KEY_P: u16 = 35;
const KEY_RETURN: u16 = 36;
const KEY_COMMA: u16 = 43;
const KEY_TAB: u16 = 48;
const KEY_SPACE: u16 = 49;
const KEY_BACKSPACE: u16 = 51;
const KEY_ESCAPE: u16 = 53;
const KEY_F3: u16 = 99;
const KEY_HOME: u16 = 115;
const KEY_PAGE_UP: u16 = 116;
const KEY_DELETE: u16 = 117;
const KEY_END: u16 = 119;
const KEY_PAGE_DOWN: u16 = 121;
const KEY_LEFT: u16 = 123;
const KEY_RIGHT: u16 = 124;
const KEY_DOWN: u16 = 125;
const KEY_UP: u16 = 126;

const SETTINGS_WIDTH: f64 = 704.0;
const SETTINGS_HEIGHT: f64 = 496.0;
const ITEMS: [u64; 5] = [100, 500, 1000, 5000, 10_000];
const MEGABYTES: [u64; 4] = [50, 200, 1000, 5000];
const DAYS: [u64; 5] = [1, 7, 30, 90, 365];

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_CF_NUMBER_SINT32_TYPE: isize = 3;
const K_CT_FONT_UI_SYSTEM: u32 = 2;
const K_CT_FONT_UI_EMPHASIZED_SYSTEM: u32 = 3;
const K_CT_LINE_TRUNCATION_END: u32 = 1;
const K_CT_UNDERLINE_STYLE_SINGLE: i32 = 1;

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontAttributeName: *const c_void;
    static kCTForegroundColorAttributeName: *const c_void;
    static kCTUnderlineStyleAttributeName: *const c_void;
    fn CTFontCreateUIFontForLanguage(
        ui_type: u32,
        size: f64,
        language: *const c_void,
    ) -> *const c_void;
    fn CTLineCreateWithAttributedString(attr_string: *const c_void) -> *const c_void;
    fn CTLineCreateTruncatedLine(
        line: *const c_void,
        width: f64,
        truncation_type: u32,
        truncation_token: *const c_void,
    ) -> *const c_void;
    fn CTLineDraw(line: *const c_void, context: *const CGContext);
    fn CTLineGetTypographicBounds(
        line: *const c_void,
        ascent: *mut f64,
        descent: *mut f64,
        leading: *mut f64,
    ) -> f64;
    fn CTTypesetterCreateWithAttributedString(string: *const c_void) -> *const c_void;
    fn CTTypesetterSuggestLineBreak(
        typesetter: *const c_void,
        start_index: isize,
        width: f64,
    ) -> isize;
    fn CTTypesetterSuggestClusterBreak(
        typesetter: *const c_void,
        start_index: isize,
        width: f64,
    ) -> isize;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    static kCFPreferencesAnyApplication: *const c_void;
    fn CFDictionaryCreate(
        allocator: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> *const c_void;
    fn CFAttributedStringCreate(
        allocator: *const c_void,
        str_: *const c_void,
        attributes: *const c_void,
    ) -> *const c_void;
    fn CFAttributedStringCreateMutableCopy(
        allocator: *const c_void,
        max_length: isize,
        a_str: *const c_void,
    ) -> *const c_void;
    fn CFAttributedStringSetAttribute(
        a_str: *const c_void,
        range: CFRange,
        attr_name: *const c_void,
        value: *const c_void,
    );
    fn CFNumberCreate(
        allocator: *const c_void,
        the_type: isize,
        value_ptr: *const c_void,
    ) -> *const c_void;
    fn CFStringCreateWithBytes(
        allocator: *const c_void,
        bytes: *const u8,
        num_bytes: isize,
        encoding: u32,
        is_external_representation: u8,
    ) -> *const c_void;
    fn CFPreferencesCopyAppValue(
        key: *const c_void,
        application_id: *const c_void,
    ) -> *const c_void;
    fn CFEqual(cf1: *const c_void, cf2: *const c_void) -> u8;
    fn CFRelease(cf: *const c_void);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorCreateSRGB(red: f64, green: f64, blue: f64, alpha: f64) -> *const c_void;
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *const CGColorSpace,
        bitmap_info: u32,
    ) -> *const CGContext;
    fn CGBitmapContextCreateImage(context: *const CGContext) -> *const c_void;
}

const K_CG_BITMAP_BGRA_OPAQUE: u32 = 0x2000 | CGImageAlphaInfo::NoneSkipFirst.0;

static STDOUT: Mutex<()> = Mutex::new(());
static INBOX: Mutex<VecDeque<ToWindow>> = Mutex::new(VecDeque::new());
static INITIAL_READY: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
static QUITTING: AtomicBool = AtomicBool::new(false);

thread_local! {
    static HOST: RefCell<Option<Rc<Ui>>> = const { RefCell::new(None) };
}

fn lock<T>(what: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

fn tell(message: ToTray) {
    let _guard = lock(&STDOUT);
    let mut out = std::io::stdout().lock();
    let _ = message.send(&mut out);
    let _ = out.flush();
}

fn flush_transaction() {
    if let Some(cls) = AnyClass::get(c"CATransaction") {
        let (): () = unsafe { msg_send![cls, flush] };
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn age_bucket(time: u64, now: u64) -> u64 {
    let secs = now.saturating_sub(time) / 1000;
    if secs < 60 {
        0
    } else if secs < 3600 {
        1 + secs / 60
    } else if secs < 86_400 {
        100 + secs / 3600
    } else {
        1_000 + secs / 86_400
    }
}

fn format_age(time: u64, now: u64) -> String {
    let secs = now.saturating_sub(time) / 1000;
    if secs < 60 {
        "now".into()
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

#[derive(Clone, Copy)]
struct Rgba(f64, f64, f64, f64);

fn hex_rgba(hex: u32, alpha: f64) -> Rgba {
    Rgba(
        f64::from((hex >> 16) & 0xff) / 255.0,
        f64::from((hex >> 8) & 0xff) / 255.0,
        f64::from(hex & 0xff) / 255.0,
        alpha,
    )
}

fn srgb_rgba([r, g, b]: [u8; 3]) -> Rgba {
    Rgba(f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0, 1.0)
}

struct CfColor(*const c_void);

impl CfColor {
    fn new(c: Rgba) -> Self {
        Self(unsafe { CGColorCreateSRGB(c.0, c.1, c.2, c.3) })
    }
}

impl Drop for CfColor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

struct Theme {
    ground: Rgba,
    ground_srgb: [u8; 3],
    stripe: Rgba,
    raised: Rgba,
    edge: Rgba,
    line: Rgba,
    subtle: Rgba,
    accent: Rgba,
    accent_fill: Rgba,
    chip_bg: Rgba,
    picked: Rgba,
    on_picked: Rgba,
    dim: Rgba,
    // Pre-built CGColors for CoreText attributes
    text_cg: CfColor,
    subtle_cg: CfColor,
    quiet_cg: CfColor,
    problem_cg: CfColor,
    accent_cg: CfColor,
    chip_ink_cg: CfColor,
    picked_cg: CfColor,
    on_picked_cg: CfColor,
    on_picked_quiet_cg: CfColor,
}

impl Theme {
    fn new(dark: bool) -> Self {
        let of = |d: u32, l: u32| hex_rgba(if dark { d } else { l }, 1.0);
        let text = of(0xfafafa, 0x18181b);
        let subtle = of(0xababb4, 0x45454d);
        let quiet = of(0x9696a0, 0x5c5c66);
        let problem = of(0xff8a8a, 0xc42b1c);
        let accent = of(0x5dcbd1, 0x02787d);
        // Darker teal ink on the tinted chip surface keeps light-mode contrast above WCAG AA (6.23:1).
        let chip_ink = of(0x5dcbd1, 0x016064);
        let picked = hex_rgba(0x02787d, 1.0);
        let on_picked = hex_rgba(0xffffff, 1.0);
        let on_picked_quiet = hex_rgba(0xffffff, 0.9);
        let ground_srgb = if dark { [0x17, 0x17, 0x19] } else { [0xff, 0xff, 0xff] };
        Self {
            ground: srgb_rgba(ground_srgb),
            ground_srgb,
            stripe: of(0x1e1e21, 0xf6f5f7),
            raised: of(0x2a2a2e, 0xf1eff2),
            edge: hex_rgba(0x80808a, 0.25),
            line: of(0x2a2a2e, 0xe4e1e5),
            subtle,
            accent,
            accent_fill: hex_rgba(if dark { 0x5dcbd1 } else { 0x02787d }, 0.24),
            chip_bg: hex_rgba(if dark { 0x5dcbd1 } else { 0x02787d }, if dark { 0.16 } else { 0.12 }),
            picked,
            on_picked,
            dim: hex_rgba(0x000000, if dark { 0.52 } else { 0.30 }),
            text_cg: CfColor::new(text),
            subtle_cg: CfColor::new(subtle),
            quiet_cg: CfColor::new(quiet),
            problem_cg: CfColor::new(problem),
            accent_cg: CfColor::new(accent),
            chip_ink_cg: CfColor::new(chip_ink),
            picked_cg: CfColor::new(picked),
            on_picked_cg: CfColor::new(on_picked),
            on_picked_quiet_cg: CfColor::new(on_picked_quiet),
        }
    }
}

struct Fonts {
    field: *const c_void,
    row: *const c_void,
    row_bold: *const c_void,
    small: *const c_void,
    badge: *const c_void,
    underline_single: *const c_void,
}

// Apple documents CTFontRef and CFNumberRef as immutable and thread-safe across queues/threads.
unsafe impl Send for Fonts {}
unsafe impl Sync for Fonts {}

impl Fonts {
    fn new() -> Self {
        unsafe {
            let single = K_CT_UNDERLINE_STYLE_SINGLE;
            Self {
                field: CTFontCreateUIFontForLanguage(K_CT_FONT_UI_SYSTEM, 16.0, null()),
                row: CTFontCreateUIFontForLanguage(K_CT_FONT_UI_SYSTEM, 14.0, null()),
                row_bold: CTFontCreateUIFontForLanguage(K_CT_FONT_UI_EMPHASIZED_SYSTEM, 14.0, null()),
                small: CTFontCreateUIFontForLanguage(K_CT_FONT_UI_SYSTEM, 12.0, null()),
                badge: CTFontCreateUIFontForLanguage(K_CT_FONT_UI_EMPHASIZED_SYSTEM, 11.0, null()),
                underline_single: CFNumberCreate(
                    null(),
                    K_CF_NUMBER_SINT32_TYPE,
                    (&raw const single).cast::<c_void>(),
                ),
            }
        }
    }
}

fn system_is_dark() -> bool {
    unsafe {
        let key = CFStringCreateWithBytes(
            null(),
            b"AppleInterfaceStyle".as_ptr(),
            19,
            K_CF_STRING_ENCODING_UTF8,
            0,
        );
        if key.is_null() {
            return false;
        }
        let val = CFPreferencesCopyAppValue(key, kCFPreferencesAnyApplication);
        CFRelease(key);
        if val.is_null() {
            return false;
        }
        let dark = CFStringCreateWithBytes(
            null(),
            b"Dark".as_ptr(),
            4,
            K_CF_STRING_ENCODING_UTF8,
            0,
        );
        let matched = !dark.is_null() && CFEqual(val, dark) != 0;
        if !dark.is_null() {
            CFRelease(dark);
        }
        CFRelease(val);
        matched
    }
}

struct PreRenderedFrame {
    image: *const c_void,
    w: f64,
    h: f64,
    scale_bits: u32,
    dark: bool,
    stripes: bool,
    pins_on_top: bool,
    count: usize,
    first_hash: u64,
}

// Apple documents CGImageRef as immutable and thread-safe across threads.
unsafe impl Send for PreRenderedFrame {}

impl Drop for PreRenderedFrame {
    fn drop(&mut self) {
        if !self.image.is_null() {
            unsafe { CFRelease(self.image) };
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for ptr in [self.field, self.row, self.small, self.badge] {
            if !ptr.is_null() {
                unsafe { CFRelease(ptr) };
            }
        }
    }
}

fn ns_color(c: Rgba) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(c.0, c.1, c.2, c.3)
}

fn window_is_dark(window: &NSWindow) -> bool {
    let appearance = window.effectiveAppearance();
    let names = NSArray::from_slice(&[unsafe { NSAppearanceNameAqua }, unsafe { NSAppearanceNameDarkAqua }]);
    appearance
        .bestMatchFromAppearancesWithNames(&names)
        .is_some_and(|matched| &*matched == unsafe { NSAppearanceNameDarkAqua })
}

struct Asked {
    request: PreviewRequest,
    image: Option<(CFRetained<CGImage>, (u32, u32))>,
}

fn make_cg_image(preview: Preview) -> Option<(CFRetained<CGImage>, (u32, u32))> {
    let (w, h) = preview.size;
    if w == 0 || h == 0 {
        return None;
    }
    let bytes_per_row = (w as usize).checked_mul(4)?;
    if preview.rgba.len() < bytes_per_row.checked_mul(h as usize)? {
        return None;
    }
    let data = CFData::from_bytes(&preview.rgba);
    let provider = CGDataProvider::with_cf_data(Some(&data))?;
    let space = CGColorSpace::new_device_rgb()?;
    let info = CGBitmapInfo(CGImageAlphaInfo::Last.0);
    let image = unsafe {
        CGImage::new(
            w as usize,
            h as usize,
            8,
            32,
            bytes_per_row,
            Some(&space),
            info,
            Some(&provider),
            null(),
            true,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }?;
    Some((image, (w, h)))
}

const PREVIEW_LINE_HEIGHT: f64 = 18.0;

struct MacPreview {
    overlay: PreviewOverlay<(CFRetained<CGImage>, (u32, u32))>,
    scroll_y: f64,
    lines: Vec<std::ops::Range<usize>>,
    layout_width: f64,
}

impl MacPreview {
    fn loading(hash: u64, kind: Kind) -> Self {
        Self {
            overlay: PreviewOverlay::loading(hash, kind),
            scroll_y: 0.0,
            lines: Vec::new(),
            layout_width: 0.0,
        }
    }

    fn ensure_lines(&mut self, font: *const c_void, max_w: f64) {
        let PreviewBody::Text { content, .. } = &self.overlay.body else {
            self.lines.clear();
            self.layout_width = 0.0;
            return;
        };
        if self.layout_width > 0.0 && (self.layout_width - max_w).abs() <= 0.5 {
            return;
        }
        self.lines = wrap_ct_lines(content, font, max_w);
        self.layout_width = max_w;
    }

    fn max_scroll(&self, card_h: f64) -> f64 {
        let PreviewBody::Text { truncation_note, .. } = &self.overlay.body else {
            return 0.0;
        };
        let mut total_lines = self.lines.len();
        if truncation_note.is_some() {
            total_lines += 2;
        }
        (total_lines as f64 * PREVIEW_LINE_HEIGHT - preview_body_height(card_h)).max(0.0)
    }
}

enum Over {
    Shortcuts,
    Delete {
        hashes: Vec<u64>,
        preview: Option<String>,
        pause: bool,
    },
    Preview(MacPreview),
}

fn preview_card_rect(w: f64, h: f64) -> (f64, f64, f64, f64) {
    let (cw, ch) = inspect::overlay_size((w as f32, h as f32));
    let (card_w, card_h) = (f64::from(cw), f64::from(ch));
    (((w - card_w) / 2.0).floor(), ((h - card_h) / 2.0).floor(), card_w, card_h)
}

fn preview_text_width(card_w: f64) -> f64 {
    (card_w - 40.0).max(40.0)
}

fn preview_body_height(card_h: f64) -> f64 {
    // Header (40) + dividers (2) + footer (30) + top/bottom body padding (16).
    (card_h - 88.0).max(40.0)
}

#[derive(Default)]
struct DeletePause(Option<Instant>);

impl DeletePause {
    const LENGTH: Duration = Duration::from_secs(10 * 60);

    fn start(&mut self, now: Instant) {
        self.0 = Some(now + Self::LENGTH);
    }

    fn runs(&self, now: Instant) -> bool {
        self.0.is_some_and(|end| now < end)
    }

    fn remaining(&self, now: Instant) -> Duration {
        self.0.map_or(Duration::ZERO, |end| end.saturating_duration_since(now))
    }
}

struct Idle {
    shows: u64,
    timer: Sender<(u64, Duration)>,
}

impl Idle {
    const KEEP: Duration = Duration::from_secs(15);

    fn start() -> Self {
        let (timer, ticks) = mpsc::channel();
        std::thread::spawn(move || {
            let mut next = Ok((0u64, Idle::KEEP));
            while let Ok((shows, delay)) = next {
                next = match ticks.recv_timeout(delay) {
                    Ok(reset) => Ok(reset),
                    Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => {
                        if !QUITTING.load(Ordering::Acquire) {
                            tell(ToTray::Idle(shows));
                        }
                        ticks.recv()
                    }
                };
            }
        });
        Self { shows: 0, timer }
    }

    fn hold(&mut self) {
        let _ = self.timer.send((self.shows, Duration::from_secs(86_400 * 365)));
    }

    fn rest(&mut self, pause: Duration) {
        let _ = self.timer.send((self.shows, Idle::KEEP.max(pause)));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Setting {
    Hotkey,
    ResetHotkey,
    AtCursor,
    Paste,
    Stripes,
    PinsOnTop,
    AskDelete,
    ResetSize,
    Items,
    Megabytes,
    Days,
    MemoryOnly,
    DeleteFromDisk,
    SkipPrivate,
    SkipSecrets,
    IgnorePrograms,
    Program(usize),
    OpenFile,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    Less,
    More,
    Press,
}

impl Setting {
    fn switch(self, settings: &mut Settings) -> Option<&mut bool> {
        match self {
            Setting::AtCursor => Some(&mut settings.at_cursor),
            Setting::Paste => Some(&mut settings.paste),
            Setting::Stripes => Some(&mut settings.stripes),
            Setting::PinsOnTop => Some(&mut settings.pins_on_top),
            Setting::AskDelete => Some(&mut settings.ask_delete),
            Setting::MemoryOnly => Some(&mut settings.memory_only),
            Setting::SkipPrivate => Some(&mut settings.skip_private),
            Setting::SkipSecrets => Some(&mut settings.skip_secrets),
            Setting::IgnorePrograms => Some(&mut settings.ignore_programs),
            _ => None,
        }
    }

    fn limit(self, settings: &mut Settings) -> Option<(&mut u64, &'static [u64])> {
        match self {
            Setting::Items => Some((&mut settings.items, &ITEMS)),
            Setting::Megabytes => Some((&mut settings.megabytes, &MEGABYTES)),
            Setting::Days => Some((&mut settings.days, &DAYS)),
            _ => None,
        }
    }
}

fn beside(value: u64, choices: &[u64]) -> (Option<u64>, Option<u64>) {
    let less = choices.iter().rev().find(|&&c| c < value).copied();
    let more = choices.iter().find(|&&c| c > value).copied();
    (less, more)
}

#[derive(Default)]
struct Query {
    text: String,
    cursor: usize,
    anchor: usize,
}

impl Query {
    fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.anchor = 0;
    }

    fn has_selection(&self) -> bool {
        self.cursor != self.anchor
    }

    fn selection_range(&self) -> std::ops::Range<usize> {
        let a = self.cursor.min(self.anchor);
        let b = self.cursor.max(self.anchor);
        a..b
    }

    fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
    }

    fn delete_selection(&mut self) -> bool {
        if !self.has_selection() {
            return false;
        }
        let range = self.selection_range();
        self.text.replace_range(range.clone(), "");
        self.cursor = range.start;
        self.anchor = range.start;
        true
    }

    fn insert(&mut self, s: &str) {
        let range = self.selection_range();
        self.text.replace_range(range.clone(), s);
        let end = range.start + s.len();
        self.cursor = end;
        self.anchor = end;
    }

    fn backspace(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let prev = self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(idx, _)| idx);
        self.text.replace_range(prev..self.cursor, "");
        self.cursor = prev;
        self.anchor = prev;
        true
    }

    fn move_left(&mut self, select: bool) {
        if !select && self.has_selection() {
            let start = self.selection_range().start;
            self.cursor = start;
            self.anchor = start;
            return;
        }
        if self.cursor > 0 {
            self.cursor = self.text[..self.cursor]
                .char_indices()
                .next_back()
                .map_or(0, |(idx, _)| idx);
        }
        if !select {
            self.anchor = self.cursor;
        }
    }

    fn move_right(&mut self, select: bool) {
        if !select && self.has_selection() {
            let end = self.selection_range().end;
            self.cursor = end;
            self.anchor = end;
            return;
        }
        if self.cursor < self.text.len()
            && let Some(ch) = self.text[self.cursor..].chars().next()
        {
            self.cursor += ch.len_utf8();
        }
        if !select {
            self.anchor = self.cursor;
        }
    }
}

struct CleanSurface {
    frame: NSRect,
    scale_bits: u32,
    dark: bool,
    found_version: u64,
    stripes: bool,
    pins_on_top: bool,
    ages: Vec<u64>,
}

struct PickerState {
    index: Index,
    query: Query,
    kind_filter: KindFilter,
    found_version: u64,
    picked: usize,
    scroll_y: f64,
    marked: Vec<u64>,
    removing: Vec<u64>,
    previews: Vec<Asked>,
    over: Option<Over>,
    size: (f64, f64),
    pause: DeletePause,
    panel: Panel,
    programs: Vec<Program>,
    settings_open: bool,
    settings_focus: Option<Setting>,
    settings_scroll: f64,
    recording: bool,
    confirming: bool,
    open: bool,
    into: i32,
    needs_full_list: bool,
    resizing_programmatically: bool,
    interaction: Option<Interaction>,
    idle: Idle,
    clean_surface: Option<CleanSurface>,
    row_tops: Vec<f64>,
    total_height: f64,
}

impl PickerState {
    fn new(launch: Interaction) -> Self {
        let def = Settings::default();
        Self {
            index: Index::default(),
            query: Query::default(),
            kind_filter: KindFilter::All,
            found_version: 0,
            picked: 0,
            scroll_y: 0.0,
            marked: Vec::new(),
            removing: Vec::new(),
            previews: Vec::new(),
            over: None,
            size: (f64::from(def.size.0), f64::from(def.size.1)),
            pause: DeletePause::default(),
            panel: Panel::default(),
            programs: Vec::new(),
            settings_open: false,
            settings_focus: None,
            settings_scroll: 0.0,
            recording: false,
            confirming: false,
            open: false,
            into: 0,
            needs_full_list: false,
            resizing_programmatically: false,
            interaction: Some(launch),
            idle: Idle::start(),
            clean_surface: None,
            row_tops: Vec::new(),
            total_height: 0.0,
        }
    }

    fn row_count(&self) -> usize {
        self.index.matches().len()
    }

    fn row(&self, at: usize) -> Row<'_> {
        self.index.row(self.index.matches()[at])
    }

    fn hash(&self, at: usize) -> u64 {
        self.index.hash(self.index.matches()[at])
    }

    fn row_height(&self, at: usize) -> f64 {
        if self.index.kind(self.index.matches()[at]) == Kind::Image {
            PICTURE_ROW_HEIGHT
        } else {
            ROW_HEIGHT
        }
    }

    fn rebuild_row_tops(&mut self) {
        let count = self.index.matches().len();
        self.row_tops.clear();
        self.row_tops.reserve(count);
        let mut y = 0.0;
        for &at in self.index.matches() {
            self.row_tops.push(y);
            y += if self.index.kind(at) == Kind::Image { PICTURE_ROW_HEIGHT } else { ROW_HEIGHT };
        }
        self.total_height = y;
    }

    fn list_viewport_height(&self) -> f64 {
        (self.size.1 - FIELD_HEIGHT - 1.0).max(0.0)
    }

    fn clamp_scroll(&mut self) {
        let max_scroll = (self.total_height - self.list_viewport_height()).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
    }

    fn ensure_picked_visible(&mut self) {
        let count = self.row_count();
        if count == 0 {
            self.scroll_y = 0.0;
            return;
        }
        self.picked = self.picked.min(count - 1);
        let top = self.row_tops[self.picked];
        let bottom = top + self.row_height(self.picked);
        let view_h = self.list_viewport_height();
        if top < self.scroll_y {
            self.scroll_y = top;
        } else if bottom > self.scroll_y + view_h {
            self.scroll_y = (bottom - view_h).max(0.0);
        }
        self.clamp_scroll();
    }

    fn first_visible_row(&self) -> usize {
        let pos = self.row_tops.partition_point(|&top| top <= self.scroll_y);
        pos.saturating_sub(1)
    }

    fn row_at_y(&self, list_y: f64) -> Option<usize> {
        let y = list_y + self.scroll_y;
        if y < 0.0 || y >= self.total_height || self.row_tops.is_empty() {
            return None;
        }
        let pos = self.row_tops.partition_point(|&top| top <= y);
        pos.checked_sub(1)
    }

    fn effective_kind(&self) -> KindFilter {
        self.kind_filter.effective(&self.query.text)
    }

    fn is_default_view(&self) -> bool {
        self.query.text.is_empty() && self.kind_filter == KindFilter::All
    }

    fn replace_query(&mut self, text: &str) {
        self.query.clear();
        if !text.is_empty() {
            self.query.insert(text);
        }
    }

    fn cycle_kind_filter(&mut self, forward: bool) {
        let (next, stripped) = self.kind_filter.cycled(&self.query.text, forward);
        if let Some(text) = stripped {
            self.replace_query(&text);
        }
        self.kind_filter = next;
        self.search();
    }

    fn clear_kind_filter(&mut self) -> bool {
        let Some(stripped) = self.kind_filter.cleared(&self.query.text) else {
            return false;
        };
        if let Some(text) = stripped {
            self.replace_query(&text);
        }
        self.kind_filter = KindFilter::All;
        self.search();
        true
    }

    fn search(&mut self) {
        self.index.filter_with(self.kind_filter, &self.query.text);
        self.found_version += 1;
        self.picked = 0;
        self.scroll_y = 0.0;
        self.rebuild_row_tops();
        self.clean_surface = None;
    }

    fn restore_highlight(&mut self, highlighted: Option<u64>) {
        self.rebuild_row_tops();
        let count = self.row_count();
        if !self.open {
            self.picked = 0;
            self.scroll_y = 0.0;
        } else if let Some(hash) = highlighted {
            if let Some(pos) = (0..count).find(|&i| self.hash(i) == hash) {
                self.picked = pos;
            } else {
                self.picked = self.picked.min(count.saturating_sub(1));
            }
            self.ensure_picked_visible();
        } else {
            self.picked = 0;
            self.scroll_y = 0.0;
        }
    }

    fn tracked_highlight(&self) -> Option<u64> {
        match &self.over {
            Some(Over::Preview(preview)) => Some(preview.overlay.hash),
            _ => (self.open && self.picked > 0 && self.picked < self.row_count()).then(|| self.hash(self.picked)),
        }
    }

    fn replace_list(&mut self, mut index: Index) {
        let highlighted = self.tracked_highlight();
        if !self.removing.is_empty() {
            let mut removing = self.removing.clone();
            removing.sort_unstable();
            index.retain(|hash| removing.binary_search(&hash).is_err());
        }
        if !self.open {
            self.query.clear();
            self.kind_filter = KindFilter::All;
        }
        index.set_pins_on_top(self.panel.settings.pins_on_top);
        index.filter_with(self.kind_filter, &self.query.text);
        self.index = index;
        self.found_version += 1;
        if !self.marked.is_empty() {
            let all = self.index.search("");
            self.marked.retain(|hash| all.iter().any(|&at| self.index.hash(at) == *hash));
        }
        self.restore_highlight(highlighted);
        self.clean_surface = None;
    }

    fn apply_pins_on_top(&mut self) {
        let pins_on_top = self.panel.settings.pins_on_top;
        if self.index.pins_on_top() == pins_on_top {
            return;
        }
        self.clean_surface = None;
        let highlighted = self.tracked_highlight();
        if !self.index.set_pins_on_top(pins_on_top) {
            return;
        }
        self.found_version += 1;
        self.restore_highlight(highlighted);
    }

    fn preview_request(&self, hash: u64, time: u64, pinned: bool, scale: f32) -> PreviewRequest {
        let side_by_side = (self.size.0 as f32 / PREVIEW_ROOM).floor().max(1.0);
        let fit = ((PREVIEW.0 * side_by_side * scale) as u32, (PREVIEW.1 * scale) as u32);
        PreviewRequest { hash, time, pinned, fit }
    }

    fn previews_max(&self) -> usize {
        ((self.size.1 / PICTURE_ROW_HEIGHT).ceil() as usize * 3).max(24)
    }

    fn preview_for(
        &mut self,
        hash: u64,
        time: u64,
        pinned: bool,
        scale: f32,
    ) -> Option<(CFRetained<CGImage>, (u32, u32))> {
        let request = self.preview_request(hash, time, pinned, scale);
        if let Some(pos) = self.previews.iter().position(|a| a.request.hash == hash)
            && self.previews[pos].request == request
        {
            return self.previews[pos].image.clone();
        }
        let existing = self
            .previews
            .iter()
            .position(|a| a.request.hash == hash)
            .and_then(|pos| self.previews.remove(pos).image);
        if self.previews.len() >= self.previews_max() {
            let evicted = self.previews.remove(0);
            tell(ToTray::CancelPreviews(vec![evicted.request.hash]));
        }
        self.previews.push(Asked { request, image: existing.clone() });
        tell(ToTray::Preview(request));
        existing
    }

    fn store_preview(&mut self, request: PreviewRequest, preview: Option<Preview>, preload: bool) -> bool {
        let decoded = preview.and_then(make_cg_image);
        if let Some(asked) = self.previews.iter_mut().find(|a| a.request == request) {
            asked.image = decoded;
            self.clean_surface = None;
            return true;
        }
        if preload {
            self.previews.retain(|a| a.request.hash != request.hash);
            if self.previews.len() >= self.previews_max() {
                let evicted = self.previews.remove(0);
                tell(ToTray::CancelPreviews(vec![evicted.request.hash]));
            }
            self.previews.push(Asked { request, image: decoded });
            self.clean_surface = None;
            return true;
        }
        false
    }

    fn first_page_ages(&self, now: u64) -> Vec<u64> {
        let mut out = Vec::new();
        let mut left = self.list_viewport_height();
        for &at in self.index.matches() {
            if left <= 0.0 {
                break;
            }
            let row = self.index.row(at);
            out.push(age_bucket(row.time, now));
            left -= if row.kind == Kind::Image { PICTURE_ROW_HEIGHT } else { ROW_HEIGHT };
        }
        out
    }

    fn all_first_page_previews_ready(&self, scale: f32) -> bool {
        let mut left = self.list_viewport_height();
        for &at in self.index.matches() {
            if left <= 0.0 {
                break;
            }
            let row = self.index.row(at);
            if row.kind == Kind::Image {
                let req = self.preview_request(row.hash, row.time, row.pinned, scale);
                if !self.previews.iter().any(|a| a.request == req && a.image.is_some()) {
                    return false;
                }
            }
            left -= if row.kind == Kind::Image { PICTURE_ROW_HEIGHT } else { ROW_HEIGHT };
        }
        true
    }

    fn record_clean_surface(&mut self, frame: NSRect, scale: f32, dark: bool) {
        if !self.open {
            return;
        }
        let clean = !self.needs_full_list
            && self.is_default_view()
            && self.picked == 0
            && self.scroll_y == 0.0
            && self.marked.is_empty()
            && self.over.is_none()
            && self.all_first_page_previews_ready(scale);
        self.clean_surface = clean.then(|| CleanSurface {
            frame,
            scale_bits: scale.to_bits(),
            dark,
            found_version: self.found_version,
            stripes: self.panel.settings.stripes,
            pins_on_top: self.panel.settings.pins_on_top,
            ages: self.first_page_ages(now_ms()),
        });
    }

    fn can_fast_reveal(&self, target: NSRect, scale: f32, dark: bool) -> Option<bool> {
        if self.needs_full_list {
            return None;
        }
        let clean = self.clean_surface.as_ref()?;
        if !self.is_default_view()
            || self.picked != 0
            || self.scroll_y != 0.0
            || !self.marked.is_empty()
            || self.over.is_some()
            || clean.found_version != self.found_version
            || clean.stripes != self.panel.settings.stripes
            || clean.pins_on_top != self.panel.settings.pins_on_top
            || clean.dark != dark
            || clean.scale_bits != scale.to_bits()
            || (clean.frame.size.width - target.size.width).abs() > 0.5
            || (clean.frame.size.height - target.size.height).abs() > 0.5
            || !self.all_first_page_previews_ready(scale)
            || clean.ages != self.first_page_ages(now_ms())
        {
            return None;
        }
        let moved = (clean.frame.origin.x - target.origin.x).abs() > 0.5
            || (clean.frame.origin.y - target.origin.y).abs() > 0.5;
        Some(moved)
    }

    fn order_programs(&mut self) {
        self.programs.clone_from(&self.panel.programs);
        self.programs.sort_by_key(|p| !self.panel.settings.chose(&p.file));
    }

    /// Matches the visible focus order in `window/src/settings.rs`.
    fn all_settings(&self) -> Vec<Setting> {
        use Setting::*;
        let mut all = Vec::new();
        if !self.panel.hotkey_by_desktop {
            all.push(Hotkey);
            if self.panel.settings.hotkey != Settings::default().hotkey {
                all.push(ResetHotkey);
            }
        }
        all.extend([AtCursor, Paste, Stripes, PinsOnTop, AskDelete]);
        if self.panel.settings.size != Settings::default().size {
            all.push(ResetSize);
        }
        all.extend([Items, Megabytes, Days, MemoryOnly]);
        if self.panel.left_on_disk > 0 {
            all.push(DeleteFromDisk);
        }
        all.extend([SkipPrivate, SkipSecrets, IgnorePrograms]);
        if self.panel.settings.ignore_programs {
            for i in 0..self.programs.len() {
                all.push(Program(i));
            }
        }
        all.push(OpenFile);
        all
    }

    fn stop_recording(&mut self) {
        if std::mem::take(&mut self.recording) {
            tell(ToTray::Recording(false));
        }
    }

    fn let_go_settings(&mut self) {
        self.confirming = false;
        self.stop_recording();
    }

    fn turn_setting(&mut self, setting: Setting, turn: Turn) {
        let confirmed = self.confirming && setting == Setting::DeleteFromDisk && turn == Turn::Press;
        self.let_go_settings();
        let settings = &mut self.panel.settings;
        let turned = |on: bool| if turn == Turn::Press { !on } else { turn == Turn::More };
        if let Some(on) = setting.switch(settings) {
            *on = turned(*on);
            match setting {
                Setting::AskDelete => self.pause = DeletePause::default(),
                Setting::IgnorePrograms => self.order_programs(),
                Setting::PinsOnTop => self.apply_pins_on_top(),
                _ => {}
            }
        } else if let Some((value, choices)) = setting.limit(settings) {
            let (less, more) = beside(*value, choices);
            *value = match turn {
                Turn::Less => less.unwrap_or(*value),
                Turn::More => more.unwrap_or(*value),
                Turn::Press => more.unwrap_or(choices[0]),
            };
        } else if let Setting::Program(at) = setting {
            if let Some(program) = self.programs.get(at) {
                let ignored = settings.chose(&program.file);
                settings.ignored.retain(|other| !other.file.eq_ignore_ascii_case(&program.file));
                if turned(ignored) {
                    settings.ignored.push(program.clone());
                }
            }
        } else if turn != Turn::Press {
            return;
        } else {
            match setting {
                Setting::ResetHotkey => settings.hotkey = Settings::default().hotkey,
                Setting::ResetSize => settings.size = Settings::default().size,
                Setting::Hotkey => {
                    self.recording = true;
                    tell(ToTray::Recording(true));
                    return;
                }
                Setting::DeleteFromDisk if confirmed => {
                    tell(ToTray::DeleteFromDisk);
                    return;
                }
                Setting::DeleteFromDisk => {
                    self.confirming = true;
                    return;
                }
                _ => {
                    tell(ToTray::OpenSettingsFile);
                    return;
                }
            }
        }
        tell(ToTray::Settings(self.panel.settings.clone()));
    }
}

fn plan_cocoa_rect(mtm: MainThreadMarker, spot: Option<Spot>, settings: &Settings) -> NSRect {
    let screens = NSScreen::screens(mtm);
    let main_frame = screens.firstObject().map_or(
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1440.0, 900.0)),
        |s| s.frame(),
    );
    let main_h = main_frame.size.height;

    let to_quartz = |r: NSRect| -> (f64, f64, f64, f64) {
        (r.origin.x, main_h - (r.origin.y + r.size.height), r.size.width, r.size.height)
    };

    let mut chosen = screens
        .firstObject()
        .map_or((0.0, 25.0, 1440.0, 875.0), |s| to_quartz(s.visibleFrame()));
    if let Some(spot) = spot {
        let sx = f64::from(spot.x);
        let sy = f64::from(spot.top);
        for screen in screens.iter() {
            let (fx, fy, fw, fh) = to_quartz(screen.frame());
            if sx >= fx && sx < fx + fw && sy >= fy && sy < fy + fh {
                chosen = to_quartz(screen.visibleFrame());
                break;
            }
        }
    }

    let (work_left, work_top, work_w, work_h) = chosen;
    let right = work_left + work_w;
    let bottom = work_top + work_h;
    let w = f64::from(settings.size.0).min(work_w).max(f64::from(SIZE_MIN.0).min(work_w));
    let h = f64::from(settings.size.1).min(work_h).max(f64::from(SIZE_MIN.1).min(work_h));

    let (x, y_top) = if let Some(spot) = spot {
        let below = f64::from(spot.bottom) + GAP;
        let above = f64::from(spot.top) - GAP - h;
        let out_below = (below + h) - bottom;
        let out_above = work_top - above;
        let y = if out_below <= 0.0 || out_below <= out_above { below } else { above };
        (f64::from(spot.x), y)
    } else {
        (work_left + ((work_w - w) / 2.0).floor(), work_top + MARGIN)
    };

    let x = x.min(right - w).max(work_left).round();
    let y_top = y_top.min(bottom - h).max(work_top).round();
    let cocoa_y = main_h - (y_top + h);
    NSRect::new(NSPoint::new(x, cocoa_y), NSSize::new(w, h))
}

struct SettingsWindow {
    panel: Retained<CleptPanel>,
    view: Retained<CleptSettingsView>,
    _delegate: Retained<CleptWindowDelegate>,
}

struct Ui {
    mtm: MainThreadMarker,
    state: RefCell<PickerState>,
    fonts: Arc<Fonts>,
    light: Theme,
    dark: Theme,
    list_panel: Retained<CleptPanel>,
    list_view: Retained<CleptListView>,
    _list_delegate: Retained<CleptWindowDelegate>,
    settings_win: RefCell<Option<SettingsWindow>>,
    color_space: Option<CFRetained<CGColorSpace>>,
    pre_rendered: RefCell<Option<mpsc::Receiver<Option<PreRenderedFrame>>>>,
}

fn attach_hosting_layer(view: &NSView) {
    let Some(cls) = AnyClass::get(c"CALayer") else { return };
    let layer: Option<Retained<AnyObject>> = unsafe { msg_send![cls, new] };
    if let Some(layer) = layer {
        unsafe {
            let (): () = msg_send![&*layer, setOpaque: true];
            let (): () = msg_send![view, setLayer: &*layer];
        }
        view.setWantsLayer(true);
    }
}

fn set_layer_image(view: &NSView, img: *const c_void, scale_f: f64) {
    let layer: *mut AnyObject = unsafe { msg_send![view, layer] };
    if !layer.is_null()
        && let Some(cls) = AnyClass::get(c"CATransaction")
    {
        unsafe {
            let (): () = msg_send![cls, begin];
            let (): () = msg_send![cls, setDisableActions: true];
            let (): () = msg_send![layer, setContentsScale: scale_f];
            let (): () = msg_send![layer, setOpaque: true];
            let (): () = msg_send![layer, setContents: img.cast::<AnyObject>()];
            let (): () = msg_send![cls, commit];
        }
    }
}

fn render_into_layer(
    view: &NSView,
    space: &CGColorSpace,
    w: f64,
    h: f64,
    scale_f: f64,
    draw: impl FnOnce(&CGContext),
) {
    let pw = (w * scale_f).round().max(1.0) as usize;
    let ph = (h * scale_f).round().max(1.0) as usize;
    let cg_ptr = unsafe {
        CGBitmapContextCreate(
            std::ptr::null_mut(),
            pw,
            ph,
            8,
            0,
            space as *const CGColorSpace,
            K_CG_BITMAP_BGRA_OPAQUE,
        )
    };
    if cg_ptr.is_null() {
        return;
    }
    if let Some(cg) = unsafe { cg_ptr.as_ref() } {
        CGContext::translate_ctm(Some(cg), 0.0, ph as f64);
        CGContext::scale_ctm(Some(cg), scale_f, -scale_f);
        draw(cg);
    }
    let img = unsafe { CGBitmapContextCreateImage(cg_ptr) };
    unsafe { CFRelease(cg_ptr.cast::<c_void>()) };
    if img.is_null() {
        return;
    }
    set_layer_image(view, img, scale_f);
    unsafe { CFRelease(img) };
}

impl Ui {
    fn new(
        mtm: MainThreadMarker,
        launch: Interaction,
        fonts_rx: mpsc::Receiver<Arc<Fonts>>,
        pre_rx: mpsc::Receiver<Option<PreRenderedFrame>>,
    ) -> Rc<Self> {
        let state = PickerState::new(launch);
        let initial = NSRect::new(NSPoint::new(200.0, 200.0), NSSize::new(state.size.0, state.size.1));
        let style = NSWindowStyleMask::Borderless
            | NSWindowStyleMask::NonactivatingPanel
            | NSWindowStyleMask::Resizable;
        let list_panel = CleptPanel::new(mtm, initial, style, true);
        list_panel.setFloatingPanel(true);
        list_panel.setBecomesKeyOnlyIfNeeded(false);
        list_panel.setLevel(NSFloatingWindowLevel);
        list_panel.setCollectionBehavior(
            NSWindowCollectionBehavior::MoveToActiveSpace
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        list_panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
        list_panel.setOpaque(true);
        list_panel.setHasShadow(false);
        list_panel.setHidesOnDeactivate(false);
        unsafe { list_panel.setReleasedWhenClosed(false) };
        list_panel.setMinSize(NSSize::new(f64::from(SIZE_MIN.0), f64::from(SIZE_MIN.1)));

        let list_view = CleptListView::new(mtm, NSRect::new(NSPoint::new(0.0, 0.0), initial.size));
        attach_hosting_layer(&list_view);
        let content: &NSView = &list_view;
        list_panel.setContentView(Some(content));
        let list_delegate = CleptWindowDelegate::new(mtm, false);
        list_panel.setDelegate(Some(ProtocolObject::from_ref(&*list_delegate)));

        let fonts = fonts_rx.recv().unwrap_or_else(|_| Arc::new(Fonts::new()));

        Rc::new(Self {
            mtm,
            state: RefCell::new(state),
            fonts,
            light: Theme::new(false),
            dark: Theme::new(true),
            list_panel,
            list_view,
            _list_delegate: list_delegate,
            settings_win: RefCell::new(None),
            color_space: CGColorSpace::new_device_rgb(),
            pre_rendered: RefCell::new(Some(pre_rx)),
        })
    }

    fn theme(&self, dark: bool) -> &Theme {
        if dark { &self.dark } else { &self.light }
    }

    fn settings_handles(&self) -> (Retained<CleptPanel>, Retained<CleptSettingsView>) {
        let mut slot = self.settings_win.borrow_mut();
        if slot.is_none() {
            let rect = NSRect::new(
                NSPoint::new(100.0, 100.0),
                NSSize::new(SETTINGS_WIDTH, SETTINGS_HEIGHT),
            );
            let style = NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::NonactivatingPanel;
            let panel = CleptPanel::new(self.mtm, rect, style, true);
            panel.setTitle(&NSString::from_str("Clept settings"));
            panel.setBecomesKeyOnlyIfNeeded(false);
            panel.setLevel(NSNormalWindowLevel);
            panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
            panel.setHidesOnDeactivate(false);
            unsafe { panel.setReleasedWhenClosed(false) };
            panel.center();
            let view = CleptSettingsView::new(self.mtm, NSRect::new(NSPoint::new(0.0, 0.0), rect.size));
            attach_hosting_layer(&view);
            let content: &NSView = &view;
            panel.setContentView(Some(content));
            let delegate = CleptWindowDelegate::new(self.mtm, true);
            panel.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            *slot = Some(SettingsWindow { panel, view, _delegate: delegate });
        }
        let win = slot.as_ref().unwrap();
        (win.panel.clone(), win.view.clone())
    }

    fn schedule_report_closed(&self) {
        on_main(|_| {
            on_main(|_| {
                if QUITTING.load(Ordering::Acquire) {
                    return;
                }
                with_ui(|ui| {
                    let closed = {
                        let s = ui.state.borrow();
                        (!s.open && !ui.list_panel.isVisible()).then_some(s.idle.shows)
                    };
                    if let Some(shows) = closed {
                        tell(ToTray::Closed(shows));
                    }
                });
            });
        });
    }

    fn hide_list(&self, report: bool) {
        let should_hide = {
            let mut s = self.state.borrow_mut();
            if !s.open && !self.list_panel.isVisible() {
                false
            } else {
                s.open = false;
                s.over = None;
                s.marked.clear();
                s.interaction = None;
                if s.needs_full_list {
                    s.needs_full_list = false;
                    tell(ToTray::Ready);
                }
                if !s.settings_open {
                    let pause = s.pause.remaining(Instant::now());
                    s.idle.rest(pause);
                }
                true
            }
        };
        if !should_hide {
            return;
        }
        self.list_panel.orderOut(None);
        flush_transaction();
        if report {
            self.schedule_report_closed();
        }
    }

    fn hide_settings(&self) {
        {
            let mut s = self.state.borrow_mut();
            s.let_go_settings();
            s.settings_open = false;
            if !s.open {
                let pause = s.pause.remaining(Instant::now());
                s.idle.rest(pause);
            }
        }
        let panel = self.settings_win.borrow().as_ref().map(|w| w.panel.clone());
        if let Some(panel) = panel {
            panel.orderOut(None);
            flush_transaction();
        }
    }

    fn show_list(&self, spot: Option<Spot>, into: i32) {
        let already_visible = {
            let mut s = self.state.borrow_mut();
            s.idle.shows += 1;
            s.idle.hold();
            s.into = into;
            s.open && self.list_panel.isVisible()
        };
        if already_visible {
            let responder: &NSResponder = &self.list_view;
            self.list_panel.makeKeyWindow();
            self.list_panel.makeFirstResponder(Some(responder));
            flush_transaction();
            return;
        }

        let dark = window_is_dark(&self.list_panel);
        let scale = self.list_panel.backingScaleFactor() as f32;

        let (target, fast_reveal) = {
            let mut s = self.state.borrow_mut();
            let target = plan_cocoa_rect(
                self.mtm,
                s.panel.settings.at_cursor.then_some(spot).flatten(),
                &s.panel.settings,
            );
            if let Some(moved) = s.can_fast_reveal(target, scale, dark) {
                s.interaction.get_or_insert_with(Interaction::begin);
                s.open = true;
                if moved && let Some(clean) = s.clean_surface.as_mut() {
                    clean.frame = target;
                }
                (target, Some(moved))
            } else {
                s.interaction.get_or_insert_with(Interaction::begin);
                s.open = true;
                s.over = None;
                s.marked.clear();
                if !s.is_default_view() {
                    s.query.clear();
                    s.kind_filter = KindFilter::All;
                    s.search();
                } else {
                    s.picked = 0;
                    s.scroll_y = 0.0;
                }
                s.size = (target.size.width, target.size.height);
                s.clean_surface = None;
                s.resizing_programmatically = true;
                (target, None)
            }
        };

        let responder: &NSResponder = &self.list_view;
        if let Some(moved) = fast_reveal {
            if moved {
                self.state.borrow_mut().resizing_programmatically = true;
                self.list_panel.setFrame_display(target, false);
                self.state.borrow_mut().resizing_programmatically = false;
            }
            self.list_panel.orderFrontRegardless();
            self.list_panel.makeKeyWindow();
            self.list_panel.makeFirstResponder(Some(responder));
            flush_transaction();
            return;
        }

        let bg = ns_color(self.theme(dark).ground);
        self.list_panel.setBackgroundColor(Some(&bg));
        self.list_panel.setFrame_display(target, false);
        self.state.borrow_mut().resizing_programmatically = false;
        if !self.try_use_pre_rendered(target.size.width, target.size.height, scale, dark) {
            self.paint_list_layer(target.size.width, target.size.height, scale, dark);
        }
        self.list_panel.orderFrontRegardless();
        self.list_panel.makeKeyWindow();
        self.list_panel.makeFirstResponder(Some(responder));
        flush_transaction();

        let send_ready = {
            let mut s = self.state.borrow_mut();
            let ready = s.needs_full_list;
            s.needs_full_list = false;
            let scale_now = self.list_panel.backingScaleFactor() as f32;
            s.record_clean_surface(target, scale_now, dark);
            ready
        };
        if send_ready {
            tell(ToTray::Ready);
        }
    }

    fn try_use_pre_rendered(&self, w: f64, h: f64, scale: f32, dark: bool) -> bool {
        let Some(rx) = self.pre_rendered.borrow_mut().take() else { return false };
        let Ok(Some(frame)) = rx.recv() else { return false };

        let list_top = FIELD_HEIGHT + 1.0;
        let list_h = (h - list_top).max(0.0);
        let ready = {
            let mut s = self.state.borrow_mut();
            let count = s.row_count();
            let first_hash = if count > 0 { s.hash(0) } else { 0 };
            let matches = (frame.w - w).abs() < 0.5
                && (frame.h - h).abs() < 0.5
                && frame.scale_bits == scale.to_bits()
                && frame.dark == dark
                && frame.stripes == s.panel.settings.stripes
                && frame.pins_on_top == s.panel.settings.pins_on_top
                && frame.count == count
                && frame.first_hash == first_hash
                && s.is_default_view()
                && s.over.is_none()
                && s.marked.is_empty()
                && s.picked == 0
                && s.scroll_y == 0.0;
            if !matches {
                return false;
            }
            let mut any_decoded_preview = false;
            for i in 0..count {
                let row_y = s.row_tops[i];
                if row_y >= list_h {
                    break;
                }
                let clip = s.row(i);
                if clip.kind == Kind::Image {
                    let (hash, time, pinned) = (clip.hash, clip.time, clip.pinned);
                    if s.preview_for(hash, time, pinned, scale).is_some() {
                        any_decoded_preview = true;
                    }
                }
            }
            !any_decoded_preview
        };
        if !ready {
            return false;
        }
        set_layer_image(&self.list_view, frame.image, f64::from(scale.max(1.0)));
        true
    }

    fn paint_list_layer(&self, w: f64, h: f64, scale: f32, dark: bool) {
        {
            let mut s = self.state.borrow_mut();
            if let Some(Over::Preview(preview)) = &mut s.over {
                let (_, _, card_w, _) = preview_card_rect(w, h);
                preview.ensure_lines(self.fonts.small, preview_text_width(card_w));
            }
        }
        let Some(space) = &self.color_space else { return };
        let scale_f = f64::from(scale.max(1.0));
        render_into_layer(&self.list_view, space, w, h, scale_f, |cg| {
            draw_list_into(self, cg, w, h, scale, dark);
        });
    }

    fn paint_settings_layer(&self, panel: &CleptPanel, view: &CleptSettingsView) {
        let Some(space) = &self.color_space else { return };
        let bounds = view.bounds();
        let w = bounds.size.width;
        let h = bounds.size.height;
        let scale_f = panel.backingScaleFactor().max(1.0);
        let dark = window_is_dark(panel);
        render_into_layer(view, space, w, h, scale_f, |cg| {
            draw_settings_into(self, cg, w, h, dark);
        });
    }

    fn show_settings(&self) {
        self.hide_list(true);
        {
            let mut s = self.state.borrow_mut();
            s.idle.shows += 1;
            s.idle.hold();
            s.order_programs();
            s.settings_open = true;
            s.settings_focus = None;
            s.settings_scroll = 0.0;
            s.confirming = false;
        }
        let (panel, view) = self.settings_handles();
        let dark = window_is_dark(&panel);
        let bg = ns_color(self.theme(dark).ground);
        let responder: &NSResponder = &view;
        panel.setBackgroundColor(Some(&bg));
        panel.center();
        self.paint_settings_layer(&panel, &view);
        panel.orderFrontRegardless();
        panel.makeKeyWindow();
        panel.makeFirstResponder(Some(responder));
        flush_transaction();
    }

    fn redraw_list(&self) {
        let open = self.state.borrow().open;
        if open && self.list_panel.isVisible() {
            let frame = self.list_panel.frame();
            let scale = self.list_panel.backingScaleFactor() as f32;
            let dark = window_is_dark(&self.list_panel);
            self.paint_list_layer(frame.size.width, frame.size.height, scale, dark);
            flush_transaction();
            self.state.borrow_mut().record_clean_surface(frame, scale, dark);
        }
    }

    fn redraw_settings(&self) {
        if !self.state.borrow().settings_open {
            return;
        }
        let handles = self.settings_win.borrow().as_ref().map(|w| (w.panel.clone(), w.view.clone()));
        if let Some((panel, view)) = handles {
            self.paint_settings_layer(&panel, &view);
            flush_transaction();
        }
    }

    fn receive(&self, message: ToWindow) {
        match message {
            ToWindow::List(bytes, removed) => {
                {
                    let mut s = self.state.borrow_mut();
                    s.needs_full_list = false;
                    let drop_n = removed.min(s.removing.len());
                    s.removing.drain(..drop_n);
                    s.replace_list(Index::from_bytes(bytes));
                }
                self.redraw_list();
            }
            ToWindow::ListPrefix(bytes) => {
                {
                    let mut s = self.state.borrow_mut();
                    s.needs_full_list = true;
                    s.replace_list(Index::from_bytes(bytes));
                }
                self.redraw_list();
            }
            ToWindow::Prepare => {}
            ToWindow::Preview { request, preview } => {
                let changed = self.state.borrow_mut().store_preview(request, preview, false);
                if changed {
                    self.redraw_list();
                }
            }
            ToWindow::PreloadPreview { request, preview } => {
                let changed = self.state.borrow_mut().store_preview(request, preview, true);
                if changed {
                    self.redraw_list();
                }
            }
            ToWindow::Inspected(inspected) => {
                let changed = {
                    let mut s = self.state.borrow_mut();
                    if let Some(Over::Preview(preview)) = &mut s.over
                        && preview.overlay.hash == inspected.hash
                    {
                        preview.overlay.apply(inspected.content, make_cg_image);
                        preview.scroll_y = 0.0;
                        preview.lines.clear();
                        preview.layout_width = 0.0;
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    self.redraw_list();
                }
            }
            ToWindow::Settings(panel) => {
                {
                    let mut s = self.state.borrow_mut();
                    s.size = (f64::from(panel.settings.size.0), f64::from(panel.settings.size.1));
                    s.panel = panel;
                    s.apply_pins_on_top();
                    s.order_programs();
                    s.clean_surface = None;
                }
                self.redraw_list();
                self.redraw_settings();
            }
            ToWindow::WinV => {}
            ToWindow::Show(Page::List { spot, into }) => self.show_list(spot, into),
            ToWindow::Show(Page::Settings) => self.show_settings(),
        }
    }

    fn pick_hashes(&self, hashes: Vec<u64>, plain: bool) {
        if hashes.is_empty() {
            return;
        }
        let into = {
            let mut s = self.state.borrow_mut();
            let into = s.into;
            s.open = false;
            s.over = None;
            s.interaction = None;
            into
        };
        tell(ToTray::Pick { hashes, plain, into });
        if QUITTING.load(Ordering::Acquire) {
            return;
        }
        self.list_panel.orderOut(None);
        flush_transaction();
        {
            let mut s = self.state.borrow_mut();
            if !s.settings_open {
                let pause = s.pause.remaining(Instant::now());
                s.idle.rest(pause);
            }
        }
        self.schedule_report_closed();
    }

    fn pick_chosen(&self, plain: bool) {
        let hashes = {
            let mut s = self.state.borrow_mut();
            if !s.marked.is_empty() {
                std::mem::take(&mut s.marked)
            } else if s.picked < s.row_count() {
                vec![s.hash(s.picked)]
            } else {
                return;
            }
        };
        self.pick_hashes(hashes, plain);
    }

    fn open_preview(&self) {
        let scale = self.list_panel.backingScaleFactor() as f32;
        let request = {
            let mut s = self.state.borrow_mut();
            if s.picked >= s.row_count() {
                return;
            }
            let row = s.row(s.picked);
            let (hash, kind) = (row.hash, row.kind);
            let fit = inspect::image_fit((s.size.0 as f32, s.size.1 as f32), scale);
            s.over = Some(Over::Preview(MacPreview::loading(hash, kind)));
            s.clean_surface = None;
            InspectRequest { hash, fit }
        };
        tell(ToTray::Inspect(request));
        self.redraw_list();
    }

    fn delete_hashes(&self, hashes: Vec<u64>) {
        if hashes.is_empty() {
            return;
        }
        let fresh = {
            let mut s = self.state.borrow_mut();
            let fresh: Vec<u64> = hashes.into_iter().filter(|h| !s.removing.contains(h)).collect();
            if fresh.is_empty() {
                return;
            }
            s.index.retain(|hash| !fresh.contains(&hash));
            s.marked.retain(|h| !fresh.contains(h));
            s.removing.extend_from_slice(&fresh);
            s.found_version += 1;
            s.rebuild_row_tops();
            let count = s.row_count();
            s.picked = s.picked.min(count.saturating_sub(1));
            s.ensure_picked_visible();
            s.clean_surface = None;
            fresh
        };
        tell(ToTray::Change { hashes: fresh, change: Change::Remove });
        self.redraw_list();
    }

    fn delete_chosen(&self) {
        let immediate = {
            let mut s = self.state.borrow_mut();
            let hashes = if !s.marked.is_empty() {
                s.marked.clone()
            } else if s.picked < s.row_count() {
                vec![s.hash(s.picked)]
            } else {
                return;
            };
            if !s.panel.settings.ask_delete || s.pause.runs(Instant::now()) {
                Some(hashes)
            } else {
                let preview = (hashes.len() == 1)
                    .then(|| {
                        (0..s.row_count())
                            .find(|&i| s.hash(i) == hashes[0])
                            .map(|i| s.row(i).preview.to_owned())
                    })
                    .flatten();
                s.over = Some(Over::Delete { hashes, preview, pause: false });
                None
            }
        };
        if let Some(hashes) = immediate {
            self.delete_hashes(hashes);
        } else {
            self.redraw_list();
        }
    }

    fn pin_picked(&self) {
        let change = {
            let s = self.state.borrow();
            if s.picked >= s.row_count() {
                return;
            }
            let row = s.row(s.picked);
            let op = if row.pinned { Change::Unpin } else { Change::Pin };
            (row.hash, op)
        };
        tell(ToTray::Change { hashes: vec![change.0], change: change.1 });
    }

    fn handle_list_key(&self, event: &NSEvent) {
        if !self.state.borrow().open {
            return;
        }
        let code = event.keyCode();
        let mods = event.modifierFlags();
        let shift = mods.contains(NSEventModifierFlags::Shift);
        let cmd = mods.contains(NSEventModifierFlags::Command);
        let ctrl = mods.contains(NSEventModifierFlags::Control);
        let alt = mods.contains(NSEventModifierFlags::Option);
        let repeat = event.isARepeat();
        let scale = self.list_panel.backingScaleFactor() as f32;

        enum OverlayAction {
            None,
            Redraw,
            Delete(Vec<u64>),
            Pick { hash: u64, plain: bool },
            Inspect(InspectRequest),
            Handled,
        }
        let overlay = {
            let mut s = self.state.borrow_mut();
            if let Some(over) = s.over.take() {
                match over {
                    Over::Shortcuts => {
                        if code == KEY_ESCAPE {
                            OverlayAction::Redraw
                        } else {
                            s.over = Some(Over::Shortcuts);
                            OverlayAction::Handled
                        }
                    }
                    Over::Delete { hashes, preview, mut pause } => match code {
                        KEY_ESCAPE => OverlayAction::Redraw,
                        KEY_SPACE => {
                            pause = !pause;
                            s.over = Some(Over::Delete { hashes, preview, pause });
                            OverlayAction::Redraw
                        }
                        KEY_RETURN if !repeat => {
                            if pause {
                                s.pause.start(Instant::now());
                            }
                            OverlayAction::Delete(hashes)
                        }
                        _ => {
                            s.over = Some(Over::Delete { hashes, preview, pause });
                            OverlayAction::Handled
                        }
                    },
                    Over::Preview(mut preview) => match code {
                        KEY_ESCAPE => OverlayAction::Redraw,
                        KEY_SPACE | KEY_F3 if !cmd && !ctrl && !alt => {
                            if repeat {
                                s.over = Some(Over::Preview(preview));
                                OverlayAction::Handled
                            } else {
                                OverlayAction::Redraw
                            }
                        }
                        KEY_RETURN if !cmd && !ctrl && !alt => {
                            if !repeat && !preview.overlay.is_missing() {
                                OverlayAction::Pick { hash: preview.overlay.hash, plain: shift }
                            } else {
                                s.over = Some(Over::Preview(preview));
                                OverlayAction::Handled
                            }
                        }
                        KEY_DOWN | KEY_UP => {
                            let count = s.row_count();
                            let target = if code == KEY_UP {
                                s.picked.saturating_sub(1)
                            } else {
                                (s.picked + 1).min(count.saturating_sub(1))
                            };
                            if count > 0 && target != s.picked {
                                s.picked = target;
                                s.ensure_picked_visible();
                                let row = s.row(target);
                                let (hash, kind) = (row.hash, row.kind);
                                let fit = inspect::image_fit((s.size.0 as f32, s.size.1 as f32), scale);
                                s.over = Some(Over::Preview(MacPreview::loading(hash, kind)));
                                s.clean_surface = None;
                                OverlayAction::Inspect(InspectRequest { hash, fit })
                            } else {
                                s.over = Some(Over::Preview(preview));
                                OverlayAction::Handled
                            }
                        }
                        KEY_PAGE_DOWN | KEY_PAGE_UP => {
                            let (w, h) = s.size;
                            let (_, _, card_w, card_h) = preview_card_rect(w, h);
                            preview.ensure_lines(self.fonts.small, preview_text_width(card_w));
                            let step = (preview_body_height(card_h) * 0.85).max(PREVIEW_LINE_HEIGHT);
                            let max_s = preview.max_scroll(card_h);
                            let delta = if code == KEY_PAGE_DOWN { step } else { -step };
                            preview.scroll_y = (preview.scroll_y + delta).clamp(0.0, max_s);
                            s.over = Some(Over::Preview(preview));
                            OverlayAction::Redraw
                        }
                        _ => {
                            s.over = Some(Over::Preview(preview));
                            OverlayAction::Handled
                        }
                    },
                }
            } else {
                OverlayAction::None
            }
        };
        match overlay {
            OverlayAction::None => {}
            OverlayAction::Handled => return,
            OverlayAction::Redraw => {
                self.redraw_list();
                return;
            }
            OverlayAction::Delete(hashes) => {
                self.delete_hashes(hashes);
                return;
            }
            OverlayAction::Pick { hash, plain } => {
                self.pick_hashes(vec![hash], plain);
                return;
            }
            OverlayAction::Inspect(request) => {
                tell(ToTray::Inspect(request));
                self.redraw_list();
                return;
            }
        }

        if cmd {
            match code {
                KEY_A => {
                    self.state.borrow_mut().query.select_all();
                    self.redraw_list();
                }
                KEY_C => {
                    let sel = {
                        let s = self.state.borrow();
                        s.query
                            .has_selection()
                            .then(|| s.query.text[s.query.selection_range()].to_owned())
                    };
                    if let Some(sel) = sel {
                        let pb = NSPasteboard::generalPasteboard();
                        pb.clearContents();
                        let _ = pb.setString_forType(&NSString::from_str(&sel), unsafe {
                            NSPasteboardTypeString
                        });
                    }
                }
                KEY_X => {
                    let sel = {
                        let mut s = self.state.borrow_mut();
                        if s.query.has_selection() {
                            let text = s.query.text[s.query.selection_range()].to_owned();
                            s.query.delete_selection();
                            s.search();
                            Some(text)
                        } else {
                            None
                        }
                    };
                    if let Some(sel) = sel {
                        let pb = NSPasteboard::generalPasteboard();
                        pb.clearContents();
                        let _ = pb.setString_forType(&NSString::from_str(&sel), unsafe {
                            NSPasteboardTypeString
                        });
                        self.redraw_list();
                    }
                }
                KEY_V => {
                    let pb = NSPasteboard::generalPasteboard();
                    if let Some(pasted) = pb.stringForType(unsafe { NSPasteboardTypeString }) {
                        let printable: String =
                            pasted.to_string().chars().filter(|&c| !c.is_control()).collect();
                        if !printable.is_empty() {
                            {
                                let mut s = self.state.borrow_mut();
                                s.query.insert(&printable);
                                s.search();
                            }
                            self.redraw_list();
                        }
                    }
                }
                KEY_P => self.pin_picked(),
                KEY_COMMA => tell(ToTray::OpenSettings),
                KEY_LEFT => {
                    {
                        let mut s = self.state.borrow_mut();
                        s.query.cursor = 0;
                        if !shift {
                            s.query.anchor = 0;
                        }
                    }
                    self.redraw_list();
                }
                KEY_RIGHT => {
                    {
                        let mut s = self.state.borrow_mut();
                        let end = s.query.text.len();
                        s.query.cursor = end;
                        if !shift {
                            s.query.anchor = end;
                        }
                    }
                    self.redraw_list();
                }
                _ => {}
            }
            return;
        }
        if ctrl {
            if code == KEY_TAB {
                self.state.borrow_mut().cycle_kind_filter(!shift);
                self.redraw_list();
            }
            return;
        }

        match code {
            KEY_ESCAPE => {
                if self.state.borrow_mut().clear_kind_filter() {
                    self.redraw_list();
                } else {
                    self.hide_list(true);
                }
            }
            KEY_F3 => {
                if !alt && !repeat {
                    self.open_preview();
                }
            }
            KEY_SPACE if !alt && {
                let s = self.state.borrow();
                s.query.text.is_empty() && s.picked < s.row_count()
            } => {
                if !repeat {
                    self.open_preview();
                }
            }
            KEY_RETURN => {
                if !repeat {
                    self.pick_chosen(shift);
                }
            }
            KEY_DOWN => {
                let moved = {
                    let mut s = self.state.borrow_mut();
                    let count = s.row_count();
                    if count > 0 && s.picked + 1 < count {
                        s.picked += 1;
                        s.ensure_picked_visible();
                        true
                    } else {
                        false
                    }
                };
                if moved {
                    self.redraw_list();
                }
            }
            KEY_UP => {
                let moved = {
                    let mut s = self.state.borrow_mut();
                    if s.picked > 0 {
                        s.picked -= 1;
                        s.ensure_picked_visible();
                        true
                    } else {
                        false
                    }
                };
                if moved {
                    self.redraw_list();
                }
            }
            KEY_PAGE_DOWN => {
                let moved = {
                    let mut s = self.state.borrow_mut();
                    let count = s.row_count();
                    if count > 0 {
                        let step = (s.list_viewport_height() / ROW_HEIGHT).floor().max(1.0) as usize;
                        s.picked = (s.picked + step).min(count - 1);
                        s.ensure_picked_visible();
                        true
                    } else {
                        false
                    }
                };
                if moved {
                    self.redraw_list();
                }
            }
            KEY_PAGE_UP => {
                {
                    let mut s = self.state.borrow_mut();
                    let step = (s.list_viewport_height() / ROW_HEIGHT).floor().max(1.0) as usize;
                    s.picked = s.picked.saturating_sub(step);
                    s.ensure_picked_visible();
                }
                self.redraw_list();
            }
            KEY_HOME => {
                let moved = {
                    let mut s = self.state.borrow_mut();
                    if s.picked != 0 || s.scroll_y != 0.0 {
                        s.picked = 0;
                        s.scroll_y = 0.0;
                        true
                    } else {
                        false
                    }
                };
                if moved {
                    self.redraw_list();
                }
            }
            KEY_END => {
                let moved = {
                    let mut s = self.state.borrow_mut();
                    let count = s.row_count();
                    if count > 0 {
                        s.picked = count - 1;
                        s.ensure_picked_visible();
                        true
                    } else {
                        false
                    }
                };
                if moved {
                    self.redraw_list();
                }
            }
            KEY_TAB => {
                let changed = {
                    let mut s = self.state.borrow_mut();
                    let count = s.row_count();
                    if s.picked < count {
                        let hash = s.hash(s.picked);
                        if let Some(pos) = s.marked.iter().position(|&h| h == hash) {
                            s.marked.remove(pos);
                        } else {
                            s.marked.push(hash);
                        }
                        if s.picked + 1 < count {
                            s.picked += 1;
                            s.ensure_picked_visible();
                        }
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    self.redraw_list();
                }
            }
            KEY_DELETE => {
                let had_sel = {
                    let mut s = self.state.borrow_mut();
                    if s.query.has_selection() {
                        s.query.delete_selection();
                        s.search();
                        true
                    } else {
                        false
                    }
                };
                if had_sel {
                    self.redraw_list();
                } else {
                    self.delete_chosen();
                }
            }
            KEY_BACKSPACE if shift => {
                let had_sel = {
                    let mut s = self.state.borrow_mut();
                    if s.query.has_selection() {
                        s.query.delete_selection();
                        s.search();
                        true
                    } else {
                        false
                    }
                };
                if had_sel {
                    self.redraw_list();
                } else {
                    self.delete_chosen();
                }
            }
            KEY_BACKSPACE => {
                let changed = {
                    let mut s = self.state.borrow_mut();
                    if s.query.backspace() {
                        s.search();
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    self.redraw_list();
                }
            }
            KEY_LEFT => {
                self.state.borrow_mut().query.move_left(shift);
                self.redraw_list();
            }
            KEY_RIGHT => {
                self.state.borrow_mut().query.move_right(shift);
                self.redraw_list();
            }
            _ => {
                if let Some(chars) = event.characters() {
                    let text = chars.to_string();
                    let printable: String = text.chars().filter(|&c| !c.is_control()).collect();
                    if !printable.is_empty() {
                        {
                            let mut s = self.state.borrow_mut();
                            s.query.insert(&printable);
                            s.search();
                        }
                        self.redraw_list();
                    }
                }
            }
        }
    }

    fn handle_list_mouse_down(&self, point: NSPoint, mods: NSEventModifierFlags) {
        enum ClickAction {
            None,
            Redraw,
            OpenSettings,
            Pick(bool),
        }
        let action = {
            let mut s = self.state.borrow_mut();
            let (w, h) = s.size;
            if !s.open {
                ClickAction::None
            } else if let Some(over) = &s.over {
                let close = match over {
                    Over::Preview(_) => {
                        let (cx, cy, card_w, card_h) = preview_card_rect(w, h);
                        point.x < cx || point.x > cx + card_w || point.y < cy || point.y > cy + card_h
                    }
                    Over::Shortcuts | Over::Delete { .. } => true,
                };
                if close {
                    s.over = None;
                    ClickAction::Redraw
                } else {
                    ClickAction::None
                }
            } else if point.y < FIELD_HEIGHT {
                let w = s.size.0;
                let (chip_x, chip_y, chip_w, chip_h, clear_split) =
                    filter_chip_layout(w, s.effective_kind());
                if point.x >= w - 36.0 {
                    ClickAction::OpenSettings
                } else if point.x >= w - 68.0 {
                    s.over = Some(Over::Shortcuts);
                    ClickAction::Redraw
                } else if point.x >= chip_x
                    && point.x <= chip_x + chip_w
                    && point.y >= chip_y
                    && point.y <= chip_y + chip_h
                {
                    if clear_split.is_some_and(|split| point.x >= split) {
                        s.clear_kind_filter();
                    } else {
                        s.cycle_kind_filter(true);
                    }
                    ClickAction::Redraw
                } else {
                    ClickAction::None
                }
            } else if let Some(row_idx) = s.row_at_y(point.y - FIELD_HEIGHT - 1.0) {
                s.picked = row_idx;
                if mods.contains(NSEventModifierFlags::Command)
                    || mods.contains(NSEventModifierFlags::Control)
                {
                    let hash = s.hash(row_idx);
                    if let Some(pos) = s.marked.iter().position(|&h| h == hash) {
                        s.marked.remove(pos);
                    } else {
                        s.marked.push(hash);
                    }
                    ClickAction::Redraw
                } else {
                    ClickAction::Pick(mods.contains(NSEventModifierFlags::Shift))
                }
            } else {
                ClickAction::None
            }
        };
        match action {
            ClickAction::None => {}
            ClickAction::Redraw => self.redraw_list(),
            ClickAction::OpenSettings => tell(ToTray::OpenSettings),
            ClickAction::Pick(plain) => self.pick_chosen(plain),
        }
    }

    fn handle_list_scroll(&self, delta_y: f64) {
        let changed = {
            let mut s = self.state.borrow_mut();
            let (w, h) = s.size;
            if !s.open {
                false
            } else if let Some(Over::Preview(preview)) = &mut s.over {
                let (_, _, card_w, card_h) = preview_card_rect(w, h);
                preview.ensure_lines(self.fonts.small, preview_text_width(card_w));
                let max_s = preview.max_scroll(card_h);
                let next = (preview.scroll_y - delta_y).clamp(0.0, max_s);
                let moved = (next - preview.scroll_y).abs() > 0.01;
                preview.scroll_y = next;
                moved
            } else if s.over.is_some() {
                false
            } else {
                s.scroll_y -= delta_y;
                s.clamp_scroll();
                true
            }
        };
        if changed {
            self.redraw_list();
        }
    }

    fn handle_settings_key(&self, event: &NSEvent) {
        let code = event.keyCode();
        let mods = event.modifierFlags();
        let repeat = event.isARepeat();

        enum SettingsAction {
            None,
            Redraw,
            Close,
        }
        let action = {
            let mut s = self.state.borrow_mut();
            if !s.settings_open {
                SettingsAction::None
            } else if s.recording {
                if code == KEY_ESCAPE {
                    s.stop_recording();
                    SettingsAction::Redraw
                } else if let Some(key) = hotkey::key_for_code(code) {
                    let candidate = Hotkey {
                        ctrl: mods.contains(NSEventModifierFlags::Control),
                        alt: mods.contains(NSEventModifierFlags::Option),
                        shift: mods.contains(NSEventModifierFlags::Shift),
                        win: mods.contains(NSEventModifierFlags::Command),
                        key,
                    };
                    if candidate.allowed() {
                        s.panel.settings.hotkey = candidate;
                        tell(ToTray::Settings(s.panel.settings.clone()));
                        s.stop_recording();
                        SettingsAction::Redraw
                    } else {
                        SettingsAction::None
                    }
                } else {
                    SettingsAction::None
                }
            } else {
                let cmd = mods.contains(NSEventModifierFlags::Command);
                if code == KEY_ESCAPE || (cmd && code == KEY_W) {
                    SettingsAction::Close
                } else if code == KEY_DOWN
                    || (code == KEY_TAB && !mods.contains(NSEventModifierFlags::Shift))
                {
                    s.confirming = false;
                    let all = s.all_settings();
                    s.settings_focus = match s.settings_focus {
                        None => all.first().copied(),
                        Some(cur) => {
                            let pos = all.iter().position(|&x| x == cur).unwrap_or(0);
                            all.get((pos + 1) % all.len()).copied()
                        }
                    };
                    SettingsAction::Redraw
                } else if code == KEY_UP
                    || (code == KEY_TAB && mods.contains(NSEventModifierFlags::Shift))
                {
                    s.confirming = false;
                    let all = s.all_settings();
                    s.settings_focus = match s.settings_focus {
                        None => all.last().copied(),
                        Some(cur) => {
                            let pos = all.iter().position(|&x| x == cur).unwrap_or(0);
                            let prev = if pos == 0 { all.len() - 1 } else { pos - 1 };
                            all.get(prev).copied()
                        }
                    };
                    SettingsAction::Redraw
                } else {
                    let turn = match code {
                        KEY_LEFT => Some(Turn::Less),
                        KEY_RIGHT => Some(Turn::More),
                        KEY_RETURN | KEY_SPACE if !repeat => Some(Turn::Press),
                        _ => None,
                    };
                    if let (Some(turn), Some(focused)) = (turn, s.settings_focus) {
                        s.turn_setting(focused, turn);
                        SettingsAction::Redraw
                    } else {
                        SettingsAction::None
                    }
                }
            }
        };
        match action {
            SettingsAction::None => {}
            SettingsAction::Redraw => {
                self.redraw_list();
                self.redraw_settings();
            }
            SettingsAction::Close => self.hide_settings(),
        }
    }

    fn handle_settings_click(&self, point: NSPoint) {
        let hit = {
            let mut s = self.state.borrow_mut();
            if !s.settings_open {
                false
            } else {
                let rows = settings_layout(&s);
                let found = rows.into_iter().find_map(|(setting, rect)| {
                    (point.x >= rect.origin.x
                        && point.x <= rect.origin.x + rect.size.width
                        && point.y >= rect.origin.y
                        && point.y <= rect.origin.y + rect.size.height)
                        .then_some(setting)
                });
                if let Some(setting) = found {
                    s.settings_focus = Some(setting);
                    s.turn_setting(setting, Turn::Press);
                    true
                } else {
                    false
                }
            }
        };
        if hit {
            self.redraw_list();
            self.redraw_settings();
        }
    }
}

fn with_ui<R>(f: impl FnOnce(&Ui) -> R) -> Option<R> {
    let ui = HOST.with(|slot| slot.borrow().clone())?;
    Some(f(&ui))
}

fn drain_inbox() {
    let batch: Vec<ToWindow> = {
        let mut q = lock(&INBOX);
        q.drain(..).collect()
    };
    if batch.is_empty() {
        return;
    }
    with_ui(|ui| {
        for message in batch {
            ui.receive(message);
        }
    });
}

fn stop_app(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    app.stop(None);
    if let Some(event) = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
        NSEventType::ApplicationDefined,
        NSPoint::new(0.0, 0.0),
        NSEventModifierFlags::empty(),
        0.0,
        0,
        None,
        0,
        0,
        0,
    ) {
        app.postEvent_atStart(&event, true);
    }
}

// ---- CoreGraphics & CoreText drawing helpers -------------------------------------

fn fill_rect(cg: &CGContext, x: f64, y: f64, w: f64, h: f64, c: Rgba) {
    CGContext::set_rgb_fill_color(Some(cg), c.0, c.1, c.2, c.3);
    CGContext::fill_rect(Some(cg), CGRect::new(CGPoint::new(x, y), CGSize::new(w, h)));
}

fn add_rounded_rect_path(cg: &CGContext, x: f64, y: f64, w: f64, h: f64, radius: f64) {
    let r = radius.min(w / 2.0).min(h / 2.0).max(0.0);
    CGContext::begin_path(Some(cg));
    CGContext::move_to_point(Some(cg), x + r, y);
    CGContext::add_arc_to_point(Some(cg), x + w, y, x + w, y + r, r);
    CGContext::add_arc_to_point(Some(cg), x + w, y + h, x + w - r, y + h, r);
    CGContext::add_arc_to_point(Some(cg), x, y + h, x, y + h - r, r);
    CGContext::add_arc_to_point(Some(cg), x, y, x + r, y, r);
    CGContext::close_path(Some(cg));
}

fn fill_rounded_rect(cg: &CGContext, x: f64, y: f64, w: f64, h: f64, r: f64, c: Rgba) {
    CGContext::set_rgb_fill_color(Some(cg), c.0, c.1, c.2, c.3);
    add_rounded_rect_path(cg, x, y, w, h, r);
    CGContext::fill_path(Some(cg));
}

fn stroke_rounded_rect(cg: &CGContext, x: f64, y: f64, w: f64, h: f64, r: f64, c: Rgba) {
    CGContext::set_rgb_stroke_color(Some(cg), c.0, c.1, c.2, c.3);
    CGContext::set_line_width(Some(cg), 1.0);
    add_rounded_rect_path(cg, x, y, w, h, r);
    CGContext::stroke_path(Some(cg));
}

fn fill_circle(cg: &CGContext, cx: f64, cy: f64, r: f64, c: Rgba) {
    CGContext::set_rgb_fill_color(Some(cg), c.0, c.1, c.2, c.3);
    CGContext::fill_ellipse_in_rect(
        Some(cg),
        CGRect::new(CGPoint::new(cx - r, cy - r), CGSize::new(r * 2.0, r * 2.0)),
    );
}

fn draw_color_swatch(
    cg: &CGContext,
    c: &Theme,
    x: f64,
    y: f64,
    rgba: [u8; 4],
    is_picked: bool,
) {
    let fill = srgb_rgba(composite_over_srgb(rgba, c.ground_srgb));
    let border = if is_picked {
        Rgba(c.on_picked.0, c.on_picked.1, c.on_picked.2, 0.35)
    } else {
        c.edge
    };
    fill_rounded_rect(cg, x, y, SWATCH_SIZE, SWATCH_SIZE, 3.0, fill);
    // Inset by 0.5pt so the centered 1pt stroke aligns inside the 14×14 swatch bounds.
    stroke_rounded_rect(cg, x + 0.5, y + 0.5, SWATCH_SIZE - 1.0, SWATCH_SIZE - 1.0, 2.5, border);
}

/// Vector settings gear drawn directly in CoreGraphics to avoid CoreText symbol font fallback.
fn draw_gear_icon(cg: &CGContext, cx: f64, cy: f64, c: Rgba) {
    CGContext::set_rgb_stroke_color(Some(cg), c.0, c.1, c.2, c.3);
    CGContext::set_line_width(Some(cg), 1.5);
    let r = 3.2;
    CGContext::stroke_ellipse_in_rect(
        Some(cg),
        CGRect::new(CGPoint::new(cx - r, cy - r), CGSize::new(r * 2.0, r * 2.0)),
    );
    CGContext::set_line_width(Some(cg), 1.7);
    CGContext::begin_path(Some(cg));
    for i in 0..8 {
        let angle = f64::from(i) * std::f64::consts::FRAC_PI_4;
        let (sin, cos) = angle.sin_cos();
        CGContext::move_to_point(Some(cg), cx + cos * 4.1, cy + sin * 4.1);
        CGContext::add_line_to_point(Some(cg), cx + cos * 6.2, cy + sin * 6.2);
    }
    CGContext::stroke_path(Some(cg));
}

fn make_ct_attrs(font: *const c_void, color: &CfColor) -> *const c_void {
    unsafe {
        let keys = [kCTFontAttributeName, kCTForegroundColorAttributeName];
        let vals = [font, color.0];
        CFDictionaryCreate(
            null(),
            keys.as_ptr(),
            vals.as_ptr(),
            2,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        )
    }
}

fn make_ct_font_attrs(font: *const c_void) -> *const c_void {
    unsafe {
        let keys = [kCTFontAttributeName];
        let vals = [font];
        CFDictionaryCreate(
            null(),
            keys.as_ptr(),
            vals.as_ptr(),
            1,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        )
    }
}

/// Width-aware CoreText line breaking using the actual preview font metrics.
/// Prefers word breaks that fit `max_w`, falling back to grapheme-cluster breaks for long
/// unbreakable tokens so wide characters are never truncated off the right edge.
fn wrap_ct_lines(text: &str, font: *const c_void, max_w: f64) -> Vec<std::ops::Range<usize>> {
    let max_w = max_w.max(24.0);
    let mut lines = Vec::new();
    let attrs = make_ct_font_attrs(font);
    if attrs.is_null() {
        let mut start = 0usize;
        for para in text.split('\n') {
            lines.push(start..start + para.len());
            start = (start + para.len() + 1).min(text.len());
        }
        return lines;
    }

    let mut para_start = 0usize;
    for para in text.split('\n') {
        let para_end = para_start + para.len();
        if para.is_empty() {
            lines.push(para_start..para_start);
            para_start = (para_end + 1).min(text.len());
            continue;
        }

        let mut u16_to_byte = Vec::with_capacity(para.len() + 1);
        for (byte_idx, ch) in para.char_indices() {
            for _ in 0..ch.len_utf16() {
                u16_to_byte.push(byte_idx);
            }
        }
        u16_to_byte.push(para.len());
        let total_u16 = (u16_to_byte.len() - 1) as isize;

        unsafe {
            let cf_str = CFStringCreateWithBytes(
                null(),
                para.as_ptr(),
                para.len() as isize,
                K_CF_STRING_ENCODING_UTF8,
                0,
            );
            if cf_str.is_null() {
                lines.push(para_start..para_end);
                para_start = (para_end + 1).min(text.len());
                continue;
            }
            let attr = CFAttributedStringCreate(null(), cf_str, attrs);
            CFRelease(cf_str);
            if attr.is_null() {
                lines.push(para_start..para_end);
                para_start = (para_end + 1).min(text.len());
                continue;
            }
            let typesetter = CTTypesetterCreateWithAttributedString(attr);
            CFRelease(attr);
            if typesetter.is_null() {
                lines.push(para_start..para_end);
                para_start = (para_end + 1).min(text.len());
                continue;
            }

            let mut u16_pos: isize = 0;
            while u16_pos < total_u16 {
                let line_count = CTTypesetterSuggestLineBreak(typesetter, u16_pos, max_w);
                let cluster_count = CTTypesetterSuggestClusterBreak(typesetter, u16_pos, max_w);
                let use_line = line_count > 0
                    && (cluster_count <= 0
                        || line_count <= cluster_count
                        || {
                            let c_end = u16_to_byte[u16_pos.saturating_add(cluster_count).min(total_u16) as usize];
                            let l_end = u16_to_byte[u16_pos.saturating_add(line_count).min(total_u16) as usize];
                            para[c_end..l_end].chars().all(char::is_whitespace)
                        });
                let count = if use_line {
                    line_count
                } else if cluster_count > 0 {
                    cluster_count
                } else {
                    1
                };

                let start_byte = u16_to_byte[u16_pos as usize];
                let mut next_u16 = u16_pos.saturating_add(count).min(total_u16);
                while (next_u16 as usize) < u16_to_byte.len() - 1
                    && u16_to_byte[next_u16 as usize] == u16_to_byte[(next_u16 - 1) as usize]
                {
                    next_u16 += 1;
                }
                let mut end_byte = u16_to_byte[next_u16 as usize];
                if end_byte <= start_byte {
                    let step = para[start_byte..].chars().next().map_or(1, char::len_utf8);
                    end_byte = (start_byte + step).min(para.len());
                    while (next_u16 as usize) < u16_to_byte.len() - 1
                        && u16_to_byte[next_u16 as usize] < end_byte
                    {
                        next_u16 += 1;
                    }
                }
                lines.push((para_start + start_byte)..(para_start + end_byte));
                u16_pos = next_u16;
            }
            CFRelease(typesetter);
        }
        para_start = (para_end + 1).min(text.len());
    }
    unsafe { CFRelease(attrs) };
    lines
}

fn make_ct_line(text: &str, attrs: *const c_void) -> *const c_void {
    unsafe {
        let cf_str = CFStringCreateWithBytes(
            null(),
            text.as_ptr(),
            text.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
            0,
        );
        if cf_str.is_null() {
            return null();
        }
        let attr = CFAttributedStringCreate(null(), cf_str, attrs);
        CFRelease(cf_str);
        if attr.is_null() {
            return null();
        }
        let line = CTLineCreateWithAttributedString(attr);
        CFRelease(attr);
        line
    }
}

fn measure_ct_text(text: &str, font: *const c_void, color: &CfColor) -> f64 {
    if text.is_empty() {
        return 0.0;
    }
    unsafe {
        let attrs = make_ct_attrs(font, color);
        if attrs.is_null() {
            return 0.0;
        }
        let line = make_ct_line(text, attrs);
        CFRelease(attrs);
        if line.is_null() {
            return 0.0;
        }
        let mut ascent = 0.0;
        let mut descent = 0.0;
        let mut leading = 0.0;
        let width = CTLineGetTypographicBounds(line, &mut ascent, &mut descent, &mut leading);
        CFRelease(line);
        width
    }
}

fn make_ct_line_highlighted(
    text: &str,
    attrs: *const c_void,
    ranges: &[std::ops::Range<usize>],
    bold_font: *const c_void,
    highlight_color: Option<&CfColor>,
    underline: *const c_void,
) -> *const c_void {
    unsafe {
        let cf_str = CFStringCreateWithBytes(
            null(),
            text.as_ptr(),
            text.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
            0,
        );
        if cf_str.is_null() {
            return null();
        }
        let base = CFAttributedStringCreate(null(), cf_str, attrs);
        CFRelease(cf_str);
        if base.is_null() {
            return null();
        }
        let mutable = CFAttributedStringCreateMutableCopy(null(), 0, base);
        CFRelease(base);
        if mutable.is_null() {
            return null();
        }
        for r in ranges {
            let range = CFRange {
                location: r.start as isize,
                length: (r.end - r.start) as isize,
            };
            if !bold_font.is_null() {
                CFAttributedStringSetAttribute(mutable, range, kCTFontAttributeName, bold_font);
            }
            if let Some(color) = highlight_color {
                CFAttributedStringSetAttribute(mutable, range, kCTForegroundColorAttributeName, color.0);
            }
            if !underline.is_null() {
                CFAttributedStringSetAttribute(mutable, range, kCTUnderlineStyleAttributeName, underline);
            }
        }
        let line = CTLineCreateWithAttributedString(mutable);
        CFRelease(mutable);
        line
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_ct_line(
    cg: &CGContext,
    mut line: *const c_void,
    attrs: *const c_void,
    x: f64,
    y: f64,
    max_w: f64,
    box_h: f64,
    truncate: bool,
) {
    unsafe {
        let mut ascent = 0.0;
        let mut descent = 0.0;
        let mut leading = 0.0;
        let width = CTLineGetTypographicBounds(line, &mut ascent, &mut descent, &mut leading);
        if truncate && width > max_w {
            let token = make_ct_line("…", attrs);
            if !token.is_null() {
                let trunc = CTLineCreateTruncatedLine(line, max_w, K_CT_LINE_TRUNCATION_END, token);
                CFRelease(token);
                if !trunc.is_null() {
                    CFRelease(line);
                    line = trunc;
                }
            }
        }
        CFRelease(attrs);
        let baseline_y = y + (box_h + ascent - descent) / 2.0;
        CGContext::set_text_position(Some(cg), x, baseline_y);
        CTLineDraw(line, cg);
        CFRelease(line);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ct_text(
    cg: &CGContext,
    text: &str,
    x: f64,
    y: f64,
    max_w: f64,
    box_h: f64,
    font: *const c_void,
    color: &CfColor,
    truncate: bool,
) {
    if text.is_empty() || max_w <= 0.0 {
        return;
    }
    unsafe {
        let attrs = make_ct_attrs(font, color);
        if attrs.is_null() {
            return;
        }
        let line = make_ct_line(text, attrs);
        if line.is_null() {
            CFRelease(attrs);
            return;
        }
        draw_ct_line(cg, line, attrs, x, y, max_w, box_h, truncate);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ct_text_highlighted(
    cg: &CGContext,
    text: &str,
    x: f64,
    y: f64,
    max_w: f64,
    box_h: f64,
    font: *const c_void,
    color: &CfColor,
    ranges: &[std::ops::Range<usize>],
    bold_font: *const c_void,
    highlight_color: Option<&CfColor>,
    underline: *const c_void,
) {
    if ranges.is_empty() {
        draw_ct_text(cg, text, x, y, max_w, box_h, font, color, true);
        return;
    }
    if text.is_empty() || max_w <= 0.0 {
        return;
    }
    unsafe {
        let attrs = make_ct_attrs(font, color);
        if attrs.is_null() {
            return;
        }
        let line = make_ct_line_highlighted(text, attrs, ranges, bold_font, highlight_color, underline);
        if line.is_null() {
            CFRelease(attrs);
            return;
        }
        draw_ct_line(cg, line, attrs, x, y, max_w, box_h, true);
    }
}

fn describe_row<'a>(clip: Row<'a>) -> (&'a str, String) {
    match clip.kind {
        Kind::Text => (clip.preview, String::new()),
        Kind::Image => ("Image", format!("{} × {}", clip.size.0, clip.size.1)),
        Kind::Files => (
            clip.preview.split('/').next().unwrap_or_default().trim_end(),
            match clip.size.0 {
                1 => "1 file".into(),
                n => format!("{n} files"),
            },
        ),
    }
}

/// Shared geometry for the top-bar type filter chip: `(x, y, width, height, clear_split_x)`.
/// When `kind == KindFilter::All`, `clear_split_x` is `None` and clicking anywhere cycles.
/// When active, clicking left of `clear_split_x` cycles and clicking at/right of it clears.
fn filter_chip_layout(w: f64, kind: KindFilter) -> (f64, f64, f64, f64, Option<f64>) {
    let chip_h = 24.0;
    let chip_y = (FIELD_HEIGHT - chip_h) / 2.0;
    let right = w - 74.0;
    match kind {
        KindFilter::All => {
            let chip_w = 32.0;
            (right - chip_w, chip_y, chip_w, chip_h, None)
        }
        KindFilter::Text => {
            let chip_w = 58.0;
            (right - chip_w, chip_y, chip_w, chip_h, Some(right - 20.0))
        }
        KindFilter::Image => {
            let chip_w = 76.0;
            (right - chip_w, chip_y, chip_w, chip_h, Some(right - 20.0))
        }
        KindFilter::Files => {
            let chip_w = 60.0;
            (right - chip_w, chip_y, chip_w, chip_h, Some(right - 20.0))
        }
    }
}

fn draw_list_chrome(
    cg: &CGContext,
    w: f64,
    h: f64,
    f: &Fonts,
    c: &Theme,
    query: Option<&Query>,
    kind_filter: KindFilter,
) {
    fill_rect(cg, 0.0, 0.0, w, h, c.ground);
    // Crisp 1px outer frame since the borderless panel has no WindowServer shadow.
    stroke_rounded_rect(cg, 0.5, 0.5, (w - 1.0).max(0.0), (h - 1.0).max(0.0), 0.0, c.edge);
    CGContext::set_text_matrix(
        Some(cg),
        CGAffineTransform { a: 1.0, b: 0.0, c: 0.0, d: -1.0, tx: 0.0, ty: 0.0 },
    );

    let (chip_x, chip_y, chip_w, chip_h, clear_split) = filter_chip_layout(w, kind_filter);
    let field_x = 16.0;
    let field_y = 14.0;
    let field_w = (chip_x - field_x - 10.0).max(80.0);
    let q = query.filter(|q| !q.text.is_empty());
    if let Some(q) = q {
        if q.has_selection() {
            let range = q.selection_range();
            let before = measure_ct_text(&q.text[..range.start], f.field, &c.text_cg);
            let sel_w = measure_ct_text(&q.text[range], f.field, &c.text_cg);
            fill_rect(
                cg,
                field_x + before,
                field_y + 1.0,
                sel_w.min(field_w - before).max(0.0),
                22.0,
                c.accent_fill,
            );
        }
        draw_ct_text(cg, &q.text, field_x, field_y, field_w, 24.0, f.field, &c.text_cg, true);
        let caret_x = field_x + measure_ct_text(&q.text[..q.cursor], f.field, &c.text_cg);
        fill_rect(cg, caret_x.min(field_x + field_w), field_y + 2.0, 2.0, 20.0, c.accent);
    } else {
        draw_ct_text(
            cg,
            "Search clipboard history",
            field_x,
            field_y,
            field_w,
            24.0,
            f.field,
            &c.quiet_cg,
            true,
        );
        fill_rect(cg, field_x, field_y + 2.0, 2.0, 20.0, c.accent);
    }

    // Type filter chip (minimal quiet "All" by default, active pill with clear "×" when filtered)
    if let Some(split_x) = clear_split {
        fill_rounded_rect(cg, chip_x, chip_y, chip_w, chip_h, 6.0, c.chip_bg);
        stroke_rounded_rect(cg, chip_x + 0.5, chip_y + 0.5, chip_w - 1.0, chip_h - 1.0, 6.0, c.edge);
        draw_ct_text(
            cg,
            kind_filter.label(),
            chip_x + 8.0,
            chip_y,
            (split_x - chip_x - 8.0).max(16.0),
            chip_h,
            f.small,
            &c.chip_ink_cg,
            false,
        );
        draw_ct_text(cg, "×", split_x + 4.0, chip_y, 14.0, chip_h, f.small, &c.chip_ink_cg, false);
    } else {
        draw_ct_text(cg, kind_filter.label(), chip_x + 8.0, chip_y, chip_w - 8.0, chip_h, f.small, &c.quiet_cg, false);
    }

    // Header buttons (? and Settings)
    draw_ct_text(cg, "?", w - 58.0, 15.0, 20.0, 22.0, f.row, &c.subtle_cg, false);
    draw_gear_icon(cg, w - 25.0, 26.0, c.subtle);

    // Header divider
    fill_rect(cg, 0.0, FIELD_HEIGHT, w, 1.0, c.line);
}

#[allow(clippy::too_many_arguments)]
fn draw_list_row(
    cg: &CGContext,
    f: &Fonts,
    c: &Theme,
    w: f64,
    i: usize,
    draw_y: f64,
    row_h: f64,
    is_picked: bool,
    stripes: bool,
    mark_pos: Option<usize>,
    clip: Row<'_>,
    query: &str,
    now: u64,
    preview_img: Option<(&CGImage, (u32, u32))>,
) {
    if is_picked {
        fill_rounded_rect(cg, 6.0, draw_y + 2.0, (w - 12.0).max(0.0), row_h - 4.0, 6.0, c.picked);
    } else if stripes && i % 2 == 1 {
        fill_rect(cg, 0.0, draw_y, w, row_h, c.stripe);
    }

    let (title, sub) = describe_row(clip);
    let fg = if is_picked { &c.on_picked_cg } else { &c.text_cg };
    let fg_quiet = if is_picked { &c.on_picked_quiet_cg } else { &c.quiet_cg };

    let mut left_x = 16.0;
    if let Some(m) = mark_pos {
        let num = format!("{}", m + 1);
        let badge_bg = if is_picked { c.on_picked } else { c.picked };
        let badge_fg = if is_picked { &c.picked_cg } else { &c.on_picked_cg };
        fill_rounded_rect(cg, left_x, draw_y + (row_h - 18.0) / 2.0, 20.0, 18.0, 4.0, badge_bg);
        draw_ct_text(
            cg,
            &num,
            left_x + 6.0,
            draw_y + (row_h - 18.0) / 2.0,
            14.0,
            18.0,
            f.badge,
            badge_fg,
            false,
        );
        left_x += 26.0;
    }

    let age = format_age(clip.time, now);
    let age_w = measure_ct_text(&age, f.small, fg_quiet);
    let right_x = w - 16.0 - age_w;
    draw_ct_text(cg, &age, right_x, draw_y, age_w + 4.0, row_h, f.small, fg_quiet, false);
    let mut text_right = right_x - 10.0;
    if clip.pinned {
        fill_circle(
            cg,
            text_right - 7.0,
            draw_y + row_h / 2.0,
            3.0,
            if is_picked { c.on_picked } else { c.accent },
        );
        text_right -= 16.0;
    }

    if clip.kind == Kind::Image {
        let max_w = f64::from(PREVIEW.0);
        let max_h = f64::from(PREVIEW.1);
        if let Some((img, (pw, ph))) = preview_img {
            let aspect = f64::from(pw) / f64::from(ph.max(1));
            let (dw, dh) = if aspect > max_w / max_h {
                (max_w, (max_w / aspect).max(1.0))
            } else {
                ((max_h * aspect).max(1.0), max_h)
            };
            let iy = draw_y + (row_h - dh) / 2.0;
            CGContext::save_g_state(Some(cg));
            CGContext::translate_ctm(Some(cg), left_x, iy + dh);
            CGContext::scale_ctm(Some(cg), 1.0, -1.0);
            CGContext::draw_image(
                Some(cg),
                CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(dw, dh)),
                Some(img),
            );
            CGContext::restore_g_state(Some(cg));
            left_x += dw + 12.0;
        } else {
            fill_rounded_rect(cg, left_x, draw_y + 4.0, 96.0, row_h - 8.0, 4.0, c.raised);
            left_x += 108.0;
        }
        let avail = (text_right - left_x).max(0.0);
        draw_ct_text(cg, title, left_x, draw_y + 12.0, avail, 20.0, f.row, fg, true);
        draw_ct_text(cg, &sub, left_x, draw_y + 34.0, avail, 18.0, f.small, fg_quiet, true);
    } else {
        if clip.kind == Kind::Text
            && let Some(rgba) = parse_hex_color(clip.preview)
        {
            draw_color_swatch(cg, c, left_x, draw_y + (row_h - SWATCH_SIZE) / 2.0, rgba, is_picked);
            left_x += SWATCH_SIZE + 12.0;
        }
        let mut avail = (text_right - left_x).max(0.0);
        if !sub.is_empty() {
            let sub_w = measure_ct_text(&sub, f.small, fg_quiet);
            draw_ct_text(
                cg,
                &sub,
                (text_right - sub_w).max(left_x),
                draw_y,
                sub_w + 4.0,
                row_h,
                f.small,
                fg_quiet,
                false,
            );
            avail = (avail - sub_w - 8.0).max(0.0);
        }
        let ranges = if query.is_empty() { Vec::new() } else { match_ranges_utf16(title, query) };
        let (hl_color, underline) = if is_picked {
            (None, f.underline_single)
        } else {
            (Some(&c.accent_cg), null())
        };
        draw_ct_text_highlighted(
            cg,
            title,
            left_x,
            draw_y,
            avail,
            row_h,
            f.row,
            fg,
            &ranges,
            f.row_bold,
            hl_color,
            underline,
        );
    }
}

/// Renders Frame 1 into a CPU pixel buffer on a background thread in parallel with `NSApplication`
/// initialization so Emoji/CJK font loading overlaps AppKit startup.
fn render_initial_frame(
    fonts: &Fonts,
    settings: &Settings,
    list_bytes: Vec<u8>,
) -> Option<PreRenderedFrame> {
    let dark = system_is_dark();
    let scale = super::display_scale().max(1.0);
    let scale_f = f64::from(scale);
    let w = f64::from(settings.size.0.max(SIZE_MIN.0));
    let h = f64::from(settings.size.1.max(SIZE_MIN.1));
    let pw = (w * scale_f).round().max(1.0) as usize;
    let ph = (h * scale_f).round().max(1.0) as usize;
    let space = CGColorSpace::new_device_rgb()?;
    let cg_ptr = unsafe {
        CGBitmapContextCreate(
            std::ptr::null_mut(),
            pw,
            ph,
            8,
            0,
            &*space as *const CGColorSpace,
            K_CG_BITMAP_BGRA_OPAQUE,
        )
    };
    if cg_ptr.is_null() {
        return None;
    }

    let mut index = Index::from_bytes(list_bytes);
    index.set_pins_on_top(settings.pins_on_top);
    let count = index.matches().len();
    let first_hash = if count > 0 { index.hash(index.matches()[0]) } else { 0 };
    let theme = Theme::new(dark);

    if let Some(cg) = unsafe { cg_ptr.as_ref() } {
        CGContext::translate_ctm(Some(cg), 0.0, ph as f64);
        CGContext::scale_ctm(Some(cg), scale_f, -scale_f);
        draw_list_chrome(cg, w, h, fonts, &theme, None, KindFilter::All);

        let list_top = FIELD_HEIGHT + 1.0;
        let list_h = (h - list_top).max(0.0);
        let now = now_ms();

        CGContext::save_g_state(Some(cg));
        CGContext::clip_to_rect(
            Some(cg),
            CGRect::new(CGPoint::new(0.0, list_top), CGSize::new(w, list_h)),
        );

        if count == 0 {
            draw_ct_text(
                cg,
                "Nothing copied yet",
                16.0,
                list_top + 14.0,
                w - 32.0,
                24.0,
                fonts.row,
                &theme.quiet_cg,
                true,
            );
        } else {
            let mut total_height = 0.0;
            for (i, &at) in index.matches().iter().enumerate() {
                let row_h = if index.kind(at) == Kind::Image { PICTURE_ROW_HEIGHT } else { ROW_HEIGHT };
                if total_height < list_h {
                    draw_list_row(
                        cg,
                        fonts,
                        &theme,
                        w,
                        i,
                        list_top + total_height,
                        row_h,
                        i == 0,
                        settings.stripes,
                        None,
                        index.row(at),
                        "",
                        now,
                        None,
                    );
                }
                total_height += row_h;
            }
            if total_height > list_h && list_h > 20.0 {
                let thumb_h = ((list_h / total_height) * list_h).clamp(24.0, list_h);
                fill_rounded_rect(cg, w - 6.0, list_top, 4.0, thumb_h, 2.0, theme.edge);
            }
        }
        CGContext::restore_g_state(Some(cg));
    }
    let image = unsafe { CGBitmapContextCreateImage(cg_ptr) };
    unsafe { CFRelease(cg_ptr.cast::<c_void>()) };
    if image.is_null() {
        return None;
    }

    Some(PreRenderedFrame {
        image,
        w,
        h,
        scale_bits: scale.to_bits(),
        dark,
        stripes: settings.stripes,
        pins_on_top: settings.pins_on_top,
        count,
        first_hash,
    })
}

fn draw_list_into(ui: &Ui, cg: &CGContext, w: f64, h: f64, scale: f32, dark: bool) {
    let c = ui.theme(dark);
    let f = &ui.fonts;
    let mut state = ui.state.borrow_mut();

    let kind_filter = state.effective_kind();
    draw_list_chrome(cg, w, h, f, c, Some(&state.query), kind_filter);

    // Rows viewport
    let list_top = FIELD_HEIGHT + 1.0;
    let list_h = (h - list_top).max(0.0);
    let count = state.row_count();
    let now = now_ms();

    CGContext::save_g_state(Some(cg));
    CGContext::clip_to_rect(Some(cg), CGRect::new(CGPoint::new(0.0, list_top), CGSize::new(w, list_h)));

    if count == 0 {
        let empty = if state.is_default_view() {
            "Nothing copied yet"
        } else {
            "No matches"
        };
        draw_ct_text(cg, empty, 16.0, list_top + 14.0, w - 32.0, 24.0, f.row, &c.quiet_cg, true);
    } else {
        let first = state.first_visible_row();
        let view_bottom = state.scroll_y + list_h;
        let stripes = state.panel.settings.stripes;

        for i in first..count {
            let row_y = state.row_tops[i];
            if row_y >= view_bottom {
                break;
            }
            let row_h = state.row_height(i);
            let draw_y = list_top + (row_y - state.scroll_y);
            let is_picked = i == state.picked;

            let (hash, time, pinned, kind) = {
                let clip = state.row(i);
                (clip.hash, clip.time, clip.pinned, clip.kind)
            };
            let mark_pos = state.marked.iter().position(|&h| h == hash);
            let preview = if kind == Kind::Image {
                state.preview_for(hash, time, pinned, scale)
            } else {
                None
            };
            let clip = state.row(i);
            draw_list_row(
                cg,
                f,
                c,
                w,
                i,
                draw_y,
                row_h,
                is_picked,
                stripes,
                mark_pos,
                clip,
                &state.query.text,
                now,
                preview.as_ref().map(|(img, size)| (&**img, *size)),
            );
        }

        // Scrollbar thumb
        if state.total_height > list_h && list_h > 20.0 {
            let thumb_h = ((list_h / state.total_height) * list_h).clamp(24.0, list_h);
            let max_scroll = (state.total_height - list_h).max(1.0);
            let thumb_y = list_top + (state.scroll_y / max_scroll) * (list_h - thumb_h);
            fill_rounded_rect(cg, w - 6.0, thumb_y, 4.0, thumb_h, 2.0, c.edge);
        }
    }

    CGContext::restore_g_state(Some(cg));

    // Overlays (Shortcuts / Delete confirmation / Full item preview)
    if let Some(over) = &state.over {
        fill_rect(cg, 0.0, 0.0, w, h, c.dim);
        let draw_card = |card_w: f64, card_h: f64| {
            let cx = ((w - card_w) / 2.0).floor();
            let cy = ((h - card_h) / 2.0).floor();
            fill_rounded_rect(cg, cx, cy, card_w, card_h, 10.0, c.ground);
            stroke_rounded_rect(cg, cx, cy, card_w, card_h, 10.0, c.edge);
            (cx, cy)
        };
        match over {
            Over::Preview(preview) => {
                draw_preview_overlay(cg, f, c, (w, h), scale, state.panel.settings.paste, preview);
            }
            Over::Shortcuts => {
                let card_w = (w - 64.0).clamp(260.0, 360.0);
                let (cx, cy) = draw_card(card_w, 212.0);
                let lines = [
                    ("Paste", "↩"),
                    ("Paste plain text", "⇧↩"),
                    ("Preview", "Space / F3"),
                    ("Mark multiple", "⇥"),
                    ("Filter by type", "⌃⇥"),
                    ("Pin or unpin", "⌘P"),
                    ("Delete", "⇧⌫"),
                    ("Settings", "⌘,"),
                ];
                for (idx, (label, key)) in lines.iter().enumerate() {
                    let y = cy + 12.0 + idx as f64 * 24.0;
                    let key_w = measure_ct_text(key, f.small, &c.subtle_cg);
                    let label_w = (card_w - 36.0 - key_w - 12.0).max(40.0);
                    draw_ct_text(cg, label, cx + 18.0, y, label_w, 20.0, f.row, &c.text_cg, true);
                    draw_ct_text(cg, key, cx + card_w - 18.0 - key_w, y, key_w + 4.0, 20.0, f.small, &c.subtle_cg, false);
                }
            }
            Over::Delete { hashes, preview, pause } => {
                let card_w = (w - 64.0).clamp(260.0, 360.0);
                let (cx, cy) = draw_card(card_w, 140.0);
                let title = if hashes.len() == 1 {
                    "Delete this clip?".into()
                } else {
                    format!("Delete {} clips?", hashes.len())
                };
                draw_ct_text(cg, &title, cx + 18.0, cy + 18.0, card_w - 36.0, 22.0, f.row, &c.text_cg, true);
                if let Some(p) = preview {
                    draw_ct_text(cg, p, cx + 18.0, cy + 46.0, card_w - 36.0, 20.0, f.small, &c.subtle_cg, true);
                }
                let pause_label = if *pause {
                    "[x] Pause delete confirmation for 10 min (Space)"
                } else {
                    "[ ] Pause delete confirmation for 10 min (Space)"
                };
                draw_ct_text(cg, pause_label, cx + 18.0, cy + 74.0, card_w - 36.0, 20.0, f.small, &c.quiet_cg, true);
                draw_ct_text(
                    cg,
                    "Return to delete  ·  Esc to cancel",
                    cx + 18.0,
                    cy + 106.0,
                    card_w - 36.0,
                    20.0,
                    f.small,
                    &c.problem_cg,
                    true,
                );
            }
        }
    }
}

fn draw_preview_overlay(
    cg: &CGContext,
    f: &Fonts,
    c: &Theme,
    size: (f64, f64),
    scale: f32,
    paste: bool,
    preview: &MacPreview,
) {
    let (w, h) = size;
    let (cx, cy, card_w, card_h) = preview_card_rect(w, h);
    fill_rounded_rect(cg, cx, cy, card_w, card_h, 10.0, c.ground);
    stroke_rounded_rect(cg, cx, cy, card_w, card_h, 10.0, c.edge);

    let title = preview.overlay.title();
    let meta = preview.overlay.meta();
    let meta_w = measure_ct_text(meta, f.small, &c.subtle_cg);
    let title_w = (card_w - 32.0 - meta_w - 12.0).max(40.0);
    draw_ct_text(cg, title, cx + 16.0, cy + 10.0, title_w, 20.0, f.row, &c.text_cg, true);
    if !meta.is_empty() {
        draw_ct_text(cg, meta, cx + card_w - 16.0 - meta_w, cy + 11.0, meta_w + 4.0, 18.0, f.small, &c.subtle_cg, false);
    }
    fill_rect(cg, cx, cy + 40.0, card_w, 1.0, c.line);

    let body_top = cy + 41.0;
    let body_h = (card_h - 72.0).max(40.0);
    let draw_status = |msg: &str| {
        draw_ct_text(cg, msg, cx + 16.0, body_top + (body_h - 20.0) / 2.0, card_w - 32.0, 20.0, f.row, &c.quiet_cg, true);
    };

    CGContext::save_g_state(Some(cg));
    CGContext::clip_to_rect(Some(cg), CGRect::new(CGPoint::new(cx, body_top), CGSize::new(card_w, body_h)));

    match &preview.overlay.body {
        PreviewBody::Loading => draw_status("Loading…"),
        PreviewBody::Missing => draw_status("This item is no longer in the history."),
        PreviewBody::Image { image: None, .. } => draw_status("Preview unavailable"),
        PreviewBody::Text { content, truncation_note, .. } => {
            let lines = &preview.lines;
            let inner_top = body_top + 8.0;
            let inner_h = preview_body_height(card_h);
            let total_lines = lines.len() + if truncation_note.is_some() { 2 } else { 0 };
            let total_h = total_lines as f64 * PREVIEW_LINE_HEIGHT;
            let scroll = preview.scroll_y.clamp(0.0, (total_h - inner_h).max(0.0));
            let first = (scroll / PREVIEW_LINE_HEIGHT).floor().max(0.0) as usize;
            let visible = (inner_h / PREVIEW_LINE_HEIGHT).ceil().max(1.0) as usize + 2;
            let text_w = preview_text_width(card_w);

            for (idx, range) in lines.iter().enumerate().take((first + visible).min(lines.len())).skip(first) {
                if let Some(line) = content.get(range.clone())
                    && !line.is_empty()
                {
                    let ly = inner_top + idx as f64 * PREVIEW_LINE_HEIGHT - scroll;
                    draw_ct_text(cg, line, cx + 16.0, ly, text_w, PREVIEW_LINE_HEIGHT, f.small, &c.text_cg, false);
                }
            }
            if let Some(note) = truncation_note {
                let note_y = inner_top + (lines.len() + 1) as f64 * PREVIEW_LINE_HEIGHT - scroll;
                if note_y + PREVIEW_LINE_HEIGHT >= body_top && note_y <= body_top + body_h {
                    draw_ct_text(cg, note, cx + 16.0, note_y, text_w, PREVIEW_LINE_HEIGHT, f.small, &c.quiet_cg, true);
                }
            }
            if total_h > inner_h && inner_h > 20.0 {
                let thumb_h = ((inner_h / total_h) * body_h).clamp(24.0, body_h);
                let max_s = (total_h - inner_h).max(1.0);
                let thumb_y = body_top + (scroll / max_s) * (body_h - thumb_h);
                fill_rounded_rect(cg, cx + card_w - 8.0, thumb_y, 4.0, thumb_h, 2.0, c.edge);
            }
        }
        PreviewBody::Image { image: Some((img, px)), .. } => {
            let room = ((card_w - 32.0).max(64.0) as f32, (body_h - 16.0).max(64.0) as f32);
            let (dw_f, dh_f) = inspect::fit_within(*px, scale, room);
            let (dw, dh) = (f64::from(dw_f), f64::from(dh_f));
            let ix = cx + ((card_w - dw) / 2.0).floor();
            let iy = body_top + ((body_h - dh) / 2.0).floor();
            CGContext::save_g_state(Some(cg));
            CGContext::translate_ctm(Some(cg), ix, iy + dh);
            CGContext::scale_ctm(Some(cg), 1.0, -1.0);
            CGContext::draw_image(
                Some(cg),
                CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(dw, dh)),
                Some(&**img),
            );
            CGContext::restore_g_state(Some(cg));
        }
    }

    CGContext::restore_g_state(Some(cg));

    let footer_y = cy + card_h - 30.0;
    fill_rect(cg, cx, footer_y - 1.0, card_w, 1.0, c.line);
    if !preview.overlay.is_missing() {
        let left = if paste { "Paste  ↩" } else { "Copy  ↩" };
        draw_ct_text(cg, left, cx + 16.0, footer_y + 6.0, 140.0, 18.0, f.small, &c.quiet_cg, false);
    }
    let right = "Close  Esc / Space / F3";
    let right_w = measure_ct_text(right, f.small, &c.quiet_cg);
    draw_ct_text(cg, right, cx + card_w - 16.0 - right_w, footer_y + 6.0, right_w + 4.0, 18.0, f.small, &c.quiet_cg, false);
}

fn settings_layout(state: &PickerState) -> Vec<(Setting, NSRect)> {
    use Setting::*;
    let left_x = 20.0;
    let right_x = 364.0;
    let col_w = 320.0;
    let mut rows = Vec::new();
    let mut ly = 44.0;
    let mut ry = 44.0;
    for setting in state.all_settings() {
        match setting {
            Hotkey | ResetHotkey | AtCursor | Paste | Stripes | PinsOnTop | AskDelete | ResetSize | Items
            | Megabytes | Days => {
                rows.push((setting, NSRect::new(NSPoint::new(left_x, ly), NSSize::new(col_w, 30.0))));
                ly += 34.0;
            }
            OpenFile => {
                rows.push((
                    setting,
                    NSRect::new(NSPoint::new(left_x, SETTINGS_HEIGHT - 48.0), NSSize::new(col_w, 28.0)),
                ));
            }
            MemoryOnly | DeleteFromDisk | SkipPrivate | SkipSecrets | IgnorePrograms => {
                rows.push((setting, NSRect::new(NSPoint::new(right_x, ry), NSSize::new(col_w, 30.0))));
                ry += if setting == SkipSecrets { 68.0 } else { 34.0 };
            }
            Program(_) => {
                let y = ry - state.settings_scroll;
                rows.push((setting, NSRect::new(NSPoint::new(right_x, y), NSSize::new(col_w, 26.0))));
                ry += 28.0;
            }
        }
    }
    rows
}

fn draw_settings_into(ui: &Ui, cg: &CGContext, w: f64, h: f64, dark: bool) {
    let c = ui.theme(dark);
    let f = &ui.fonts;
    fill_rect(cg, 0.0, 0.0, w, h, c.ground);
    CGContext::set_text_matrix(
        Some(cg),
        CGAffineTransform { a: 1.0, b: 0.0, c: 0.0, d: -1.0, tx: 0.0, ty: 0.0 },
    );

    draw_ct_text(cg, "LIST & LIMITS", 20.0, 16.0, 300.0, 20.0, f.badge, &c.quiet_cg, false);
    draw_ct_text(cg, "PRIVACY", 364.0, 16.0, 300.0, 20.0, f.badge, &c.quiet_cg, false);

    let state = ui.state.borrow();
    let s = &state.panel.settings;
    for (setting, rect) in settings_layout(&state) {
        let focused = state.settings_focus == Some(setting);
        if focused {
            fill_rounded_rect(
                cg,
                rect.origin.x,
                rect.origin.y,
                rect.size.width,
                rect.size.height,
                6.0,
                c.accent_fill,
            );
        }
        let (label, value): (String, String) = match setting {
            Setting::Hotkey => (
                "Open Clept".into(),
                if state.recording { "Press the keys".into() } else { s.hotkey.shown() },
            ),
            Setting::ResetHotkey => ("Reset shortcut".into(), Settings::default().hotkey.shown()),
            Setting::AtCursor => ("Open where you type".into(), if s.at_cursor { "On" } else { "Off" }.into()),
            Setting::Paste => ("Paste on Return".into(), if s.paste { "On" } else { "Off" }.into()),
            Setting::Stripes => ("Striped rows".into(), if s.stripes { "On" } else { "Off" }.into()),
            Setting::PinsOnTop => ("Pins on top".into(), if s.pins_on_top { "On" } else { "Off" }.into()),
            Setting::AskDelete => ("Ask before deleting".into(), if s.ask_delete { "On" } else { "Off" }.into()),
            Setting::ResetSize => ("Reset window size".into(), format!("{} × {}", s.size.0, s.size.1)),
            Setting::Items => ("Items".into(), format!("{}", s.items)),
            Setting::Megabytes => ("Size".into(), format!("{} MB", s.megabytes)),
            Setting::Days => ("Age".into(), format!("{} days", s.days)),
            Setting::MemoryOnly => ("Save nothing to disk".into(), if s.memory_only { "On" } else { "Off" }.into()),
            Setting::DeleteFromDisk => (
                if state.confirming { "Press again to delete" } else { "Items still on disk" }.into(),
                format!("Delete {}", state.panel.left_on_disk),
            ),
            Setting::SkipPrivate => ("Skip private copies".into(), if s.skip_private { "On" } else { "Off" }.into()),
            Setting::SkipSecrets => ("Skip secrets".into(), if s.skip_secrets { "On" } else { "Off" }.into()),
            Setting::IgnorePrograms => ("Ignore some programs".into(), if s.ignore_programs { "On" } else { "Off" }.into()),
            Setting::Program(i) => {
                let p = &state.programs[i];
                let on = s.chose(&p.file);
                (p.name.clone(), if on { "Ignored" } else { "Kept" }.into())
            }
            Setting::OpenFile => ("Open settings file".into(), "settings.txt".into()),
        };

        let val_w = measure_ct_text(&value, f.small, &c.subtle_cg);
        let label_w = (rect.size.width - val_w - 24.0).max(60.0);
        draw_ct_text(
            cg,
            &label,
            rect.origin.x + 8.0,
            rect.origin.y,
            label_w,
            rect.size.height,
            f.row,
            if setting == Setting::DeleteFromDisk && state.confirming { &c.problem_cg } else { &c.text_cg },
            true,
        );
        let val_color = if (setting == Setting::Hotkey && state.recording)
            || value == "On"
            || value == "Ignored"
        {
            &c.accent_cg
        } else {
            &c.subtle_cg
        };
        draw_ct_text(
            cg,
            &value,
            rect.origin.x + rect.size.width - val_w - 8.0,
            rect.origin.y,
            val_w + 4.0,
            rect.size.height,
            f.small,
            val_color,
            false,
        );
        if setting == Setting::SkipSecrets {
            draw_ct_text(
                cg,
                "Skips API keys, tokens, and private keys.",
                rect.origin.x + 8.0,
                rect.origin.y + 30.0,
                rect.size.width - 16.0,
                16.0,
                f.small,
                &c.quiet_cg,
                true,
            );
            draw_ct_text(
                cg,
                "Add ignore-regex lines in settings.txt.",
                rect.origin.x + 8.0,
                rect.origin.y + 46.0,
                rect.size.width - 16.0,
                16.0,
                f.small,
                &c.quiet_cg,
                true,
            );
        }
    }
}

// ---- Objective-C subclasses ------------------------------------------------------

define_class!(
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "CleptNativePanel"]
    #[ivars = ()]
    struct CleptPanel;

    impl CleptPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            false
        }
    }
);

impl CleptPanel {
    fn new(
        mtm: MainThreadMarker,
        rect: NSRect,
        style: NSWindowStyleMask,
        defer: bool,
    ) -> Retained<Self> {
        unsafe {
            msg_send![
                super(CleptPanel::alloc(mtm).set_ivars(())),
                initWithContentRect: rect,
                styleMask: style,
                backing: NSBackingStoreType::Buffered,
                defer: defer,
            ]
        }
    }
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "CleptListView"]
    #[ivars = ()]
    struct CleptListView;

    impl CleptListView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            if event.modifierFlags().contains(NSEventModifierFlags::Command) {
                with_ui(|ui| ui.handle_list_key(event));
                true
            } else {
                false
            }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            with_ui(|ui| ui.handle_list_key(event));
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let pt = self.convertPoint_fromView(event.locationInWindow(), None);
            let mods = event.modifierFlags();
            with_ui(|ui| ui.handle_list_mouse_down(pt, mods));
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let dy = if event.hasPreciseScrollingDeltas() {
                event.scrollingDeltaY()
            } else {
                event.scrollingDeltaY() * 18.0
            };
            with_ui(|ui| ui.handle_list_scroll(dy));
        }
    }
);

impl CleptListView {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        unsafe { msg_send![super(CleptListView::alloc(mtm).set_ivars(())), initWithFrame: frame] }
    }
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "CleptSettingsView"]
    #[ivars = ()]
    struct CleptSettingsView;

    impl CleptSettingsView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            let handle = with_ui(|ui| {
                let s = ui.state.borrow();
                s.settings_open
                    && (s.recording || event.modifierFlags().contains(NSEventModifierFlags::Command))
            })
            .unwrap_or(false);
            if handle {
                with_ui(|ui| ui.handle_settings_key(event));
                true
            } else {
                false
            }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            with_ui(|ui| ui.handle_settings_key(event));
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let pt = self.convertPoint_fromView(event.locationInWindow(), None);
            with_ui(|ui| ui.handle_settings_click(pt));
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let dy = if event.hasPreciseScrollingDeltas() {
                event.scrollingDeltaY()
            } else {
                event.scrollingDeltaY() * 18.0
            };
            with_ui(|ui| {
                {
                    let mut s = ui.state.borrow_mut();
                    s.settings_scroll = (s.settings_scroll - dy).max(0.0);
                }
                ui.redraw_settings();
            });
        }
    }
);

impl CleptSettingsView {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        unsafe { msg_send![super(CleptSettingsView::alloc(mtm).set_ivars(())), initWithFrame: frame] }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "CleptWindowDelegate"]
    #[ivars = bool]
    struct CleptWindowDelegate;

    unsafe impl NSObjectProtocol for CleptWindowDelegate {}

    unsafe impl NSWindowDelegate for CleptWindowDelegate {
        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, _note: &NSNotification) {
            let is_settings = *self.ivars();
            with_ui(|ui| {
                if is_settings {
                    ui.state.borrow_mut().let_go_settings();
                    ui.redraw_settings();
                } else if ui.state.borrow().open {
                    ui.hide_list(true);
                }
            });
        }

        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _note: &NSNotification) {
            let is_settings = *self.ivars();
            with_ui(|ui| {
                if is_settings {
                    ui.hide_settings();
                } else {
                    ui.hide_list(true);
                }
            });
        }

        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _note: &NSNotification) {
            if *self.ivars() {
                return;
            }
            with_ui(|ui| {
                let save = {
                    let mut s = ui.state.borrow_mut();
                    if !s.open || s.resizing_programmatically {
                        return;
                    }
                    let size = ui.list_panel.frame().size;
                    let w = size.width.round().max(f64::from(SIZE_MIN.0));
                    let h = size.height.round().max(f64::from(SIZE_MIN.1));
                    if (s.size.0 - w).abs() > 0.5 || (s.size.1 - h).abs() > 0.5 {
                        s.size = (w, h);
                        s.clean_surface = None;
                        s.clamp_scroll();
                        let next = (w as u16, h as u16);
                        if s.panel.settings.size != next {
                            s.panel.settings.size = next;
                            Some(s.panel.settings.clone())
                        } else {
                            None
                        }
                    } else {
                        return;
                    }
                };
                if let Some(settings) = save {
                    tell(ToTray::Settings(settings));
                }
                ui.redraw_list();
            });
        }
    }
);

impl CleptWindowDelegate {
    fn new(mtm: MainThreadMarker, is_settings: bool) -> Retained<Self> {
        unsafe { msg_send![super(CleptWindowDelegate::alloc(mtm).set_ivars(is_settings)), init] }
    }
}

/// Runs the native macOS picker process (`clept picker`).
pub fn run() {
    let launch = Interaction::begin();
    find_graphics();

    // Initialize CoreText fonts and pre-render Frame 1 in parallel with NSApplication startup.
    let (fonts_tx, fonts_rx) = mpsc::sync_channel(1);
    let (pre_req_tx, pre_req_rx) = mpsc::sync_channel::<(Settings, Vec<u8>)>(1);
    let (pre_res_tx, pre_res_rx) = mpsc::sync_channel::<Option<PreRenderedFrame>>(1);
    std::thread::spawn(move || {
        let fonts = Arc::new(Fonts::new());
        let _ = fonts_tx.send(Arc::clone(&fonts));
        let frame = pre_req_rx
            .recv()
            .ok()
            .and_then(|(settings, list_bytes)| render_initial_frame(&fonts, &settings, list_bytes));
        let _ = pre_res_tx.send(frame);
    });

    // Start draining stdin immediately while AppKit initializes on the main thread.
    std::thread::spawn(move || {
        promote_thread();
        let mut pipe = std::io::stdin().lock();
        let mut pre_settings: Option<Settings> = None;
        let mut pre_req_tx = Some(pre_req_tx);
        while let Ok(message) = ToWindow::receive(&mut pipe) {
            if pre_req_tx.is_some() {
                match &message {
                    ToWindow::Settings(panel) => pre_settings = Some(panel.settings.clone()),
                    ToWindow::ListPrefix(bytes) | ToWindow::List(bytes, _) => {
                        if let Some(settings) = pre_settings.take()
                            && let Some(tx) = pre_req_tx.take()
                        {
                            let _ = tx.send((settings, bytes.clone()));
                        }
                    }
                    ToWindow::Show(_) | ToWindow::Prepare => {
                        pre_req_tx = None;
                    }
                    _ => {}
                }
            }
            let terminal = matches!(message, ToWindow::Show(_) | ToWindow::Prepare);
            lock(&INBOX).push_back(message);
            if terminal {
                let (m, cv) = &INITIAL_READY;
                *lock(m) = true;
                cv.notify_all();
            }
            on_main(|_| drain_inbox());
        }
        drop(pre_req_tx);
        QUITTING.store(true, Ordering::Release);
        let (m, cv) = &INITIAL_READY;
        *lock(m) = true;
        cv.notify_all();
        on_main(stop_app);
    });

    let mtm = MainThreadMarker::new().expect("macOS picker runs on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.finishLaunching();

    let ui = Ui::new(mtm, launch, fonts_rx, pre_res_rx);

    // Wait briefly for the initial Settings + ListPrefix + Show/Prepare burst so Frame 1 reaches
    // WindowServer before entering app.run().
    {
        let (m, cv) = &INITIAL_READY;
        let guard = lock(m);
        if !*guard {
            let _ = cv.wait_timeout(guard, Duration::from_millis(30));
        }
    }

    HOST.with(|slot| *slot.borrow_mut() = Some(ui));

    drain_inbox();
    if QUITTING.load(Ordering::Acquire) {
        return;
    }

    app.run();
    HOST.with(|slot| *slot.borrow_mut() = None);
}
