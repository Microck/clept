//! The list on Wayland, where a program may neither place its own window nor take the keyboard. Two
//! kinds of surface can do both, and Rune's windows are neither, so this draws the list into them.
//!
//! - The popup of an input method, which the desktop puts at the text cursor. Sway, Hyprland, niri and
//!   COSMIC have it. The program the user came from keeps the focus.
//! - A surface over the whole screen that nobody sees (layer-shell). It has the keyboard, it learns
//!   where the pointer is, and the list lies on it there. A click beside the list closes it.
//!
//! GNOME has neither. There, and on X11, Rune's own window shows the list. The settings are always
//! Rune's own window.
//!
//! A drag moves only the right and the bottom edge: the desktop decides where the popup's corner is, and
//! on both surfaces it counts the pointer from there.

use std::cell::RefCell;
use std::io::ErrorKind;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, mpsc};
use std::time::{Duration, Instant};

use clept::picker::{Page, Spot, ToWindow};
use clept::settings::{SIZE_MIN, Settings};
use rune::raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use rune::text::TextSystem;
use rune::{App, AppSpec, CpuFirst, Cx, El, Env, Ime, Key, KeyEvent, PhysicalInput, ResizeEdge, RunOptions, Runtime, Tx, WindowHandle, WindowOptions, WindowSpec, col, row, text};
use rune_dbus::{PollSource, TryRecv, WakeReceiver, WakeSender, poll_until, wake_channel};
use rune_host::input::dead_key;
use rune_host::platform::layer_shell::{compose, keymap, xkb};
use rune_host::platform::layer_shell_machine::keyboard::compose_action;
use rune_host::platform::preferences;
use rune_host::render::cpu_boot::{CpuPainter, Scene, Target};
use rune_window::keyboard::PhysicalKey;
use rune_window::platform::scancode::PhysicalKeyExtScancode;
use rune_x11::XcbConn;
use rune_x11::xproto::{AtomEnum, PropMode};
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_callback::{self, WlCallback},
    wl_compositor::WlCompositor,
    wl_keyboard::{self, WlKeyboard},
    wl_pointer::{self, WlPointer},
    wl_registry::WlRegistry,
    wl_seat::{self, WlSeat},
    wl_shm::{self, WlShm},
    wl_shm_pool::WlShmPool,
    wl_subcompositor::WlSubcompositor,
    wl_subsurface::WlSubsurface,
    wl_surface::{self, WlSurface},
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ZwpTextInputV3},
};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_keyboard_grab_v2::{self, ZwpInputMethodKeyboardGrabV2},
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
    zwp_input_method_v2::{self, ZwpInputMethodV2},
    zwp_input_popup_surface_v2::{self, ZwpInputPopupSurfaceV2},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use crate::{History, PANEL, colours, place, view};

/// How long the desktop gets to say where the pointer is before the list opens at the top instead.
const POINTER: Duration = Duration::from_millis(40);
/// How long an input popup gets to map or draw before falling back to the layer surface (e.g. Sway 1.9).
const POPUP: Duration = Duration::from_millis(200);
/// The left button of a mouse, as evdev numbers it.
const BUTTON_LEFT: u32 = 0x110;

// connect_to_env takes WAYLAND_SOCKET out of the environment. The list
// and its idle timer must agree even after that connection is made.
pub static WAYLAND: LazyLock<bool> = LazyLock::new(|| {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty()) || std::env::var_os("WAYLAND_SOCKET").is_some()
});

/// Load the first page's dictionaries and fonts while Rune connects to the display.
pub fn preload_text(sample: String) {
    use rune::text::fonts::{fallback::is_pictographic, language, locale::Language};
    use rune::text::fonts::system_fonts::{SYMBOL_FAMILIES, blobs, fontconfig, is_cjk};

    let emoji = sample.chars().any(is_pictographic);
    if !emoji && !sample.chars().any(is_cjk) { return }
    std::thread::spawn(move || {
        // Rune loads the system ICU library on the first complex word break.
        drop(rune::text::segmenter::words(&sample));
        if emoji {
            blobs::preload_paths(fontconfig::family_files(SYMBOL_FAMILIES));
            if let Some((_, paths)) = fontconfig::emoji() {
                blobs::preload_paths(paths);
            }
        }
        // Rune picks a fallback language for each label separately.
        let chosen = language::chosen_tag().and_then(|tag| Language::parse(&tag).ok());
        let mut chars = Vec::new();
        for label in sample.lines() {
            chars.clear();
            chars.extend(label.chars().filter(|&ch| is_cjk(ch)));
            if chars.is_empty() { continue }
            let locale = language::of_text_non_ascii(label, chosen).map(|lang| lang.to_string());
            blobs::preload_paths(fontconfig::fallback_family_files(&chars, locale.as_deref()));
        }
    });
}

/// Something the user did, for the list to hear in the next frame.
type Input = Box<dyn FnOnce(&mut Runtime<History>)>;

enum Order {
    Hear(ToWindow),
    /// The same, and then the list opens.
    Open(ToWindow),
}

/// The list, on a thread of its own.
pub struct List(WakeSender<Order>);

impl List {
    /// None when this desktop has no such surface, or is no Wayland desktop.
    pub fn start() -> Option<List> {
        if !*WAYLAND {
            return None;
        }
        let (orders, received) = wake_channel().ok()?;
        let (tell, ready) = mpsc::channel();
        std::thread::spawn(move || {
            let Some(mut thread) = Thread::new(received) else { return };
            tell.send(()).ok();
            let ended = thread.run();
            eprintln!("clept-window: the Wayland connection ended: {ended:?}");
            std::process::exit(0);
        });
        ready.recv().ok()?;
        Some(List(orders))
    }

    /// Takes what is for the list. The rest is for the window with the settings.
    pub fn take(&self, message: ToWindow) -> Option<ToWindow> {
        let rest = match &message {
            ToWindow::Settings(_) => Some(message.clone()),
            ToWindow::List(..)
            | ToWindow::ListPrefix(_)
            | ToWindow::Prepare
            | ToWindow::Preview { .. }
            | ToWindow::PreloadPreview { .. }
            | ToWindow::Inspected(_)
            | ToWindow::Show(Page::List { .. }) => None,
            ToWindow::WinV | ToWindow::Show(Page::Settings) => return Some(message),
        };
        let opens = matches!(message, ToWindow::Show(_));
        self.0.send(if opens { Order::Open(message) } else { Order::Hear(message) }).ok();
        rest
    }
}

