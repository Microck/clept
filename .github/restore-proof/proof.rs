
// ---- the proof of restore-unified ----------------------------------------------------
//
// build.sh puts this after a copy of tests/linux.rs, as a test file of its own. One start is one row of one
// build. It only presses, reads and writes down what happened, one JSON object a line. judge.py decides.

use std::fs::File;
use std::io::Write as _;
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, Sender};
use std::time::{SystemTime, UNIX_EPOCH};

use x11rb::connection::RequestConnection as _;
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};

/// The name of the window that gets the pastes.
const TARGET: &str = "restore-proof";
/// How long a waiting reader leaves each part. Clept drops a reader 30 s after the last part it sent.
const HOLD: Duration = Duration::from_secs(4);

#[derive(Clone)]
struct Log {
    start: Instant,
    file: Arc<Mutex<File>>,
}

impl Log {
    /// Milliseconds since the start.
    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64() * 1000.0
    }

    fn say(&self, what: &str, more: &str) {
        self.say_at(self.now(), what, more);
    }

    fn say_at(&self, at: f64, what: &str, more: &str) {
        let comma = if more.is_empty() { "" } else { ", " };
        let line = format!("{{\"t\": {at:.3}, \"what\": \"{what}\"{comma}{more}}}\n");
        self.file.lock().unwrap().write_all(line.as_bytes()).unwrap();
    }
}

fn sha256(file: &Path) -> String {
    let out = Command::new("sha256sum").arg(file).output().unwrap();
    assert!(out.status.success(), "no hash of {}", file.display());
    // It puts a backslash before the hash of a file with an odd name.
    String::from_utf8(out.stdout).unwrap().trim_start_matches('\\').split(' ').next().unwrap().to_owned()
}

/// A number in kB from a file such as /proc/1/status.
fn kb(text: &str, name: &str) -> Option<u64> {
    text.lines().find_map(|line| line.strip_prefix(name)?.trim().strip_suffix("kB")?.trim().parse().ok())
}

fn status(pid: u32, name: &str) -> u64 {
    kb(&std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap(), name).unwrap()
}

fn pid_of(program: &str) -> u32 {
    let out = Command::new("pgrep").args(["-x", program]).output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().parse().unwrap_or_else(|_| panic!("not exactly one {program}"))
}

