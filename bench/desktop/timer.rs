//! Real input and screen observation on a disposable X11 or macOS desktop.
#[path = "../timer/src/judge.rs"]
mod judge;

use judge::{Drawn, Frame, SMALL, difference, judge};
use std::ffi::{CString, c_char};
use std::io::Write;
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn setup(width: &mut usize, height: &mut usize, cover: bool) -> bool;
    fn front();
    fn pump();
    fn panel(visible: bool, ink: bool);
    fn capture(gray: *mut u8) -> bool;
    fn owner(x: usize, y: usize) -> i32;
    fn key(name: *const c_char, modifiers: u32, down: bool) -> bool;
    #[cfg(target_os = "linux")]
    fn click(x: i32, y: i32, down: bool) -> bool;
    fn copy_text(text: *const c_char) -> bool;
    fn copy_picture(pixels: *const u8) -> bool;
    fn holds(text: *const c_char) -> bool;
}

const HOLD: u64 = 80;
const TYPE: u64 = 25;
const CALM: Duration = Duration::from_millis(800);

fn wait(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        unsafe { pump() };
        std::thread::sleep(Duration::from_millis(1));
    }
}

struct Chord {
    name: CString,
    modifiers: u32,
}

impl Chord {
    fn parse(keys: &str) -> Self {
        let mut parts = keys.rsplit('+');
        let name = CString::new(parts.next().unwrap()).unwrap();
        let mut modifiers = 0;
        for mod_key in parts {
            modifiers |= match mod_key {
                "ctrl" => 1,
                "shift" => 2,
                "alt" => 4,
                "super" | "cmd" => 8,
                _ => panic!("unknown modifier: {mod_key}"),
            };
        }
        Self { name, modifiers }
    }

    fn send(&self, down: bool) {
        assert!(
            unsafe { key(self.name.as_ptr(), self.modifiers, down) },
            "key {:?}",
            self.name
        );
    }

    fn press(&self, ms: u64) {
        self.send(true);
        wait(ms);
        self.send(false);
    }
}

fn sequence(keys: &str, hold: u64, gap: u64) {
    if keys != "-" {
        for step in keys.split(',') {
            #[cfg(target_os = "linux")]
            if let Some(point) = step.strip_prefix("click@") {
                let (x, y) = point.split_once('x').unwrap();
                let (x, y) = (x.parse().unwrap(), y.parse().unwrap());
                assert!(unsafe { click(x, y, true) });
                wait(HOLD);
                assert!(unsafe { click(x, y, false) });
                wait(gap);
                continue;
            }
            Chord::parse(step).press(hold);
            wait(gap);
        }
    }
}

fn type_text(text: &str) {
    for letter in text.chars() {
        Chord::parse(&letter.to_string()).press(TYPE);
        wait(TYPE);
    }
}

struct Screen {
    width: usize,
    height: usize,
}

struct Controls<'a> {
    show: Chord,
    focus: &'a str,
    pick: &'a str,
    dismiss: Chord,
}

enum Action<'a> {
    Press(&'a Chord, u64),
    Panel { late: bool },
    Still,
}

impl Screen {
    fn start(cover: bool) -> Self {
        let (mut width, mut height) = (0, 0);
        assert!(
            unsafe { setup(&mut width, &mut height, cover) },
            "desktop unavailable"
        );
        let screen = Self { width, height };
        if cover {
            screen.ready();
        }
        screen
    }

    fn shot(&self) -> Vec<u8> {
        unsafe { pump() };
        let mut gray = vec![0; self.width * self.height];
        assert!(unsafe { capture(gray.as_mut_ptr()) }, "lost the display");
        gray
    }

    fn save(&self, name: &str, gray: &[u8]) {
        let mut out = std::fs::File::create(format!("{name}.pgm")).unwrap();
        writeln!(out, "P5\n{} {}\n255", self.width, self.height).unwrap();
        out.write_all(gray).unwrap();
    }

    fn settle(&self) {
        let start = Instant::now();
        let mut change = start;
        let mut last = self.shot();
        while change.elapsed() < CALM && start.elapsed() < Duration::from_secs(5) {
            wait(24);
            let current = self.shot();
            if difference(&last, &current) >= SMALL {
                change = Instant::now();
                last = current;
            }
        }
    }

    fn ready(&self) {
        unsafe { front() };
        self.settle();
    }