struct Globals {
    compositor: WlCompositor,
    shm: WlShm,
    seat: WlSeat,
    viewporter: WpViewporter,
    fractional: Option<WpFractionalScaleManagerV1>,
    cursors: Option<WpCursorShapeManagerV1>,
    texts: Option<ZwpTextInputManagerV3>,
    layers: (ZwlrLayerShellV1, WlSubcompositor),
    methods: Option<ZwpInputMethodManagerV2>,
}

/// Clept is the input method of this seat.
struct Method {
    method: ZwpInputMethodV2,
    /// A text field has the keyboard, as of the last `Done`, and as of what came after it.
    active: bool,
    next: bool,
    /// How many `Done` came. The desktop ignores what is based on an older one.
    serial: u32,
}

enum Place {
    Popup { popup: ZwpInputPopupSurfaceV2, grab: ZwpInputMethodKeyboardGrabV2 },
    Screen { layer: ZwlrLayerSurfaceV1, ground: WlSurface, viewport: WpViewport, on_it: WlSubsurface },
}

/// The surfaces while the list is open.
struct Shown {
    surface: WlSurface,
    viewport: WpViewport,
    fractional: Option<WpFractionalScaleV1>,
    place: Place,
    /// Where the list is on the screen's surface. None until that is known. A popup is at 0, 0.
    at: Option<(i32, i32)>,
}

impl Shown {
    fn close(self) {
        if let Some(fractional) = self.fractional {
            fractional.destroy();
        }
        self.viewport.destroy();
        match self.place {
            Place::Popup { popup, grab } => {
                grab.release();
                popup.destroy();
                self.surface.destroy();
            }
            Place::Screen { layer, ground, viewport, on_it } => {
                on_it.destroy();
                self.surface.destroy();
                viewport.destroy();
                layer.destroy();
                ground.destroy();
            }
        }
    }
}

/// Ask the X11 window manager to honour the user's placement. Use Rune's own
/// connection so the hint follows its size limits and precedes its first map.
pub fn keep_place(list: &WindowHandle) {
    let Ok(RawWindowHandle::Xcb(window)) = list.with_raw_handle(|h| h.as_raw()) else { return };
    let id = window.window.get();
    let placed = list.with_raw_display_handle(|handle| -> Result<(), Box<dyn std::error::Error>> {
        let RawDisplayHandle::Xcb(display) = handle.as_raw() else { return Ok(()) };
        // The display owns the connection for the duration of this callback.
        let x = unsafe { XcbConn::borrow_raw(display.connection.ok_or("no X11 connection")?.as_ptr())? };
        let (name, kind) = (AtomEnum::WM_NORMAL_HINTS, AtomEnum::WM_SIZE_HINTS);
        // ICCCM 4.1.2.3. Keep all 18 words of Rune's hints, setting just USPosition.
        let reply = x.get_property(false, id, name, kind, 0, 18)?.reply()?;
        let mut hints: Vec<_> = reply.value32().ok_or("no size hints")?.collect();
        if hints.len() != 18 { return Err("invalid size hints".into()) }
        hints[0] |= 1;
        Ok(x.change_property32(PropMode::REPLACE, id, name, kind, &hints)?.check()?)
    });
    if let Ok(Err(why)) = placed {
        eprintln!("clept-window: the window manager chooses the place of the list: {why}");
    }
}

/// What the user types on, as the desktop describes it.
struct Keys {
    map: Option<(keymap::CompiledKeymap, xkb::State)>,
    /// Dead keys and the Compose key.
    compose: compose::Slot,
    escape: dead_key::State,
    /// None when held keys do not repeat.
    repeat: Option<(Duration, Duration)>,
    /// The key that repeats, and when next.
    held: Option<(u32, Instant)>,
}

impl Keys {
    fn new_map(&mut self, file: OwnedFd, size: u32) {
        self.map = keymap::read_keymap_fd(file, size).and_then(keymap::compile_keymap).and_then(|map| {
            let state = xkb::State::new(&map.keymap)?;
            Some((map, state))
        });
        self.compose.on_keymap(self.map.is_some());
        self.held = None;
    }

    fn modifiers(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) -> Option<Input> {
        let (map, state) = self.map.as_mut()?;
        state.update_mask(depressed, latched, locked, 0, 0, group);
        let mods = keymap::key_mods(state, map.mod_masks);
        // So that a click knows of Shift and Ctrl.
        Some(Box::new(move |list| list.physical_input(PhysicalInput::Modifiers(mods))))
    }

    /// A key went down or up, or repeats.
    fn key(&mut self, key: u32, pressed: bool, repeats: bool) -> Option<Input> {
        let (map, state) = self.map.as_ref()?;
        // XKB's numbers are evdev's plus 8.
        let code = key.checked_add(8)?;
        if pressed && !repeats {
            let repeats = map.keymap.key_repeats(xkb::Keycode::new(code));
            self.held = self.repeat.filter(|_| repeats).map(|(delay, _)| (key, Instant::now() + delay));
        } else if !pressed && self.held.is_some_and(|(held, _)| held == key) {
            self.held = None;
        }
        let mods = keymap::key_mods(state, map.mod_masks);
        let place = match rune::PhysicalKeyCode::from_scancode(key) {
            PhysicalKey::Code(code) => Some(code),
            _ => None,
        };
        let compose = self.compose.for_key(compose_action(pressed, repeats, mods));
        let (text, event, modifier) = keymap::key_event(state, map.mod_masks, compose, &mut self.escape, code, place, pressed, repeats);
        let Some(key) = place else {
            let event = event.filter(|_| pressed)?;
            return Some(Box::new(move |list| if repeats { list.repeat_key(event) } else { list.key(event) }));
        };
        let base = keymap::unmodified_text(state, code).and_then(|text| text.chars().next());
        let press = PhysicalInput::Key { key, mods, pressed, repeat: repeats, text, consumed_mods: Default::default() };
        Some(Box::new(move |list| _ = list.physical_key_input_with_modifier(press, event, base, modifier)))
    }