/// One clip that is in the history before Clept starts.
struct Seed {
    name: &'static str,
    /// What Linux programs ask for, and its bytes.
    types: Vec<(&'static str, Vec<u8>)>,
}

impl Seed {
    /// From the files that fixtures.py made, in the folder of PROOF_PAYLOADS.
    fn new(name: &'static str) -> Seed {
        let files: &[(&'static str, &str)] = match name {
            "a" | "b" | "c" => &[(PNG, "png")],
            // 4 kB of text with formatting.
            "rich" => &[(TEXT, "txt"), (HTML, "html")],
            _ => &[(TEXT, "txt")],
        };
        let folder = PathBuf::from(std::env::var_os("PROOF_PAYLOADS").unwrap());
        let types = files.iter().map(|&(kind, end)| (kind, std::fs::read(folder.join(format!("{name}.{end}"))).unwrap()));
        Seed { name, types: types.collect() }
    }

    fn clip(&self) -> Clip {
        let formats = self.types.iter().map(|(name, bytes)| {
            let kept = match *name {
                PNG => clept::store::PNG,
                TEXT => clept::store::TEXT,
                other => other,
            };
            (kept.to_owned(), bytes.clone())
        });
        let formats = formats.collect();
        if self.types[0].0 == PNG {
            return Clip { kind: Kind::Image, size: (5120, 2880), text: String::new(), formats };
        }
        let start = &self.types[0].1[..self.types[0].1.len().min(Clip::TEXT_MAX)];
        Clip { kind: Kind::Text, size: (0, 0), text: String::from_utf8(start.to_vec()).unwrap(), formats }
    }
}

struct Proof {
    run: Running,
    log: Log,
    pid: u32,
    seeds: Vec<Seed>,
    /// Of each seed in the history.
    hashes: Vec<u64>,
    /// Every level so far: when, and kB.
    levels: Arc<Mutex<Vec<(f64, u64)>>>,
    /// Every new owner of the clipboard.
    owners: Receiver<f64>,
    /// Every V that the target hears.
    pastes: Receiver<f64>,
}

impl Proof {
    /// The first seed is the newest clip.
    fn start(log: Log, paste: bool, names: &[&'static str]) -> Proof {
        let seeds: Vec<Seed> = names.iter().map(|&name| Seed::new(name)).collect();
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let key = clept::key::load().unwrap().unwrap_or_else(|| clept::key::create().unwrap());
        let dir = std::env::temp_dir().join(format!("restore-proof-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let settings = Settings { paste, ..Settings::default() };
        settings.save(&dir.join("settings.txt")).unwrap();
        for seed in &seeds {
            for (kind, bytes) in &seed.types {
                let file = dir.join("seed");
                std::fs::write(&file, bytes).unwrap();
                log.say("seed", &format!("\"clip\": \"{}\", \"type\": \"{kind}\", \"bytes\": {}, \"sha\": \"{}\"", seed.name, bytes.len(), sha256(&file)));
            }
        }
        // Before the start, so nothing of receiving them is left in Clept.
        let hashes: Vec<u64> = {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
            let store = Store::open(&dir.join("history"), &key).unwrap();
            for (at, seed) in seeds.iter().enumerate().rev() {
                store.save(seed.clip(), now - 60_000 - 1000 * at as u64, settings.limits()).unwrap();
            }
            let index = Index::from_bytes(store.list().unwrap());
            index.search("").into_iter().map(|at| index.row(at).hash).collect()
        };
        assert_eq!(hashes.len(), seeds.len());

        until("the Clept before this one to end", || (!window_process()).then_some(()));
        let clept = clept().env("CLEPT_DIR", &dir).env_remove("WAYLAND_DISPLAY").spawn().unwrap();
        let pid = clept.id();
        let run = Running { _turn: turn, clept, desktop: Desktop::new(), dir, key };
        until("the window's process", || window_process().then_some(()));
        wait(500);
        for (program, pid) in [("clept", pid), ("clept-window", pid_of("clept-window"))] {
            log.say("exe", &format!("\"program\": \"{program}\", \"pid\": {pid}, \"sha\": \"{}\"", sha256(Path::new(&format!("/proc/{pid}/exe")))));
        }
        let environment = std::fs::read(format!("/proc/{pid}/environ")).unwrap();
        let names = environment.split(|&byte| byte == 0).map(|pair| String::from_utf8_lossy(pair.split(|&byte| byte == b'=').next().unwrap()).into_owned());
        let odd: Vec<String> = names.filter(|name| name.starts_with("MALLOC_") || name == "GLIBC_TUNABLES").collect();
        log.say("allocator", &format!("\"set\": {odd:?}"));

        let levels = Arc::new(Mutex::new(Vec::new()));
        sample(log.clone(), pid, levels.clone());
        let (owners, pastes) = open_target(log.clone());
        let proof = Proof { run, log, pid, seeds, hashes, levels, owners, pastes };
        proof.until_target();
        // The first opening makes things that stay.
        proof.run.desktop.hotkey();
        proof.run.desktop.press(&[ESCAPE]);
        proof.run.desktop.until_closed();
        proof.until_target();
        proof
    }

    fn until_target(&self) {
        until("the target in front", || (self.run.desktop.front().as_deref() == Some(TARGET)).then_some(()));
        wait(300);
    }

    fn seed(&self, name: &str) -> usize {
        self.seeds.iter().position(|seed| seed.name == name).unwrap()
    }

    /// The history as the list shows it.
    fn order(&self) -> Vec<u64> {
        let (_, index) = self.run.history();
        index.search("").into_iter().map(|at| index.row(at).hash).collect()
    }

    /// As the key of Desktop, but no sample is under way from before its time until the server has dealt with it.
    /// See `sample`. The 15 ms come after that, so they hold up no sample.
    fn key(&self, key: u8, down: bool) {
        let desktop = &self.run.desktop;
        let what = if down { KEY_PRESS_EVENT } else { KEY_RELEASE_EVENT };
        let levels = self.levels.lock().unwrap();
        let at = self.log.now();
        desktop.x.xtest_fake_input(what, key, CURRENT_TIME, desktop.root, 0, 0, 0).unwrap().check().unwrap();
        drop(levels);
        wait(15);
        self.log.say_at(at, "key", &format!("\"key\": {key}, \"down\": {down}"));
    }

    fn press(&self, key: u8) {
        self.key(key, true);
        self.key(key, false);
    }

    /// The middle level of 500 ms in which it did not move by more than 1 MB.
    fn still(&self) -> u64 {
        wait(500);
        until("Clept to be quiet", || {
            let from = self.log.now() - 500.0;
            let levels = self.levels.lock().unwrap();
            let mut last: Vec<u64> = levels.iter().rev().take_while(|level| level.0 >= from).map(|level| level.1).collect();
            last.sort_unstable();
            (last.len() >= 6 && last[last.len() - 1] - last[0] <= 1000).then(|| last[last.len() / 2])
        })
    }

    /// Picks these clips, which have to be below each other in the list. With Shift it stays down.
    fn pick(&self, names: &[&str], shift: bool) {
        let desktop = &self.run.desktop;
        let order = self.order();
        let rows: Vec<usize> = names.iter().map(|name| order.iter().position(|&hash| hash == self.hashes[self.seed(name)]).unwrap()).collect();
        assert!(rows.windows(2).all(|two| two[1] == two[0] + 1), "{names:?} are in rows {rows:?}");
        desktop.hotkey();
        (0..rows[0]).for_each(|_| self.press(DOWN));
        if names.len() > 1 {
            // Marks one and goes to the next.
            names.iter().for_each(|_| self.press(TAB));
        }
        if shift {
            self.key(SHIFT, true);
        }
        let before = self.still();
        // The peak starts again from what it holds now.
        std::fs::write(format!("/proc/{}/clear_refs", self.pid), "5").unwrap();
        let rss = status(self.pid, "VmRSS:");
        while self.owners.try_recv().is_ok() || self.pastes.try_recv().is_ok() {}
        self.log.say("before", &format!("\"clips\": {names:?}, \"kb\": {before}, \"rss\": {rss}, \"shift\": {shift}"));
        self.press(ENTER);
        desktop.until_closed();
    }

    /// Waits until Clept has written, and answers when.
    fn written(&self) -> f64 {
        self.owners.recv_timeout(Duration::from_secs(15)).expect("a new owner of the clipboard")
    }

    /// Waits until the target heard V. A paste that never comes is a result, which judge.py sees by itself.
    fn pasted(&self) {
        self.pastes.recv_timeout(Duration::from_secs(5)).ok();
    }

    /// The samples of the next 500 ms are those of this step.
    fn step(&self, name: &str) {
        let (from, server) = (self.log.now(), status(pid_of("Xvfb"), "VmRSS:"));
        wait(500);
        self.log.say("step", &format!("\"name\": \"{name}\", \"from\": {from:.3}, \"to\": {:.3}, \"xvfb_kb\": {server}", self.log.now()));
    }

    /// Paste is off. When it is over, the clip is on top.
    fn pick_only(&self, name: &str) {
        self.pick(&[name], false);
        self.written();
        until("the picked clip to move up", || (self.order()[0] == self.hashes[self.seed(name)]).then_some(()));
    }

    fn targets(&self, clip: &str) {
        let desktop = &self.run.desktop;
        let bytes = desktop.read("TARGETS").unwrap_or_default();
        let names: Vec<String> = bytes.as_chunks::<4>().0.iter().map(|atom| name_of(&desktop.x, u32::from_ne_bytes(*atom))).collect();
        self.log.say("targets", &format!("\"clip\": \"{clip}\", \"types\": {names:?}"));
    }

    fn reader(&self, name: &'static str, clip: &'static str, kind: &'static str, waits: bool) -> Reader {
        self.log.say("asks", &format!("\"reader\": \"{name}\", \"clip\": \"{clip}\", \"type\": \"{kind}\", \"waits\": {waits}"));
        let file = self.run.dir.join(name);
        let (orders, order) = channel();
        let (tell_two, two) = channel();
        let (tell_end, end) = channel();
        let (log, to) = (self.log.clone(), file.clone());
        std::thread::spawn(move || {
            take(&log, name, kind, &to, waits, &order, &tell_two);
            tell_end.send(()).ok();
        });
        Reader { log: self.log.clone(), name, file, orders, two, end }
    }

    /// All of one type at once, as most programs read.
    fn read(&self, name: &'static str, clip: &'static str, kind: &'static str) {
        self.reader(name, clip, kind, false).ends();
    }
}

struct Reader {
    log: Log,
    name: &'static str,
    file: PathBuf,
    orders: Sender<Order>,
    two: Receiver<()>,
    end: Receiver<()>,
}

enum Order {
    /// Take the rest without waiting.
    Finish,
    /// Close the window in the middle.
    Close,
}

impl Reader {
    fn has_two(&self) {
        self.heard(&self.two);
    }

    fn ends(&self) {
        // Also of a lost one, so the driver always does the same things.
        self.heard(&self.end);
        let bytes = std::fs::metadata(&self.file).unwrap().len();
        self.log.say("file", &format!("\"reader\": \"{}\", \"bytes\": {bytes}, \"sha\": \"{}\"", self.name, sha256(&self.file)));
    }

    /// A lost reader is a result and not the end of the row.
    fn heard(&self, what: &Receiver<()>) {
        if what.recv_timeout(Duration::from_secs(30)).is_err() {
            self.log.say("lost", &format!("\"reader\": \"{}\"", self.name));
        }
    }
}

fn name_of(x: &RustConnection, atom: Atom) -> String {
    if atom == NONE {
        return "NONE".to_owned();
    }
    String::from_utf8(x.get_atom_name(atom).unwrap().reply().unwrap().name).unwrap()
}

/// Reads the clipboard as X11 programs do, on a connection of its own, and writes down every part.
fn take(log: &Log, name: &str, kind: &str, file: &Path, mut waits: bool, orders: &Receiver<Order>, two: &Sender<()>) {
    let mut file = File::create_new(file).unwrap();
    let (x, screen) = x11rb::connect(None).unwrap();
    let atoms = Atoms::new(&x).unwrap().reply().unwrap();
    let window = hidden_window(&x, screen);
    let wanted = x.intern_atom(false, kind.as_bytes()).unwrap().reply().unwrap().atom;
    x.convert_selection(window, atoms.CLIPBOARD, wanted, atoms.HERE, CURRENT_TIME).unwrap().check().unwrap();
    let answer = loop {
        if let Event::SelectionNotify(answer) = x.wait_for_event().unwrap() {
            break answer;
        }
    };
    if answer.property == NONE {
        return log.say("refused", &format!("\"reader\": \"{name}\""));
    }
    // Only from here on. So each new value it hears of is one part, and not the announcement.
    let listen = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
    x.change_window_attributes(window, &listen).unwrap().check().unwrap();
    // Taking a property deletes it, which asks for the next part.
    let get = || x.get_property(true, window, atoms.HERE, AtomEnum::ANY, 0, u32::MAX / 4).unwrap().reply().unwrap();
    let first = get();
    let kind = name_of(&x, first.type_);
    if kind != "INCR" {
        file.write_all(&first.value).unwrap();
        return log.say("whole", &format!("\"reader\": \"{name}\", \"bytes\": {}, \"type\": \"{kind}\"", first.value.len()));
    }
    let announced = first.value32().and_then(|mut numbers| numbers.next()).unwrap_or(0);
    log.say("incr", &format!("\"reader\": \"{name}\", \"announced\": {announced}"));
    for count in 0.. {
        loop {
            match x.wait_for_event().unwrap() {
                Event::PropertyNotify(changed) if changed.atom == atoms.HERE && changed.state == Property::NEW_VALUE => break,
                _ => {}
            }
        }
        // Now a part lies ready, and Clept can send nothing more until it is taken.
        let came = log.now();
        let mut held = false;
        if waits && count >= 2 {
            match orders.recv_timeout(HOLD) {
                // This part lay ready for less than the whole wait, so it does not count as held.
                Ok(Order::Finish) | Err(RecvTimeoutError::Disconnected) => waits = false,
                Err(RecvTimeoutError::Timeout) => held = true,
                Ok(Order::Close) => {
                    x.destroy_window(window).unwrap().check().unwrap();
                    return log.say("closed", &format!("\"reader\": \"{name}\", \"came\": {came:.3}"));
                }
            }
        }
        let part = get();
        let kind = name_of(&x, part.type_);
        file.write_all(&part.value).unwrap();
        let what = format!("\"reader\": \"{name}\", \"n\": {count}, \"came\": {came:.3}, \"bytes\": {}, \"type\": \"{kind}\", \"held\": {held}", part.value.len());
        log.say("part", &what);
        if count == 1 {
            two.send(()).ok();
        }
        if part.value.is_empty() {
            return;
        }
    }
}

/// Every 25 ms until Clept ends: what it holds, and whether Shift is down. The lock is held from before its time
/// until after the look at the keys, and `Proof::key` holds it too. So a sample from before a key saw none of it.
fn sample(log: Log, pid: u32, levels: Arc<Mutex<Vec<(f64, u64)>>>) {
    std::thread::spawn(move || {
        let (x, _) = x11rb::connect(None).unwrap();
        let mut next = Instant::now();
        loop {
            let mut levels = levels.lock().unwrap();
            let at = log.now();
            let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")) else { return };
            // Empty once the process ends.
            let (Some(anonymous), Some(swap)) = (kb(&text, "Anonymous:"), kb(&text, "Swap:")) else { return };
            let keys = x.query_keymap().unwrap().reply().unwrap().keys;
            let shift = keys[SHIFT as usize / 8] & (1 << (SHIFT % 8)) != 0;
            log.say_at(at, "level", &format!("\"kb\": {anonymous}, \"swap\": {swap}, \"shift\": {shift}"));
            levels.push((at, anonymous));
            drop(levels);
            next = (next + Duration::from_millis(25)).max(Instant::now());
            std::thread::sleep(next - Instant::now());
        }
    });
}

/// The window that gets the pastes. It writes down its keys, its focus and each new owner of the clipboard, and
/// answers when a new owner and when a V came.
fn open_target(log: Log) -> (Receiver<f64>, Receiver<f64>) {
    let (tell, owners) = channel();
    let (tell_paste, pastes) = channel();
    std::thread::spawn(move || {
        let (x, screen) = x11rb::connect(None).unwrap();
        let atoms = Atoms::new(&x).unwrap().reply().unwrap();
        let (root, window) = (x.setup().roots[screen].root, x.generate_id().unwrap());
        let events = CreateWindowAux::new().event_mask(EventMask::KEY_PRESS | EventMask::KEY_RELEASE | EventMask::FOCUS_CHANGE);
        x.create_window(0, window, root, 0, 0, 300, 200, 0, WindowClass::INPUT_OUTPUT, 0, &events).unwrap().check().unwrap();
        let class = format!("{TARGET}\0{TARGET}\0");
        x.change_property8(PropMode::REPLACE, window, AtomEnum::WM_CLASS, AtomEnum::STRING, class.as_bytes()).unwrap().check().unwrap();
        x.xfixes_query_version(5, 0).unwrap().reply().unwrap();
        x.xfixes_select_selection_input(window, atoms.CLIPBOARD, SelectionEventMask::SET_SELECTION_OWNER).unwrap().check().unwrap();
        x.map_window(window).unwrap().check().unwrap();
        loop {
            // It ends with the test.
            let Ok(event) = x.wait_for_event() else { return };
            let at = log.now();
            match event {
                Event::XfixesSelectionNotify(new) => {
                    log.say_at(at, "owner", &format!("\"window\": {}, \"stamp\": {}", new.owner, new.timestamp));
                    tell.send(at).ok();
                }
                Event::KeyPress(key) => {
                    log.say_at(at, "target-key", &key_line(&key, true));
                    if key.detail == V {
                        tell_paste.send(at).ok();
                    }
                }
                Event::KeyRelease(key) => log.say_at(at, "target-key", &key_line(&key, false)),
                Event::FocusIn(focus) => log.say_at(at, "focus", &format!("\"in\": true, \"mode\": {}, \"detail\": {}", u8::from(focus.mode), u8::from(focus.detail))),
                Event::FocusOut(focus) => log.say_at(at, "focus", &format!("\"in\": false, \"mode\": {}, \"detail\": {}", u8::from(focus.mode), u8::from(focus.detail))),
                _ => {}
            }
        }
    });
    (owners, pastes)
}

fn key_line(key: &KeyPressEvent, down: bool) -> String {
    format!("\"key\": {}, \"down\": {down}, \"state\": {}, \"stamp\": {}", key.detail, u16::from(key.state), key.time)
}

/// One row, whose name and file are in PROOF_ROW and PROOF_OUT.
#[test]
#[ignore = "takes over the clipboard and the keyboard, and is only for GitHub's own machines"]
fn restore_proof() {
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"), "only for GitHub's own machines");
    let row = std::env::var("PROOF_ROW").unwrap();
    let file = File::create_new(std::env::var_os("PROOF_OUT").unwrap()).unwrap();
    let log = Log { start: Instant::now(), file: Arc::new(Mutex::new(file)) };
    log.say("start", &format!("\"row\": \"{row}\""));
    match row.as_str() {
        "one" => memory_row(&log, &["a"], true),
        "three" => memory_row(&log, &["a", "b", "c"], false),
        "text" => memory_row(&log, &["rich"], true),
        "readers" => reader_row(&log),
        "order" => order_row(&log),
        other => panic!("no row {other}"),
    }
    log.say("end", "");
}

/// Pastes all seeds. With one of them, the held Shift makes the moment last.
fn memory_row(log: &Log, names: &[&'static str], shift: bool) {
    let proof = Proof::start(log.clone(), true, names);
    proof.pick(names, shift);
    let mut wrote = 0.0;
    for _ in names {
        wrote = proof.written();
    }
    if shift {
        let left = wrote + 600.0 - log.now();
        wait(left.max(0.0) as u64);
        proof.key(SHIFT, false);
    }
    // The last paste can come late, and the moment after it needs a distance.
    names.iter().for_each(|_| proof.pasted());
    wait(1000);
    proof.step("after");
    log.say("peak", &format!("\"kb\": {}", status(proof.pid, "VmHWM:")));
    // Only now, as a reader makes Clept hold more.
    let last = names[names.len() - 1];
    proof.targets(last);
    if last == "rich" {
        proof.read("text", "rich", TEXT);
        proof.read("html", "rich", HTML);
    } else {
        proof.read("picture", last, PNG);
    }
}

/// Three pictures as in the row `three`, and a program that asks for each as soon as it hears V. It is a row of its
/// own, as a transfer under way keeps its picture in memory.
fn order_row(log: &Log) {
    let proof = Proof::start(log.clone(), true, &["a", "b", "c"]);
    proof.pick(&["a", "b", "c"], false);
    let readers = [("read-a", "a"), ("read-b", "b"), ("read-c", "c")].map(|(name, clip)| {
        proof.written();
        proof.pasted();
        proof.reader(name, clip, PNG, false)
    });
    readers.iter().for_each(Reader::ends);
}

/// Slow readers, then the sizes and types. Paste is off.
fn reader_row(log: &Log) {
    let limit = Desktop::new().x.maximum_request_bytes();
    // As in Clept, src/linux/x11.rs.
    let part = (limit - 64).min(256 * 1024);
    log.say("limit", &format!("\"bytes\": {limit}, \"part\": {part}"));
    let proof = Proof::start(log.clone(), false, &["a", "b", "c", "part", "more", "rich"]);

    proof.pick_only("a");
    proof.targets("a");
    let first = proof.reader("first", "a", PNG, true);
    first.has_two();
    proof.still();
    proof.step("a");
    proof.pick_only("b");
    let second = proof.reader("second", "b", PNG, true);
    second.has_two();
    proof.still();
    proof.step("b");
    proof.pick_only("c");
    proof.still();
    proof.step("c");
    // All of it while the two others wait.
    proof.read("third", "c", PNG);
    proof.still();
    proof.step("c-read");
    copy(&[(TEXT, b"from another program")]);
    proof.written();
    let full = proof.still();
    proof.step("copied");

    second.orders.send(Order::Close).unwrap();
    second.heard(&second.end);
    // The server may say nothing of a closed window. Then Clept notices after its 30 s.
    let half = proof.seeds[1].types[0].1.len() as u64 / 2048;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(35) && proof.levels.lock().unwrap().last().unwrap().1 + half > full {
        wait(25);
    }
    log.say("dropped", "");
    proof.still();
    proof.step("closed");
    let got = std::fs::metadata(&second.file).unwrap().len() as usize;
    let start = proof.run.dir.join("start-of-b");
    std::fs::write(&start, &proof.seeds[1].types[0].1[..got]).unwrap();
    log.say("start-of", &format!("\"reader\": \"second\", \"clip\": \"b\", \"bytes\": {got}, \"sha\": \"{}\", \"want\": \"{}\"", sha256(&second.file), sha256(&start)));

    first.orders.send(Order::Finish).unwrap();
    first.ends();
    proof.still();
    proof.step("finished");

    for clip in ["part", "more"] {
        proof.pick_only(clip);
        proof.read(clip, clip, TEXT);
    }
    // Plain Enter keeps the formatting.
    proof.pick_only("rich");
    proof.targets("rich");
    proof.read("text", "rich", TEXT);
    proof.read("html", "rich", HTML);
}
