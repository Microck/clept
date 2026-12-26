//! The Windows half: keys, clipboard, windows and frames.
//!
//! Frames come from desktop duplication, so they are what the screen shows, and each has the time at
//! which Windows presented it. Keys are timed with the same clock, QueryPerformanceCounter.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::WindowsProgramming::GetUserNameW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR, PWSTR, Result, w};

use crate::judge::{Drawn, Frame, SMALL, difference, judge};

/// A finger holds a shortcut about this long. A tool that looks at the state of the keys, instead of
/// waiting for a message, would not see a shorter press.
const HOLD_MS: u64 = 80;
/// Typing holds a key for less, and the next one follows.
const TYPE_MS: u64 = 25;
/// Once the screen has stood still for this long, the list is finished.
const CALM_MS: f64 = 800.0;

/// It overwrites the clipboard and presses keys. So it runs on a machine of GitHub or in the account of
/// bench/windows/laptop.md, also when somebody starts it without measure.ps1.
fn require_nobodys_clipboard() {
    let is = |name: &str, value: &str| std::env::var(name).is_ok_and(|found| found == value);
    let mut name = [0u16; 257];
    let mut length = name.len() as u32;
    unsafe { GetUserNameW(Some(PWSTR(name.as_mut_ptr())), &mut length) }.expect("the name of the account");
    // The length counts the zero at the end.
    let account = String::from_utf16_lossy(&name[..length as usize - 1]);
    let on_github = is("GITHUB_ACTIONS", "true") && is("RUNNER_ENVIRONMENT", "github-hosted");
    assert!(on_github || account.eq_ignore_ascii_case("clept-bench"), "not in the account {account}");
}

pub fn main() {
    require_nobodys_clipboard();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    unsafe {
        // Real pixels, as in the frames. And a display that sleeps shows nothing.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
    }
    let number = |text: &str| text.parse::<usize>().unwrap_or_else(|_| panic!("not a number: {text}"));
    match args[..] {
        ["display"] => display(None),
        ["display", size] => display(Some(size)),
        ["selftest", runs] => selftest(number(runs)),
        ["floor"] => floor(),
        ["fill", count, gap] => fill(number(count), number(gap) as u64),
        ["open", keys, runs, picture] => open(&chord(keys), number(runs), picture),
        ["search", keys, focus, runs, count, picture] => search(&chord(keys), &taps(focus), number(runs), number(count), picture),
        ["recall", keys, focus, pick, count] => recall(&chord(keys), &taps(focus), &taps(pick), number(count)),
        _ => panic!("see the top of bench/timer/src/main.rs"),
    }
    .expect("Windows");
}

// ---------------------------------------------------------------------------------------- time, keys

fn now() -> i64 {
    let mut ticks = 0;
    let _ = unsafe { QueryPerformanceCounter(&mut ticks) };
    ticks
}