    fn repeat_info(&mut self, rate: i32, delay: i32) {
        self.repeat = (rate > 0).then(|| (Duration::from_millis(delay.max(1) as u64), Duration::from_secs(1) / rate as u32));
    }

    /// The held key again, when its time has come.
    fn again(&mut self) -> Option<Input> {
        let now = Instant::now();
        let (key, _) = self.held.filter(|&(_, at)| at <= now)?;
        self.held = self.repeat.map(|(_, every)| (key, now + every));
        self.key(key, true, true)
    }
}

/// The user's own input method, for Chinese and Japanese among others, while the list has the keyboard.
struct Text {
    input: ZwpTextInputV3,
    commit: Option<String>,
    preedit: Option<(String, Option<(usize, usize)>)>,
    /// Where the desktop was last told that the text cursor is.
    area: Option<[i32; 4]>,
}

impl Text {
    fn off(&mut self) {
        self.input.disable();
        self.input.commit();
        self.area = None;
    }
}

struct State {
    globals: Globals,
    /// One invisible pixel, for the screen's surface. It never changes, so it may be shown while in use.
    nothing: Canvas,
    method: Option<Method>,
    text: Option<Text>,
    keyboard: Option<WlKeyboard>,
    pointer: Option<(WlPointer, Option<WpCursorShapeDeviceV1>)>,
    keys: Keys,
    /// Shared with History::hide, which closes them before the tray hears what was picked.
    shown: Rc<RefCell<Option<Shown>>>,
    inputs: Vec<Input>,
    /// The size of the screen's surface.
    screen: (i32, i32),
    /// The user wants the list where they type, and there it is at least where they point.
    at_cursor: bool,
    /// The width and height of the list, at 100% scaling as everything on Wayland.
    size: (i32, i32),
    /// The right and the bottom edge follow the pointer, or one of them, with how far from it each is.
    resizing: Option<[Option<i32>; 2]>,
    /// When to stop waiting for the pointer.
    placed_by: Option<Instant>,
    /// When to give up on an input popup the desktop never mapped or framed.
    popup_by: Option<Instant>,
    /// The open input popup has entered an output, got a cursor rectangle, or finished a frame.
    popup_seen: bool,
    /// This desktop ignores input popups, so use the layer surface instead.
    no_popups: bool,
    /// The pointer is on the list, not beside it. Its last serial is what a new shape needs.
    on_list: bool,
    serial: u32,
    scrolled: f32,
    /// Kept while the list is closed, as the desktop says it only once the list is on a screen.
    scale: f32,
    /// The desktop has not shown the last picture yet.
    drawing: bool,
    /// The list has to close: it lost the keyboard, or the user clicked beside it.
    close: bool,
}

impl State {
    /// Puts the list on the screen's surface.
    fn put(&mut self, pointer: Option<(f64, f64)>) {
        let mut shown = self.shown.borrow_mut();
        let Some(Shown { place: Place::Screen { ground, on_it, .. }, at, .. }) = shown.as_mut() else { return };
        let spot = pointer.map(|(x, y)| Spot { x: x as i32, top: y as i32, bottom: y as i32 });
        let (size, screen) = ((self.size.0 as u16, self.size.1 as u16), (self.screen.0 as u32, self.screen.1 as u32));
        let [x, y, width, height] = place(spot.filter(|_| self.at_cursor), size, ((0, 0), screen), 1.0);
        self.size = (width, height);
        on_it.set_position(x, y);
        ground.commit();
        *at = Some((x, y));
        self.placed_by = None;
    }

    /// An edge was pressed with the pointer at this place on the list.
    fn resize(&mut self, edge: ResizeEdge, (x, y): (f32, f32)) {
        use ResizeEdge::*;
        let right = matches!(edge, East | NorthEast | SouthEast).then_some(self.size.0 - x as i32);
        let bottom = matches!(edge, South | SouthWest | SouthEast).then_some(self.size.1 - y as i32);
        self.resizing = Some([right, bottom]);
    }

    /// The size that goes with the pointer at this place, no larger than what the screen has left.
    fn dragged(&self, [right, bottom]: [Option<i32>; 2], (x, y): (f64, f64)) -> (i32, i32) {
        // Where a popup is on the screen, only the desktop knows.
        let on_screen = self.shown.borrow().as_ref().filter(|shown| matches!(shown.place, Place::Screen { .. })).and_then(|shown| shown.at);
        let max = on_screen.map_or((i32::from(u16::MAX), i32::from(u16::MAX)), |at| (self.screen.0 - at.0, self.screen.1 - at.1));
        let length = |from: Option<i32>, to: f64, now: i32, min: u16, max: i32| from.map_or(now, |from| (to as i32 + from).min(max).max(min.into()));
        (length(right, x, self.size.0, SIZE_MIN.0, max.0), length(bottom, y, self.size.1, SIZE_MIN.1, max.1))
    }

    fn is_ground(&self, surface: &WlSurface) -> bool {
        matches!(&*self.shown.borrow(), Some(Shown { place: Place::Screen { ground, .. }, .. }) if ground == surface)
    }

    fn is_list(&self, surface: &WlSurface) -> bool {
        self.shown.borrow().as_ref().is_some_and(|shown| shown.surface == *surface)
    }

    fn hear(&mut self, input: Option<Input>) {
        // Keys are still on their way when the list has closed.
        if self.shown.borrow().is_some() {
            self.inputs.extend(input);
        }
    }

    /// An empty input does that in the next step.
    fn redraw(&mut self) {
        self.hear(Some(Box::new(|_| {})));
    }

    /// From the keyboard or the input method's grab, which say the same.
    fn modifiers(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) {
        let input = self.keys.modifiers(depressed, latched, locked, group);
        self.hear(input);
    }

    /// From either of the two.
    fn key(&mut self, key: u32, is: wl_keyboard::KeyState) {
        let input = self.keys.key(key, is == wl_keyboard::KeyState::Pressed, false);
        self.hear(input);
    }