    // Sample while the key is held too. Assign the capture's completion time:
    // neither native snapshot API supplies a presentation timestamp.
    fn watch(&self, action: Action, picture: Option<&str>) -> (Vec<u8>, Option<Drawn>) {
        let before = self.shot();
        let mut frames: Vec<Frame> = vec![];
        let started = Instant::now();
        let mut change = started;
        let mut held = true;
        match action {
            Action::Press(chord, _) => chord.send(true),
            Action::Panel { late } => unsafe { panel(true, !late) },
            Action::Still => (),
        }
        loop {
            let since = started.elapsed().as_millis() as u64;
            if held {
                match action {
                    Action::Press(chord, ms) if since >= ms => {
                        chord.send(false);
                        held = false;
                    }
                    Action::Panel { late: true } if since >= 200 => {
                        unsafe { panel(true, true) };
                        held = false;
                    }
                    _ => (),
                }
            }
            let gray = self.shot();
            let ms = started.elapsed().as_secs_f64() * 1000.;
            let previous = frames.last().map_or(&before, |frame| &frame.gray);
            if difference(previous, &gray) >= SMALL {
                change = Instant::now();
                frames.push(Frame { ms, gray });
            }
            let can_finish_early = !frames.is_empty() || matches!(action, Action::Still);
            if ms >= 5000. || (can_finish_early && ms >= 1500. && change.elapsed() >= CALM) {
                break;
            }
            wait(1);
        }
        if held && let Action::Press(chord, _) = action {
            chord.send(false);
        }
        let drawn = judge(&before, &frames, self.width);
        if let Some(name) = picture {
            let after = self.shot();
            self.save(name, &after);
            if drawn.is_none() {
                self.save(&format!("{name}-unchanged-before"), &before);
                self.save(&format!("{name}-unchanged-after"), &after);
            }
        }
        (before, drawn)
    }

    fn close(&self, empty: &[u8], dismiss: &Chord) -> Option<usize> {
        let open = difference(empty, &self.shot());
        for attempt in 1..=4 {
            dismiss.press(HOLD);
            for _ in 0..20 {
                if difference(empty, &self.shot()) <= open / 5 {
                    return Some(attempt);
                }
                wait(50);
            }
        }
        None
    }

    fn selftest(&self) {
        for run in 0..3 {
            let trial = |late| {
                let (_, drawn) = self.watch(Action::Panel { late }, None);
                unsafe { panel(false, false) };
                self.settle();
                drawn.map_or(-1., |d| d.drawn_ms)
            };
            let (at_once, late) = (trial(false), trial(true));
            let still = self.watch(Action::Still, None).1.is_none();
            let passed = still && (0.0..100.0).contains(&at_once) && (200.0..300.0).contains(&late);
            println!(
                r#"{{"run":{run},"at_once_ms":{at_once:.2},"late_ms":{late:.2},"still":{still},"passed":{passed}}}"#
            );
        }
    }

    fn search_field(&self, keys: &Controls) -> Vec<u8> {
        self.ready();
        let empty = self.shot();
        keys.show.press(HOLD);
        wait(800);
        self.settle();
        if keys.focus != "-" {
            sequence(keys.focus, TYPE, 250);
            wait(800);
            self.settle();
        }
        empty
    }