fn ms_between(from: i64, to: i64) -> f64 {
    let mut frequency = 0;
    let _ = unsafe { QueryPerformanceFrequency(&mut frequency) };
    (to - from) as f64 * 1000.0 / frequency as f64
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn key(name: &str) -> VIRTUAL_KEY {
    match name {
        "ctrl" => VK_LCONTROL,
        "shift" => VK_LSHIFT,
        "alt" => VK_LMENU,
        "win" => VK_LWIN,
        "enter" => VK_RETURN,
        "backspace" => VK_BACK,
        "backtick" => VK_OEM_3,
        "slash" => VK_OEM_2,
        "f10" => VK_F10,
        "f11" => VK_F11,
        _ if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() => VIRTUAL_KEY(name.as_bytes()[0].to_ascii_uppercase().into()),
        _ => panic!("no key is called {name}"),
    }
}

fn chord(keys: &str) -> Vec<VIRTUAL_KEY> {
    keys.split('+').map(key).collect()
}

fn taps(keys: &str) -> Vec<Vec<VIRTUAL_KEY>> {
    keys.split(',').filter(|name| *name != "-").map(chord).collect()
}

/// Presses the keys in order and lets go of them in reverse.
fn press(keys: &[VIRTUAL_KEY], hold_ms: u64) {
    let event = |key: VIRTUAL_KEY, up: bool| {
        let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
        if key == VK_LWIN {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        // A real keyboard sends the scan code too, and some tools read that one.
        let scan = unsafe { MapVirtualKeyW(key.0.into(), MAPVK_VK_TO_VSC) } as u16;
        let input = KEYBDINPUT { wVk: key, wScan: scan, dwFlags: flags, ..Default::default() };
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: input } }
    };
    let down: Vec<INPUT> = keys.iter().map(|&key| event(key, false)).collect();
    let up: Vec<INPUT> = keys.iter().rev().map(|&key| event(key, true)).collect();
    unsafe {
        SendInput(&down, size_of::<INPUT>() as i32);
        // SendInput from the foreground process resets Windows's AllowSetForegroundWindow grant;
        // re-grant after both edges so a tool reacting in a keyboard hook can call SetForegroundWindow.
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    sleep(hold_ms);
    unsafe {
        SendInput(&up, size_of::<INPUT>() as i32);
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

fn type_keys(keys: &[VIRTUAL_KEY]) {
    for &key in keys {
        press(&[key], TYPE_MS);
        sleep(TYPE_MS);
    }
}

// -------------------------------------------------------------------------------------------- frames

#[derive(Clone)]
struct Shot {
    /// When Windows presented this frame (`LastPresentTime`).
    presented: i64,
    /// When `AcquireNextFrame` returned it (monotonic QPC).
    acquired: i64,
    gray: Vec<u8>,
}

struct Seen {
    /// When false, only the newest frame is kept.
    recording: bool,
    /// Never empty once the reader runs.
    frames: Vec<Shot>,
}

struct Screen {
    seen: Arc<Mutex<Seen>>,
    width: usize,
    height: usize,
}

impl Screen {
    /// Reads every frame of the main display on a thread of its own, from now on.
    fn start() -> Result<Screen> {
        let (duplication, device, context) = duplicate()?;
        let mode = unsafe { duplication.GetDesc() }.ModeDesc;
        let (width, height) = (mode.Width as usize, mode.Height as usize);
        let seen = Arc::new(Mutex::new(Seen { recording: false, frames: Vec::new() }));
        let into = seen.clone();
        std::thread::spawn(move || {
            // Windows takes the duplication away when the desktop or the mode changes. No later
            // number could be trusted.
            let why = read_frames(&duplication, &device, &context, width, height, &into).unwrap_err();
            println!("{{\"error\":\"lost the screen: {}\"}}", clean(&why.to_string()));
            std::process::exit(2);
        });
        let started = now();
        while seen.lock().unwrap().frames.is_empty() {
            assert!(ms_between(started, now()) < 3000.0, "the display shows no frames");
            sleep(10);
        }
        Ok(Screen { seen, width, height })
    }

    fn latest(&self) -> Vec<u8> {
        self.seen.lock().unwrap().frames.last().unwrap().gray.clone()
    }

    fn latest_times(&self) -> (i64, i64) {
        let seen = self.seen.lock().unwrap();
        let last = seen.frames.last().unwrap();
        (last.presented, last.acquired)
    }

    /// Does something and records the screen until it stands still again. Returns the screen before,
    /// and the frames since.
    fn watch(&self, act: impl FnOnce()) -> (Vec<u8>, Vec<Frame>) {
        self.seen.lock().unwrap().recording = true;
        let started = now();
        act();
        // On virtual displays, a frame presented right after `started` can carry a `LastPresentTime`
        // quantized just before `started`. `acquired` is monotonic QPC after `AcquireNextFrame`
        // returns, so it identifies post-action frames and serves as a conservative fallback time.
        let frame_time = |presented: i64, acquired: i64| if presented > started { presented } else { acquired };
        loop {
            sleep(10);
            let (elapsed, (presented, acquired)) = (ms_between(started, now()), self.latest_times());
            let newest = frame_time(presented, acquired);
            let calm = acquired > started && ms_between(newest, now()) >= CALM_MS;
            // A tool that never stands still, or never reacts, gets five seconds.
            if elapsed >= 5000.0 || (calm && elapsed >= 1500.0) {
                break;
            }
        }
        let mut frames = {
            let mut seen = self.seen.lock().unwrap();
            seen.recording = false;
            let newest = seen.frames.last().unwrap().clone();
            std::mem::replace(&mut seen.frames, vec![newest])
        };
        let since = frames.split_off(frames.partition_point(|shot| shot.acquired <= started).max(1));
        let since = since
            .into_iter()
            .map(|shot| Frame { ms: ms_between(started, frame_time(shot.presented, shot.acquired)), gray: shot.gray })
            .collect();
        (frames.pop().unwrap().gray, since)
    }

    /// Waits until the screen stands still, at most five seconds.
    fn settle(&self) {
        let started = now();
        while ms_between(self.latest_times().1.max(started), now()) < CALM_MS && ms_between(started, now()) < 5000.0 {
            sleep(10);
        }
    }

    /// An 8-bit gray BMP.
    fn save(&self, file: &str) {
        let gray = self.latest();
        let stride = self.width.next_multiple_of(4);
        let start = 14 + 40 + 1024;
        let mut out = b"BM".to_vec();
        for number in [start + stride * self.height, 0, start, 40, self.width, self.height, 1 | (8 << 16), 0, 0, 0, 0, 256, 0] {
            out.extend((number as u32).to_le_bytes());
        }
        (0..=255u8).for_each(|shade| out.extend([shade, shade, shade, 0]));
        for row in gray.chunks(self.width).rev() {
            out.extend(row);
            out.resize(out.len() + stride - self.width, 0);
        }
        std::fs::write(file, out).expect("write the picture");
    }
}

fn duplicate() -> Result<(IDXGIOutputDuplication, ID3D11Device, ID3D11DeviceContext)> {
    let (adapter, output) = main_output()?;
    let (mut device, mut context) = (None, None);
    let (kind, flags) = (D3D_DRIVER_TYPE_UNKNOWN, D3D11_CREATE_DEVICE_FLAG(0));
    unsafe {
        D3D11CreateDevice(&adapter, kind, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context))?;
        let device = device.unwrap();
        Ok((output.cast::<IDXGIOutput1>()?.DuplicateOutput(&device)?, device, context.unwrap()))
    }
}

/// The main display is the one whose corner is at (0, 0).
fn main_output() -> Result<(IDXGIAdapter1, IDXGIOutput)> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        for adapter in (0..).map_while(|at| factory.EnumAdapters1(at).ok()) {
            for output in (0..).map_while(|at| adapter.EnumOutputs(at).ok()) {
                let description = output.GetDesc()?;
                let corner = description.DesktopCoordinates;
                if description.AttachedToDesktop.as_bool() && corner.left == 0 && corner.top == 0 {
                    return Ok((adapter, output));
                }
            }
        }
    }
    panic!("there is no main display");
}