    fn pointer_moved(&mut self, x: f64, y: f64) {
        if let Some(edges) = self.resizing {
            let local = if self.on_list {
                (x, y)
            } else if let Some(at) = self.shown.borrow().as_ref().and_then(|shown| shown.at) {
                (x - f64::from(at.0), y - f64::from(at.1))
            } else {
                return;
            };
            self.size = self.dragged(edges, local);
            self.redraw();
        } else if self.on_list {
            self.hear(Some(Box::new(move |list| list.pointer_move(x as f32, y as f32))));
        } else if self.placed_by.is_some() {
            self.put(Some((x, y)));
        }
    }
}

/// Two pictures of the list, so that one can be drawn while the desktop reads the other.
struct Canvas {
    size: (u32, u32),
    file: std::fs::File,
    pool: WlShmPool,
    /// With whether the desktop still reads it.
    buffers: [(WlBuffer, Arc<AtomicBool>); 2],
}

impl Canvas {
    fn new(shm: &WlShm, size: (u32, u32), handle: &QueueHandle<State>) -> Option<Canvas> {
        if size.0 == 0 || size.1 == 0 {
            return None;
        }
        let width = i32::try_from(size.0).ok()?;
        let height = i32::try_from(size.1).ok()?;
        let stride = width.checked_mul(4)?;
        let bytes = stride.checked_mul(height)?;
        let pool_bytes = bytes.checked_mul(2)?;
        let made = unsafe { libc::memfd_create(c"clept-list".as_ptr(), libc::MFD_CLOEXEC) };
        if made < 0 {
            return None;
        }
        let file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(made) });
        file.set_len(pool_bytes as u64).ok()?;
        let pool = shm.create_pool(file.as_fd(), pool_bytes, handle, ());
        let buffer = |at: i32| {
            let busy = Arc::new(AtomicBool::new(false));
            (pool.create_buffer(at * bytes, width, height, stride, wl_shm::Format::Argb8888, handle, busy.clone()), busy)
        };
        let buffers = [buffer(0), buffer(1)];
        Some(Canvas { size, file, pool, buffers })
    }

    /// The pixels in a buffer that is free. None while the desktop reads both.
    fn fill(&self, pixels: &[u8]) -> Option<&WlBuffer> {
        let at = self.buffers.iter().position(|(_, busy)| !busy.load(Ordering::Acquire))?;
        let (buffer, busy) = &self.buffers[at];
        self.file.write_all_at(pixels, (at * pixels.len()) as u64).ok()?;
        busy.store(true, Ordering::Release);
        Some(buffer)
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        self.buffers.iter().for_each(|(buffer, _)| buffer.destroy());
        self.pool.destroy();
    }
}

/// False when nothing on screen changed. A list that arrives while it is open gets its place at once, for
/// the same reason as in `deliver`.
pub(crate) fn hear(list: &mut Runtime<History>, message: ToWindow) -> bool {
    let listed = matches!(message, ToWindow::List(..));
    let changed = list.update_if(|s, tx| s.receive(message, tx));
    if listed && list.state.open {
        list.frame(0.0);
    }
    changed
}

struct Thread {
    queue: EventQueue<State>,
    state: State,
    orders: WakeReceiver<Order>,
    list: Runtime<History>,
    painter: CpuPainter,
    /// The whole picture, as the painter only draws what changed since the last one.
    pixels: Vec<u8>,
    canvas: Option<Canvas>,
    /// When the last frame was, when the list wants the next one, and whether one has to be shown.
    last: Instant,
    wake: Option<Instant>,
    changed: bool,
}

impl Thread {
    fn new(orders: WakeReceiver<Order>) -> Option<Thread> {
        let connection = Connection::connect_to_env().ok()?;
        let (globals, queue) = registry_queue_init::<State>(&connection).ok()?;
        let handle = queue.handle();
        let all = Globals {
            compositor: globals.bind(&handle, 4..=5, ()).ok()?,
            shm: globals.bind(&handle, 1..=1, ()).ok()?,
            // Its frames group what a wheel does, and it knows of key repeat.
            seat: globals.bind(&handle, 5..=7, ()).ok()?,
            viewporter: globals.bind(&handle, 1..=1, ()).ok()?,
            fractional: globals.bind(&handle, 1..=1, ()).ok(),
            cursors: globals.bind(&handle, 1..=1, ()).ok(),
            texts: globals.bind(&handle, 1..=1, ()).ok(),
            // Without them the list would only ever open in a text field.
            layers: (globals.bind(&handle, 1..=4, ()).ok()?, globals.bind(&handle, 1..=1, ()).ok()?),
            methods: globals.bind(&handle, 1..=1, ()).ok().filter(|_| !has_fcitx()),
        };
        let nothing = Canvas::new(&all.shm, (1, 1), &handle)?;
        compose::warm();

        let shown = Rc::<RefCell<Option<Shown>>>::default();
        let hide = {
            let shown = shown.clone();
            move || {
                if let Some(shown) = shown.borrow_mut().take() {
                    shown.close();
                    // The desktop has it before the tray can ask for anything that relies on it.
                    connection.flush().ok();
                }
            }
        };
        let env = Env::new(preferences::resolved_linux_dark(None), 1.0);
        let text = TextSystem::for_window(crate::FONTS, ("Inter", "ui-monospace"));
        // Until the settings come.
        let size = Settings::default().size;
        let list = Runtime::with_text_hosted(History::new(Box::new(hide)), view, (size.0.into(), size.1.into()), env, text);
        let state = State {
            globals: all,
            nothing,
            // The first settings from the tray say whether the user wants it.
            method: None,
            text: None,
            keyboard: None,
            pointer: None,
            keys: Keys {
                map: None,
                compose: compose::Slot::default(),
                escape: dead_key::State::default(),
                repeat: None,
                held: None,
            },
            shown,
            inputs: Vec::new(),
            screen: (0, 0),
            at_cursor: true,
            size: (size.0.into(), size.1.into()),
            resizing: None,
            placed_by: None,
            popup_by: None,
            popup_seen: false,
            no_popups: false,
            on_list: false,
            serial: 0,
            scrolled: 0.0,
            scale: 1.0,
            drawing: false,
            close: false,
        };
        Some(Thread {
            queue,
            state,
            orders,
            list,
            painter: CpuPainter::new(1),
            pixels: Vec::new(),
            canvas: None,
            last: Instant::now(),
            wake: None,
            changed: false,
        })
    }