    fn measure(&self, what: &str, keys: &Controls, count: usize, runs: usize) {
        for run in 0..runs {
            let (empty, drawn) = if what == "search" {
                let empty = self.search_field(keys);
                let number = (count / 20 + run * count * 9 / 10 / runs) / 10 * 10 + 3;
                let query = format!("ref{number:05}");
                let (start, last) = query.split_at(query.len() - 1);
                type_text(start);
                self.settle();
                (
                    empty,
                    self.watch(Action::Press(&Chord::parse(last), TYPE), Some(what))
                        .1,
                )
            } else {
                self.ready();
                self.watch(Action::Press(&keys.show, HOLD), Some(what))
            };
            if let Some(Drawn {
                first_ms,
                drawn_ms,
                changed,
                detail,
                centre: (x, y),
            }) = drawn
            {
                let pid = unsafe { owner(x, y) };
                println!(r#"{{"owner":{pid}}}"#);
                std::io::stdout().flush().unwrap();
                let mut ack = String::new();
                std::io::stdin().read_line(&mut ack).unwrap();
                assert_eq!(ack.trim(), pid.to_string());
                let escapes = self
                    .close(&empty, &keys.dismiss)
                    .map_or("null".into(), |n| n.to_string());
                println!(
                    r#"{{"run":{run},"first_ms":{first_ms:.2},"drawn_ms":{drawn_ms:.2},"changed":{changed},"detail":{detail},"pid":{pid},"escapes":{escapes}}}"#
                );
            } else {
                println!(r#"{{"run":{run},"drawn_ms":null,"escapes":null,"pid":0}}"#);
                self.close(&empty, &keys.dismiss);
            }
        }
    }

    fn recall(&self, keys: &Controls, count: usize, runs: usize) {
        for run in 0..runs {
            let number = run * (count - 1) / (runs - 1);
            let number = if number % 10 == 9 { number - 1 } else { number };
            let empty = self.search_field(keys);
            type_text(&format!("ref{number:05}"));
            wait(800);
            self.settle();
            self.save(&format!("pick-{number:05}"), &self.shot());
            sequence(keys.pick, HOLD, 300);
            let wanted = text(number);
            let start = Instant::now();
            let found = loop {
                if unsafe { holds(wanted.as_ptr()) } {
                    break true;
                }
                if start.elapsed().as_secs() >= 2 {
                    break false;
                }
                wait(50);
            };
            println!(r#"{{"run":{run},"clip":{number},"found":{found}}}"#);
            if difference(&empty, &self.shot()) > SMALL * 40 {
                self.close(&empty, &keys.dismiss);
            }
        }
    }
}

fn text(n: usize) -> CString {
    const STARTS: [&str; 8] = [
        "https://example.com/articles/2026/12/a-longer-address-than-fits?page=",
        "Can you send me the invoice before Friday? It is order ",
        "cargo build --release --target x86_64-pc-windows-msvc # ",
        "SELECT id, name\n  FROM customers\n WHERE id = ",
        "Calle de Alcalá, ",
        "日本語のテキスト ",
        "👩‍👩‍👧 family photo ",
        "+34 600 000 ",
    ];
    CString::new(format!("{}ref{n:05}", STARTS[n % STARTS.len()])).unwrap()
}

fn fill(count: usize, gap_ms: u64) {
    let mut previous = Instant::now();
    let mut shortest = Duration::MAX;
    let mut longest = Duration::ZERO;
    let mut pixels = vec![0u8; 640 * 360 * 4];
    for n in 0..count {
        // A clipboard write can stall for longer than a whole interval. Never
        // catch up by overwriting it before a reader has had its turn.
        if n != 0 {
            wait(gap_ms);
        }
        if n % 10 == 9 {
            for (at, pixel) in pixels.chunks_exact_mut(4).enumerate() {
                pixel.copy_from_slice(&[
                    ((359 - at / 640) * 2 / 3) as u8,
                    (n * 37) as u8,
                    (at % 640 * 2 / 5) as u8,
                    255,
                ]);
            }
            let [b, g, r, _] = (n as u32).to_le_bytes();
            pixels[(359 * 640 * 4)..][..3].copy_from_slice(&[r, g, b]);
            assert!(unsafe { copy_picture(pixels.as_ptr()) });
        } else {
            assert!(unsafe { copy_text(text(n).as_ptr()) });
        }
        let written = Instant::now();
        if n != 0 {
            let gap = written - previous;
            shortest = shortest.min(gap);
            longest = longest.max(gap);
        }
        previous = written;
    }
    // X11 needs a live owner to answer selection requests for the last image.
    wait(2000);
    println!(
        r#"{{"copied":{count},"gap_ms":{gap_ms},"shortest_ms":{},"longest_ms":{}}}"#,
        shortest.as_millis(),
        longest.as_millis()
    );
}

fn main() {
    assert!(
        std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
            && std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted"),
        "Only run on a disposable GitHub-hosted desktop"
    );
    let args: Vec<_> = std::env::args().collect();
    let cmd = args[1].as_str();
    let screen = Screen::start(cmd != "fill" && cmd != "display");
    match cmd {
        "display" => println!(r#"{{"width":{},"height":{}}}"#, screen.width, screen.height),
        "selftest" => screen.selftest(),
        "fill" => fill(args[2].parse().unwrap(), args[3].parse().unwrap()),
        "floor" | "open" | "search" | "recall" => {
            let keys = Controls {
                show: Chord::parse(&args[2]),
                focus: &args[3],
                pick: &args[4],
                dismiss: Chord::parse(&args[5]),
            };
            let count = args[6].parse().unwrap();
            let runs = args[7].parse().unwrap();
            if cmd == "recall" {
                screen.recall(&keys, count, runs);
            } else {
                screen.measure(cmd, &keys, count, runs);
            }
        }
        _ => panic!("unknown command"),
    }
}