/// Only returns when it fails.
fn read_frames(
    duplication: &IDXGIOutputDuplication,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    width: usize,
    height: usize,
    seen: &Mutex<Seen>,
) -> Result<()> {
    let description = D3D11_TEXTURE2D_DESC {
        Width: width as u32,
        Height: height as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..Default::default()
    };
    let mut copy = None;
    unsafe { device.CreateTexture2D(&description, None, Some(&mut copy))? };
    let copy: ID3D11Texture2D = copy.unwrap();
    loop {
        let (mut info, mut resource) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
        match unsafe { duplication.AcquireNextFrame(100, &mut info, &mut resource) } {
            Err(why) if why.code() == DXGI_ERROR_WAIT_TIMEOUT => continue,
            other => other?,
        }
        let acquired = now();
        // Without a present time only the mouse pointer moved.
        if info.LastPresentTime != 0 {
            let frame: ID3D11Texture2D = resource.unwrap().cast()?;
            let mut gray = Vec::with_capacity(width * height);
            unsafe {
                context.CopyResource(&copy, &frame);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                for y in 0..height {
                    let row = std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize), width * 4);
                    // Green stands for the shade, as the eye sees brightness mostly there.
                    gray.extend(row.as_chunks::<4>().0.iter().map(|pixel| pixel[1]));
                }
                context.Unmap(&copy, 0);
            }
            let mut seen = seen.lock().unwrap();
            // Against the last frame that was kept, so that a slow fade still adds up.
            let small = seen.frames.last().is_some_and(|last| difference(&last.gray, &gray) < SMALL);
            if !small {
                if !seen.recording {
                    seen.frames.clear();
                }
                seen.frames.push(Shot { presented: info.LastPresentTime, acquired, gray });
            }
        }
        unsafe { duplication.ReleaseFrame()? };
    }
}