    /// Ends only with an error.
    fn run(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        loop {
            self.queue.dispatch_pending(&mut self.state)?;
            while let TryRecv::Item(order) = self.orders.try_recv() {
                let (opens, message) = match order {
                    Order::Hear(message) => (false, message),
                    Order::Open(message) => (true, message),
                };
                if matches!(message, ToWindow::Prepare) {
                    // Load the fonts before the first key press without allocating a surface.
                    self.list.frame(0.0);
                    self.list.rest();
                    continue;
                }
                // It was done to the rows on screen, before anyone could see this list. After it, Return would
                // pick a clip that nobody saw. A list that is about to close drops it in the step.
                if matches!(message, ToWindow::List(..)) && self.list.state.open && !self.state.close && !self.state.inputs.is_empty() {
                    self.advance(Instant::now());
                }
                let settings = matches!(message, ToWindow::Settings(_));
                if !hear(&mut self.list, message) {
                    continue;
                }
                if settings {
                    self.be_method();
                }
                self.wake = Some(Instant::now());
                if opens {
                    self.open();
                }
            }
            self.step();
            if self.state.shown.borrow().is_none() && self.canvas.take().is_some() {
                // The compositor keeps its own reference until it finishes reading.
                self.pixels = Vec::new();
                let core = self.list.core_mut();
                self.painter.0.give_back(true, &mut core.text.atlas.resident_caches);
                core.drop_images();
                core.rest();
            }
            self.queue.flush()?;
            // None when events came meanwhile.
            let Some(reading) = self.queue.prepare_read() else { continue };
            let mut sources = [PollSource::read(reading.connection_fd()), PollSource::read(self.orders.as_fd())];
            poll_until(&mut sources, self.next())?;
            let (heard, woken) = (sources[0].is_readable() || sources[0].is_hup_or_err(), sources[1].is_readable());
            // WouldBlock: all that came was for things that are gone already.
            if heard
                && let Err(why) = reading.read()
                && !matches!(&why, WaylandError::Io(why) if why.kind() == ErrorKind::WouldBlock)
            {
                return Err(why.into());
            }
            if woken {
                self.orders.clear_wakeup();
            }
        }
    }

    /// When there is something to do, unless something happens before. Never while the list is closed.
    fn next(&self) -> Option<Instant> {
        self.state.shown.borrow().as_ref()?;
        // While the desktop shows a picture, the next one waits for its answer.
        let wake = self.wake.filter(|_| !self.state.drawing);
        [wake, self.state.placed_by, self.state.popup_by, self.state.keys.held.map(|(_, at)| at)]
            .into_iter()
            .flatten()
            .min()
    }

    /// Becomes the input method of the seat, or lets go of that, as the user has set it.
    fn be_method(&mut self) {
        let wanted = self.list.state.panel.settings.at_cursor && !self.state.no_popups;
        if !wanted {
            self.state.method.take().inspect(|ours| ours.method.destroy());
        } else if self.state.method.is_none()
            && let Some(methods) = &self.state.globals.methods
        {
            let method = methods.get_input_method(&self.state.globals.seat, &self.queue.handle(), ());
            self.state.method = Some(Method { method, active: false, next: false, serial: 0 });
        }
    }

    fn open(&mut self) {
        if self.state.shown.borrow().is_some() {
            return;
        }
        let settings = &self.list.state.panel.settings;
        self.state.at_cursor = settings.at_cursor;
        self.state.size = (settings.size.0.into(), settings.size.1.into());
        self.state.resizing = None;
        let handle = self.queue.handle();
        let globals = &self.state.globals;
        let surface = globals.compositor.create_surface(&handle, ());
        let method = self.state.method.as_ref().filter(|method| method.active);
        let (place, at) = if let Some(Method { method, serial, .. }) = method {
            let popup = method.get_input_popup_surface(&surface, &handle, ());
            let grab = method.grab_keyboard(&handle, ());
            // Some programs only say where their text cursor is when the input method does something.
            method.set_preedit_string(String::new(), 0, 0);
            method.commit(*serial);
            (Place::Popup { popup, grab }, Some((0, 0)))
        } else {
            let (layers, subsurfaces) = &globals.layers;
            let ground = globals.compositor.create_surface(&handle, ());
            let layer = layers.get_layer_surface(&ground, None, Layer::Overlay, "clept".into(), &handle, ());
            layer.set_anchor(Anchor::all());
            // Over panels too, so its corner is the corner of the screen.
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            let viewport = globals.viewporter.get_viewport(&ground, &handle, ());
            // Commit before creating the subsurface: wlroots 0.17 emits new_surface on the initial
            // commit, and Sway 1.9 attaches its subsurface listener only then without walking earlier ones.
            ground.commit();
            let on_it = subsurfaces.get_subsurface(&surface, &ground, &handle, ());
            on_it.set_desync();
            (Place::Screen { layer, ground, viewport, on_it }, None)
        };
        let viewport = globals.viewporter.get_viewport(&surface, &handle, ());
        // Sway 1.9 sends output enter (and therefore fractional scale) to the layer surface, not its subsurface.
        let scale_surface = match &place {
            Place::Screen { ground, .. } => ground,
            Place::Popup { .. } => &surface,
        };
        let fractional = globals.fractional.as_ref().map(|manager| manager.get_fractional_scale(scale_surface, &handle, ()));
        *self.state.shown.borrow_mut() = Some(Shown { surface, viewport, fractional, place, at });
        self.state.inputs.clear();
        // The key that closed the list came up after that, so nobody said so, and it would repeat now.
        self.state.keys.held = None;
        (self.state.placed_by, self.state.popup_by, self.state.popup_seen) = (None, None, false);
        (self.state.on_list, self.state.drawing, self.state.close) = (false, false, false);
        self.list.set_system_dark(preferences::resolved_linux_dark(None));
        self.list.window_focus(true);
        self.last = Instant::now();
        (self.wake, self.changed) = (Some(self.last), true);
    }

    fn step(&mut self) {
        if self.state.shown.borrow().is_none() {
            return;
        }
        let now = Instant::now();
        if std::mem::take(&mut self.state.close) {
            return self.list.update(|list, _| list.hide());
        }
        if self.state.popup_by.is_some_and(|by| by <= now) {
            // The desktop accepted get_input_popup_surface without mapping or framing it (e.g. Sway 1.9).
            // Release the input method and reopen on the layer surface instead.
            self.state.popup_by = None;
            self.state.no_popups = true;
            if let Some(ours) = self.state.method.take() {
                ours.method.destroy();
            }
            if let Some(shown) = self.state.shown.borrow_mut().take() {
                shown.close();
            }
            return self.open();
        }
        if self.state.placed_by.is_some_and(|by| by <= now) {
            self.state.put(None);
        }
        let again = self.state.keys.again();
        self.state.hear(again);
        self.advance(now);
        // What was picked has closed it.
        if self.changed && !self.state.drawing && self.state.shown.borrow().as_ref().is_some_and(|shown| shown.at.is_some()) {
            self.draw();
            self.follow();
        }
    }

    /// Runs what the user did and the time since the last frame, in one frame.
    fn advance(&mut self, now: Instant) {
        let inputs = std::mem::take(&mut self.state.inputs);
        let due = !self.state.drawing && self.wake.is_some_and(|wake| wake <= now);
        if !inputs.is_empty() || due {
            for input in inputs {
                input(&mut self.list);
            }
            let moves = self.list.frame((now - self.last).as_secs_f64());
            self.last = now;
            self.wake = if moves { Some(now) } else { self.list.next_wake().map(|after| now + after) };
            self.changed = true;
            if let Some(edge) = self.list.core_mut().take_window_resize_drag() {
                self.state.resize(edge, self.list.pointer().unwrap_or_default());
            }
            // Nothing here may copy. What the user copies in the search field goes nowhere.
            self.list.take_copy_request();
        }
    }

    fn draw(&mut self) {
        let handle = self.queue.handle();
        let scale = self.state.scale;
        let points = (self.state.size.0 as f32, self.state.size.1 as f32);
        let size = ((points.0 * scale).round() as u32, (points.1 * scale).round() as u32);
        if self.canvas.as_ref().is_none_or(|canvas| canvas.size != size) {
            self.canvas = Canvas::new(&self.state.globals.shm, size, &handle);
            self.pixels = vec![0; (size.0 * size.1 * 4) as usize];
            self.painter.forget();
            if self.list.window_viewport() != points || self.list.window_scale() != scale {
                self.list.set_viewport(points, scale);
                self.list.frame(0.0);
            }
        }
        let Some(canvas) = &self.canvas else { return };

        let core = self.list.core_mut();
        self.painter.fill_masks(&mut core.text.atlas);
        let mut scene = Scene::new(&core.instances, &core.text.atlas, &core.images, size, [0.0; 4])
            .lcd(false)
            .srgb_blend(core.srgb_blend())
            .fade_stops(core.fade_stops())
            .backdrop_filters(core.backdrop_filters())
            .compositor(false)
            .font_smoothing(core.font_smoothing());
        if !core.spatial_nodes().is_empty() {
            scene = scene.spatial_nodes(core.spatial_nodes());
        }
        let mut target = Target::with_stride(&mut self.pixels, size.0, size.1, size.0 as usize * 4);
        let painted = match self.painter.paint(&scene, &mut target) {
            Ok(painted) => painted,
            // Leaves out what only a graphics card can draw. The list has nothing of the kind.
            Err(_) => match self.painter.paint(&scene.degraded(true), &mut target) {
                Ok(painted) => painted,
                Err(needs) => return eprintln!("clept-window: the list cannot be drawn: {needs:?}"),
            },
        };
        self.painter.0.sync_resident_caches(&mut core.text.atlas.resident_caches);

        let shown = self.state.shown.borrow();
        let Some(shown) = &*shown else { return };
        // Both are only taken for a moment, so the next frame finds one.
        let Some(buffer) = canvas.fill(&self.pixels) else { return };
        shown.surface.attach(Some(buffer), 0, 0);
        shown.viewport.set_destination(self.state.size.0, self.state.size.1);
        // The surface may be new and have shown nothing yet, and then nothing changed in the picture.
        if painted.rects.is_empty() {
            shown.surface.damage_buffer(0, 0, size.0 as i32, size.1 as i32);
        }
        for [left, top, right, bottom] in &painted.rects {
            shown.surface.damage_buffer(*left as i32, *top as i32, (right - left) as i32, (bottom - top) as i32);
        }
        shown.surface.frame(&handle, ());
        shown.surface.commit();
        if self.list.state.needs_full_list.replace(false) {
            crate::tell(clept::picker::ToTray::Ready);
        }
        if matches!(shown.place, Place::Popup { .. }) && !self.state.popup_seen && self.state.popup_by.is_none() {
            self.state.popup_by = Some(Instant::now() + POPUP);
        }
        (self.state.drawing, self.changed) = (true, false);
    }

    /// Tells the desktop where the text cursor is and what the pointer looks like.
    fn follow(&mut self) {
        let state = &mut self.state;
        if let (true, Some((_, Some(shapes)))) = (state.on_list, &state.pointer) {
            let shape = match self.list.cursor() {
                rune::Cursor::Text => Shape::Text,
                rune::Cursor::Pointer => Shape::Pointer,
                rune::Cursor::ResizeEw => Shape::EwResize,
                rune::Cursor::ResizeNs => Shape::NsResize,
                rune::Cursor::ResizeNwse => Shape::NwseResize,
                rune::Cursor::ResizeNesw => Shape::NeswResize,
                _ => Shape::Default,
            };
            shapes.set_shape(state.serial, shape);
        }
        let at = state.shown.borrow().as_ref().and_then(|shown| shown.at);
        if let (Some(text), Some((x, y)), Some([left, top, width, height])) = (&mut state.text, at, self.list.window_ime_area()) {
            let area = [x + left as i32, y + top as i32, width as i32, height as i32];
            if text.area.is_some_and(|told| told != area) {
                text.input.set_cursor_rectangle(area[0], area[1], area[2], area[3]);
                text.input.commit();
                text.area = Some(area);
            }
        }
    }
}

// ---- messages --------------------------------------------------------------------