// ------------------------------------------------------------------------------------------- windows

/// Whether the panel has its text, or is still empty.
static TEXT: AtomicBool = AtomicBool::new(true);

/// Makes a hidden window on a thread of its own, which answers its messages.
fn window(class: PCWSTR, procedure: WNDPROC, style: WINDOW_EX_STYLE, place: RECT) -> HWND {
    let (tell, told) = mpsc::channel();
    let class = class.0 as usize;
    std::thread::spawn(move || unsafe {
        let class = PCWSTR(class as *const u16);
        let instance = GetModuleHandleW(None).unwrap().into();
        let kind = WNDCLASSW {
            lpfnWndProc: procedure,
            hInstance: instance,
            lpszClassName: class,
            hbrBackground: CreateSolidBrush(COLORREF(0x808080)),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&kind);
        let (width, height) = (place.right - place.left, place.bottom - place.top);
        let window = CreateWindowExW(style, class, class, WS_POPUP, place.left, place.top, width, height, None, None, Some(instance), None);
        tell.send(window.expect("a window").0 as isize).unwrap();
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    });
    HWND(told.recv().unwrap() as *mut _)
}

/// A plain gray window over the whole screen, with a text field that has the cursor. So the screen
/// behind every tool is the same and stands still, and a tool that opens at the text cursor has one.
/// It is an ordinary window, not a topmost one, as some lists are ordinary windows too.
fn cover(screen: &Screen) -> HWND {
    unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        unsafe {
            match message {
                WM_CREATE => {
                    let style = WS_CHILD | WS_VISIBLE | WS_BORDER;
                    let _ = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), None, style, 300, 250, 600, 28, Some(window), None, None, None);
                }
                WM_SETFOCUS => {
                    let _ = SetFocus(GetWindow(window, GW_CHILD).ok());
                }
                // A stray Alt+F4 from a tool must not take the cover away.
                WM_CLOSE => {}
                _ => return DefWindowProcW(window, message, wparam, lparam),
            }
        }
        LRESULT(0)
    }
    // One row short, as Windows takes a window of the full size for a game and holds things back.
    let place = RECT { left: 0, top: 0, right: screen.width as i32, bottom: screen.height as i32 - 1 };
    let window = window(w!("clept-bench cover"), Some(procedure), WINDOW_EX_STYLE(0), place);
    unsafe {
        let _ = ShowWindow(window, SW_SHOW);
        // Some lists open here. It leaves them room below.
        let _ = SetCursorPos(screen.width as i32 / 2, 200);
    }
    to_front(window);
    screen.settle();
    window
}

/// The list that the timer times to check itself: a white panel, with rows of text once TEXT is set.
fn panel() -> HWND {
    unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if message != WM_PAINT {
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
        unsafe {
            let mut paint = PAINTSTRUCT::default();
            let context = BeginPaint(window, &mut paint);
            let mut place = RECT::default();
            let _ = GetClientRect(window, &mut place);
            FillRect(context, &place, HBRUSH(GetStockObject(WHITE_BRUSH).0));
            if TEXT.load(Ordering::SeqCst) {
                let text: Vec<u16> = "A row of the list that the timer draws by itself".encode_utf16().collect();
                for row in 0..20 {
                    let _ = TextOutW(context, 12, 8 + row * 20, &text);
                }
            }
            let _ = EndPaint(window, &paint);
        }
        LRESULT(0)
    }
    let place = RECT { left: 320, top: 290, right: 880, bottom: 710 };
    window(w!("clept-bench panel"), Some(procedure), WS_EX_TOPMOST | WS_EX_TOOLWINDOW, place)
}

fn to_front(window: HWND) {
    unsafe {
        if GetForegroundWindow() != window {
            // Windows only lets a program come to the front that had input. Alt by itself counts.
            press(&[VK_LMENU], 10);
            let _ = SetForegroundWindow(window);
        }
        // Synthetic SendInput from this foreground process does not release Windows's foreground
        // lock the way a hardware key does; grant the same permission so tools using a keyboard
        // hook can activate their search field.
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    sleep(50);
}

/// "program.exe/WindowClass" of the window at a place, so a log says what was timed.
fn owner_at((x, y): (usize, usize)) -> String {
    let (mut class, mut path) = ([0; 128], [0; 1024]);
    let mut size = 0;
    let length = unsafe {
        let window = GetAncestor(WindowFromPoint(POINT { x: x as i32, y: y as i32 }), GA_ROOT);
        let mut id = 0;
        GetWindowThreadProcessId(window, Some(&mut id));
        if let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) {
            size = path.len() as u32;
            if QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut size).is_err() {
                size = 0;
            }
            let _ = CloseHandle(process);
        }
        GetClassNameW(window, &mut class) as usize
    };
    let path = String::from_utf16_lossy(&path[..size as usize]);
    clean(&format!("{}/{}", path.rsplit('\\').next().unwrap(), String::from_utf16_lossy(&class[..length])))
}

/// Safe between quotes in JSON.
fn clean(text: &str) -> String {
    text.chars().filter(|char| !matches!(char, '"' | '\\') && !char.is_control()).collect()
}

/// Presses Escape until the list is gone. Some lists take the first one to leave the search. Returns
/// how many it took, or None when the list is still there.
fn close(screen: &Screen, empty: &[u8]) -> Option<usize> {
    let open = difference(empty, &screen.latest());
    for escapes in 1..=4 {
        press(&[VK_ESCAPE], HOLD_MS);
        for _ in 0..20 {
            // A tool may leave something small behind, as ClipboardX does with its capsule at the edge.
            if difference(empty, &screen.latest()) <= open / 5 {
                return Some(escapes);
            }
            sleep(50);
        }
    }
    None
}

fn report(run: usize, drawn: &Option<Drawn>, top: &str, escapes: Option<usize>) {
    let escapes = escapes.map_or("null".to_owned(), |escapes| escapes.to_string());
    let times = match drawn {
        Some(Drawn { first_ms, drawn_ms, changed, detail, .. }) => {
            format!("\"first_ms\":{first_ms:.1},\"drawn_ms\":{drawn_ms:.1},\"changed\":{changed},\"detail\":{detail}")
        }
        None => "\"drawn_ms\":null".to_owned(),
    };
    println!("{{\"run\":{run},{times},\"top\":\"{top}\",\"escapes\":{escapes}}}");
}

// ------------------------------------------------------------------------------------------ commands