/// `--alert TEXT` and `--ask TEXT`: this process is only a message from the tray program, as no desktop
/// has a message box of its own. It ends with 0 when the user agreed. False when nobody asked for one.
pub fn message() -> bool {
    let mut words = std::env::args().skip(1);
    let asks = match words.next().as_deref() {
        Some("--alert") => false,
        Some("--ask") => true,
        _ => return false,
    };
    let text = words.next().unwrap_or_default();
    // About 60 letters fit in a line. A little too high looks better than cut off.
    let lines: usize = text.lines().map(|line| line.chars().count() / 60 + 1).sum();
    let size = (440.0, 96.0 + 20.0 * lines as f32);
    rune::run_windows_with_cpu_first(RunOptions { accessory: true }, CpuFirst::Only, move |_| {
        let mut spec = AppSpec::new("Clept", size, || unreachable!("App::init makes the state"), Message::view);
        spec.fonts = crate::FONTS;
        let app = App::new(spec);
        let app = app.init(move || Message { text, asks }).cpu_first(CpuFirst::Only);
        [WindowSpec::from_app("message", app).options(WindowOptions::default().resizable(false))]
    });
    // A closed window says no.
    std::process::exit(1)
}

struct Message {
    text: String,
    asks: bool,
}

impl Message {
    fn view(&self, cx: &mut Cx<Message>) -> El {
        let colours = colours(cx.system_dark());
        let button = |key: &str, label: &str, code: i32| {
            row()
                .key(key)
                .role("button")
                .label(label)
                .h(32.0)
                .px(14.0)
                .center_y()
                .radius(8.0)
                .fill(if code == 0 { colours.picked } else { colours.raised })
                .hover(colours.hover)
                .focusable(true)
                .focus_ring(2.0, 2.0, colours.accent)
                .on_press(move |_: &mut Message| std::process::exit(code))
                .child(text(label).font(PANEL).color(if code == 0 { colours.on_picked } else { colours.text }))
        };
        let buttons = row().w_full().gap(8.0).justify_end();
        let buttons = if self.asks {
            buttons.child(button("no", "No", 1)).child(button("yes", "Yes", 0).autofocus())
        } else {
            buttons.child(button("ok", "OK", 0).autofocus())
        };
        col()
            .grow(1.0)
            .w_full()
            .px(20.0)
            .py(16.0)
            .gap(16.0)
            .fill(colours.ground)
            .role("alertdialog")
            .label(self.text.clone())
            .on_key_preview(|_: &mut Message, press: &KeyEvent, tx: &mut Tx| {
                // Rune presses what has the keyboard with Space alone.
                match press.key {
                    Key::Escape => std::process::exit(1),
                    Key::Enter => std::process::exit((tx.focused() == Some("no")) as i32),
                    _ => false,
                }
            })
            .child(col().grow(1.0).w_full().child(text(self.text.clone()).font(PANEL).color(colours.text).wrap()))
            .child(buttons)
    }
}

/// Fcitx5 types Chinese, Japanese and more. A seat has one input method, and the one that asks first
/// stays, so Clept must not ask where the user has Fcitx5. IBus does not ask.
fn has_fcitx() -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|folder| folder.join("fcitx5").exists()))
}

delegate_noop!(State: ignore WlCompositor);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: WlSubcompositor);
delegate_noop!(State: WlSubsurface);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: WpFractionalScaleManagerV1);
delegate_noop!(State: WpCursorShapeManagerV1);
delegate_noop!(State: WpCursorShapeDeviceV1);
delegate_noop!(State: ZwpTextInputManagerV3);
delegate_noop!(State: ZwlrLayerShellV1);
delegate_noop!(State: ZwpInputMethodManagerV2);

impl Dispatch<WlSurface, ()> for State {
    fn event(state: &mut Self, surface: &WlSurface, event: wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if matches!(event, wl_surface::Event::Enter { .. }) && state.is_list(surface) {
            state.popup_by = None;
            state.popup_seen = true;
        }
    }
}