/// The refresh rate stays as it is, as virtual displays offer odd ones. It is part of the answer.
fn display(size: Option<&str>) -> Result<()> {
    unsafe {
        if let Some(size) = size {
            let (width, height) = size.split_once('x').expect("<width>x<height>");
            let wanted = DEVMODEW {
                dmSize: size_of::<DEVMODEW>() as u16,
                dmPelsWidth: width.parse().expect("a width"),
                dmPelsHeight: height.parse().expect("a height"),
                dmFields: DM_PELSWIDTH | DM_PELSHEIGHT,
                ..Default::default()
            };
            let answer = ChangeDisplaySettingsW(Some(&wanted), CDS_TYPE(0));
            assert!(answer == DISP_CHANGE_SUCCESSFUL, "Windows refused {size}: {}", answer.0);
            sleep(3000);
        }
        let mut current = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
        EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut current).ok()?;
        let adapter = main_output()?.0.GetDesc1()?;
        println!(
            "{{\"width\":{},\"height\":{},\"hz\":{},\"dpi\":{},\"adapter\":\"{}\",\"vendor\":{},\"device\":{}}}",
            current.dmPelsWidth,
            current.dmPelsHeight,
            current.dmDisplayFrequency,
            GetDpiForSystem(),
            clean(&String::from_utf16_lossy(&adapter.Description)),
            adapter.VendorId,
            adapter.DeviceId
        );
    }
    Ok(())
}

/// Three checks a run: a list that is there at once has to be seen soon, a panel whose text comes
/// 200 ms late must not count before the text, and a screen that stands still must not count at all.
fn selftest(runs: usize) -> Result<()> {
    const LATE_MS: f64 = 200.0;
    let screen = Screen::start()?;
    cover(&screen);
    let panel = panel();
    let timed = |late: bool| {
        TEXT.store(!late, Ordering::SeqCst);
        let (before, frames) = screen.watch(|| unsafe {
            let _ = ShowWindow(panel, SW_SHOWNOACTIVATE);
            if late {
                sleep(LATE_MS as u64);
                TEXT.store(true, Ordering::SeqCst);
                let _ = InvalidateRect(Some(panel), None, false);
            }
        });
        let _ = unsafe { ShowWindow(panel, SW_HIDE) };
        screen.settle();
        judge(&before, &frames, screen.width).map_or(-1.0, |drawn| drawn.drawn_ms)
    };
    for run in 0..runs {
        let (at_once, late) = (timed(false), timed(true));
        let (before, frames) = screen.watch(|| ());
        let still = judge(&before, &frames, screen.width).is_none();
        let passed = still && (0.0..100.0).contains(&at_once) && (LATE_MS..LATE_MS + 100.0).contains(&late);
        println!("{{\"run\":{run},\"at_once_ms\":{at_once:.1},\"late_ms\":{late:.1},\"still\":{still},\"passed\":{passed}}}");
    }
    Ok(())
}

/// The least that `open` can measure: a window that is ready and only has to be shown. What a tool
/// takes on top of this is its own.
fn floor() -> Result<()> {
    let panel = panel();
    unsafe {
        RegisterHotKey(None, 1, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, VK_F11.0.into())?;
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            match (message.message, message.wParam.0) {
                (WM_HOTKEY, 1) => {
                    let _ = ShowWindow(panel, SW_SHOWNOACTIVATE);
                    let _ = RegisterHotKey(None, 2, MOD_NOREPEAT, VK_ESCAPE.0.into());
                }
                (WM_HOTKEY, 2) => {
                    let _ = ShowWindow(panel, SW_HIDE);
                    let _ = UnregisterHotKey(None, 2);
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn open(keys: &[VIRTUAL_KEY], runs: usize, picture: &str) -> Result<()> {
    let screen = Screen::start()?;
    let cover = cover(&screen);
    for run in 0..runs {
        to_front(cover);
        screen.settle();
        let (before, frames) = screen.watch(|| press(keys, HOLD_MS));
        let drawn = judge(&before, &frames, screen.width);
        screen.save(picture);
        let top = drawn.as_ref().map_or(String::new(), |drawn| owner_at(drawn.centre));
        let escapes = drawn.as_ref().and_then(|_| close(&screen, &before));
        report(run, &drawn, &top, escapes);
    }
    Ok(())
}

/// Opens the list and puts the cursor into its search. Returns the screen without the list.
fn open_search(screen: &Screen, cover: HWND, keys: &[VIRTUAL_KEY], focus: &[Vec<VIRTUAL_KEY>]) -> Vec<u8> {
    to_front(cover);
    screen.settle();
    let empty = screen.latest();
    press(keys, HOLD_MS);
    // First the time that a slow list needs to show anything, then until it is finished.
    sleep(CALM_MS as u64);
    screen.settle();
    if !focus.is_empty() {
        for step in focus {
            press(step, TYPE_MS);
            // Give a non-activating overlay time to promote to foreground before the next focus step.
            sleep(250);
        }
        sleep(CALM_MS as u64);
        screen.settle();
    }
    empty
}

fn search(keys: &[VIRTUAL_KEY], focus: &[Vec<VIRTUAL_KEY>], runs: usize, count: usize, picture: &str) -> Result<()> {
    let screen = Screen::start()?;
    let cover = cover(&screen);
    for run in 0..runs {
        let empty = open_search(&screen, cover, keys, focus);
        let query = query(searched(run, runs, count));
        let (last, start) = query.split_last().unwrap();
        type_keys(start);
        screen.settle();
        // The last key takes the list from nine rows to one, so nothing but its results looks right.
        let (before, frames) = screen.watch(|| press(&[*last], TYPE_MS));
        let drawn = judge(&before, &frames, screen.width);
        screen.save(picture);
        let top = drawn.as_ref().map_or(String::new(), |drawn| owner_at(drawn.centre));
        let escapes = close(&screen, &empty);
        report(run, &drawn, &top, escapes);
    }
    Ok(())
}

/// Proves that the tool holds the clips and finds them, whatever its files look like: ten clips from
/// the oldest to the newest have to come back to the clipboard whole.
fn recall(keys: &[VIRTUAL_KEY], focus: &[Vec<VIRTUAL_KEY>], pick: &[Vec<VIRTUAL_KEY>], count: usize) -> Result<()> {
    const PICKS: usize = 10;
    let screen = Screen::start()?;
    let cover = cover(&screen);
    let field = unsafe { GetWindow(cover, GW_CHILD)? };
    for run in 0..PICKS {
        let number = run * (count - 1) / (PICKS - 1);
        // A picture has no text to search for.
        let number = if is_picture(number) { number - 1 } else { number };
        let empty = open_search(&screen, cover, keys, focus);
        type_keys(&query(number));
        sleep(CALM_MS as u64);
        screen.settle();
        for step in pick {
            press(step, HOLD_MS);
            sleep(300);
        }
        let (wanted, started) = (text(number), now());
        let mut found = false;
        while !found && ms_between(started, now()) < 2000.0 {
            found = clipboard_text().is_some_and(|text| text.trim_end() == wanted);
            sleep(50);
        }
        println!("{{\"run\":{run},\"clip\":{number},\"found\":{found}}}");
        // Most lists have closed by themselves now, and the tool may have pasted into the field.
        if difference(&empty, &screen.latest()) > SMALL * 40 {
            close(&screen, &empty);
        }
        unsafe { SendMessageW(field, WM_SETTEXT, None, Some(LPARAM(w!("").0 as isize))) };
    }
    Ok(())
}

// --------------------------------------------------------------------------------------------- clips

/// Every tenth clip is a picture.
fn is_picture(number: usize) -> bool {
    number % 10 == 9
}

/// The other clips are texts of the kinds that people copy. Each ends with a number of its own, always
/// of the same length, so that a search for it finds this one and no other.
fn text(number: usize) -> String {
    const STARTS: [&str; 8] = [
        "https://example.com/articles/2026/12/a-longer-address-than-fits?page=",
        "Can you send me the invoice before Friday? It is order ",
        "cargo build --release --target x86_64-pc-windows-msvc # ",
        "SELECT id, name\r\n  FROM customers\r\n WHERE id = ",
        "Calle de Alcalá, ",
        "日本語のテキスト ",
        "👩‍👩‍👧 family photo ",
        "+34 600 000 ",
    ];
    format!("{}ref{number:05}", STARTS[number % STARTS.len()])
}

fn query(number: usize) -> Vec<VIRTUAL_KEY> {
    format!("ref{number:05}").chars().map(|char| key(&char.to_string())).collect()
}

/// The clips to search for lie all over the history. Each ends in 3, so it is never the newest of its
/// ten: the first row has to change too.
fn searched(run: usize, runs: usize, count: usize) -> usize {
    (count / 20 + run * count * 9 / 10 / runs) / 10 * 10 + 3
}

/// 640 by 360 pixels, a gradient.
fn picture(number: usize) -> Vec<u8> {
    let (width, height) = (640usize, 360usize);
    let mut bytes = Vec::with_capacity(40 + width * height * 4);
    for part in [40, width, height, 1 | (32 << 16), 0, width * height * 4, 0, 0, 0, 0] {
        bytes.extend((part as u32).to_le_bytes());
    }
    for at in 0..width * height {
        bytes.extend([(at % width * 2 / 5) as u8, (number * 37) as u8, (at / width * 2 / 3) as u8, 255]);
    }
    // The gradient repeats after 256 pictures. One pixel with the number keeps every picture its own.
    bytes[40..43].copy_from_slice(&(number as u32).to_le_bytes()[..3]);
    bytes
}

const TEXT_FORMAT: u32 = 13; // CF_UNICODETEXT
const PICTURE_FORMAT: u32 = 8; // CF_DIB

/// Copies as a program does: each clip replaces the one before it. The tool under test has to notice.
fn fill(count: usize, gap_ms: u64) -> Result<()> {
    // The clipboard needs an owner, and the owner has to answer messages.
    let owner = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WS_POPUP, 0, 0, 0, 0, None, None, None, None)? };
    let answer_messages = || unsafe {
        let mut message = MSG::default();
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&message);
        }
        sleep(1);
    };
    let started = now();
    let mut latest_ms = 0f64;
    for number in 0..count {
        // By the clock and not after a pause, so one slow copy does not move the rest.
        let due = (number as u64 * gap_ms) as f64;
        while ms_between(started, now()) < due {
            answer_messages();
        }
        let (format, bytes) = if is_picture(number) {
            (PICTURE_FORMAT, picture(number))
        } else {
            (TEXT_FORMAT, text(number).encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect())
        };
        with_clipboard(Some(owner), || unsafe {
            EmptyClipboard()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), GlobalLock(memory).cast(), bytes.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(format, Some(HANDLE(memory.0)))
        })?;
        latest_ms = latest_ms.max(ms_between(started, now()) - due);
    }
    let seconds = ms_between(started, now()) / 1000.0;
    println!("{{\"copied\":{count},\"gap_ms\":{gap_ms},\"seconds\":{seconds:.1},\"latest_ms\":{latest_ms:.1}}}");
    // The last clip needs its owner until the tool has read it.
    let ended = now();
    while ms_between(ended, now()) < 2000.0 {
        answer_messages();
    }
    Ok(())
}

fn clipboard_text() -> Option<String> {
    with_clipboard(None, || unsafe {
        let memory = HGLOBAL(GetClipboardData(TEXT_FORMAT)?.0);
        let units = std::slice::from_raw_parts(GlobalLock(memory).cast::<u16>(), GlobalSize(memory) / 2);
        let text = String::from_utf16_lossy(units.split(|&unit| unit == 0).next().unwrap());
        let _ = GlobalUnlock(memory);
        Ok(text)
    })
    .ok()
}

/// Only one program at a time can have the clipboard open, so this waits for its turn.
fn with_clipboard<T>(owner: Option<HWND>, act: impl FnOnce() -> Result<T>) -> Result<T> {
    let started = now();
    while let Err(why) = unsafe { OpenClipboard(owner) } {
        if ms_between(started, now()) > 1000.0 {
            return Err(why);
        }
        sleep(2);
    }
    let answer = act();
    unsafe { CloseClipboard()? };
    answer
}