impl Dispatch<ZwpInputPopupSurfaceV2, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpInputPopupSurfaceV2,
        event: zwp_input_popup_surface_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, zwp_input_popup_surface_v2::Event::TextInputRectangle { .. }) {
            state.popup_by = None;
            state.popup_seen = true;
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlBuffer, Arc<AtomicBool>> for State {
    fn event(_: &mut Self, _: &WlBuffer, _: wl_buffer::Event, busy: &Arc<AtomicBool>, _: &Connection, _: &QueueHandle<Self>) {
        busy.store(false, Ordering::Release);
    }
}

impl Dispatch<WlCallback, ()> for State {
    fn event(state: &mut Self, _: &WlCallback, event: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_callback::Event::Done { .. } = event {
            state.drawing = false;
            state.popup_by = None;
            state.popup_seen = true;
        }
    }
}

impl Dispatch<WpFractionalScaleV1, ()> for State {
    fn event(state: &mut Self, _: &WpFractionalScaleV1, event: wp_fractional_scale_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && scale > 0
        {
            let scale = scale as f32 / 120.0;
            if state.scale != scale {
                state.scale = scale;
                state.redraw();
            }
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for State {
    fn event(state: &mut Self, layer: &ZwlrLayerSurfaceV1, event: zwlr_layer_surface_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                layer.ack_configure(serial);
                if width == 0 || height == 0 {
                    return;
                }
                state.screen = (width as i32, height as i32);
                let shown = state.shown.borrow();
                let Some(Shown { place: Place::Screen { layer: open, ground, viewport, .. }, at, .. }) = &*shown else { return };
                if open != layer {
                    return;
                }
                viewport.set_destination(width as i32, height as i32);
                if at.is_none() && state.placed_by.is_none() {
                    ground.attach(Some(&state.nothing.buffers[0].0), 0, 0);
                    ground.damage_buffer(0, 0, 1, 1);
                    state.placed_by = Some(Instant::now() + if state.at_cursor { POINTER } else { Duration::ZERO });
                }
                ground.commit();
            }
            zwlr_layer_surface_v1::Event::Closed => state.close = true,
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(state: &mut Self, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, handle: &QueueHandle<Self>) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(has) } = event else { return };
        if has.contains(wl_seat::Capability::Pointer) {
            if state.pointer.is_none() {
                let pointer = seat.get_pointer(handle, ());
                let shapes = state.globals.cursors.as_ref().map(|manager| manager.get_pointer(&pointer, handle, ()));
                state.pointer = Some((pointer, shapes));
            }
        } else if let Some((pointer, shapes)) = state.pointer.take() {
            shapes.iter().for_each(WpCursorShapeDeviceV1::destroy);
            pointer.release();
        }
        if has.contains(wl_seat::Capability::Keyboard) {
            if state.keyboard.is_none() {
                state.keyboard = Some(seat.get_keyboard(handle, ()));
                state.text = state.globals.texts.as_ref().map(|texts| Text {
                    input: texts.get_text_input(seat, handle, ()),
                    commit: None,
                    preedit: None,
                    area: None,
                });
            }
        } else if let Some(keyboard) = state.keyboard.take() {
            keyboard.release();
            state.text.take().inspect(|text| text.input.destroy());
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(state: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wl_keyboard::Event;
        // The keys come from the grab while the list is a popup, and say the same.
        match event {
            Event::Keymap { fd, size, .. } => state.keys.new_map(fd, size),
            Event::Enter { surface, .. } if state.is_ground(&surface) => state.close = false,
            Event::Leave { surface, .. } => {
                state.keys.held = None;
                // Sway does not say it to the text input when no other window gets the keyboard. Left on, it
                // could not be turned on for the next list, which then had no input method.
                state.text.iter_mut().for_each(Text::off);
                state.close |= state.is_ground(&surface);
            }
            Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                state.modifiers(mods_depressed, mods_latched, mods_locked, group);
            }
            Event::Key { key, state: WEnum::Value(is), .. } => {
                state.key(key, is);
            }
            Event::RepeatInfo { rate, delay } => state.keys.repeat_info(rate, delay),
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputMethodKeyboardGrabV2, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpInputMethodKeyboardGrabV2,
        event: zwp_input_method_keyboard_grab_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_input_method_keyboard_grab_v2::Event;
        match event {
            Event::Keymap { fd, size, .. } => state.keys.new_map(fd, size),
            Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                state.modifiers(mods_depressed, mods_latched, mods_locked, group);
            }
            Event::Key { key, state: WEnum::Value(is), .. } => {
                state.key(key, is);
            }
            Event::RepeatInfo { rate, delay } => state.keys.repeat_info(rate, delay),
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(state: &mut Self, _: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wl_pointer::{Axis, ButtonState, Event};
        match event {
            Event::Enter { serial, surface, surface_x, surface_y } => {
                (state.serial, state.on_list) = (serial, state.is_list(&surface));
                if !state.on_list
                    && let Some((_, Some(shapes))) = &state.pointer
                {
                    shapes.set_shape(serial, Shape::Default);
                }
                state.pointer_moved(surface_x, surface_y);
            }
            Event::Leave { .. } => {
                if std::mem::take(&mut state.on_list) {
                    state.hear(Some(Box::new(|list| list.pointer_leave())));
                }
            }
            Event::Motion { surface_x, surface_y, .. } => state.pointer_moved(surface_x, surface_y),
            Event::Button { button, state: WEnum::Value(is), .. } => {
                let pressed = is == ButtonState::Pressed;
                if !pressed {
                    state.resizing = None;
                }
                if !state.on_list {
                    state.close |= pressed;
                } else if button == BUTTON_LEFT {
                    state.hear(Some(Box::new(move |list| {
                        let (x, y) = list.pointer().unwrap_or_default();
                        if pressed { list.pointer_down(x, y) } else { list.pointer_up(x, y) }
                    })));
                }
            }
            // Down is positive here, and up is for Rune.
            Event::Axis { axis: WEnum::Value(Axis::VerticalScroll), value, .. } => state.scrolled -= value as f32,
            Event::Frame => {
                let by = std::mem::take(&mut state.scrolled);
                if state.on_list && by != 0.0 {
                    state.hear(Some(Box::new(move |list| {
                        let (x, y) = list.pointer().unwrap_or_default();
                        list.wheel(x, y, by);
                    })));
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpTextInputV3, ()> for State {
    fn event(state: &mut Self, input: &ZwpTextInputV3, event: zwp_text_input_v3::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use zwp_text_input_v3::Event;
        let Some(text) = &mut state.text else { return };
        match event {
            // Clept is the input method itself, so there is no other. It would hear of its own search field and
            // take that for a program's: the next list then was a popup at a field that was gone, and not seen.
            Event::Enter { .. } if state.method.is_some() => {}
            Event::Enter { .. } => {
                input.enable();
                input.commit();
                // It is told in the next frame.
                text.area = Some([0; 4]);
            }
            Event::Leave { .. } => text.off(),
            Event::PreeditString { text: preedit, cursor_begin, cursor_end } => {
                // Negative ones hide the cursor.
                let cursor = usize::try_from(cursor_begin).ok().zip(usize::try_from(cursor_end).ok());
                text.preedit = Some((preedit.unwrap_or_default(), cursor));
            }
            Event::CommitString { text: commit } => text.commit = commit,
            Event::Done { .. } => {
                let (commit, preedit) = (text.commit.take(), text.preedit.take().unwrap_or_default());
                state.hear(Some(Box::new(move |list| {
                    if let Some(commit) = commit {
                        list.ime(Ime::Commit(commit));
                    }
                    // Empty when none is left, which ends it.
                    list.ime(Ime::Preedit(preedit.0, preedit.1, Vec::new()));
                })));
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for State {
    fn event(state: &mut Self, method: &ZwpInputMethodV2, event: zwp_input_method_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use zwp_input_method_v2::Event;
        let Some(ours) = &mut state.method else { return };
        match event {
            Event::Activate => ours.next = true,
            Event::Deactivate => ours.next = false,
            Event::Done => {
                ours.serial += 1;
                ours.active = ours.next;
                // The user went elsewhere.
                let popup = matches!(&*state.shown.borrow(), Some(Shown { place: Place::Popup { .. }, .. }));
                state.close |= popup && !ours.active;
            }
            // Another program is the input method already.
            Event::Unavailable => {
                method.destroy();
                state.method = None;
            }
            _ => {}
        }
    }
}
