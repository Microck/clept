//! Clept's name on the user's bus, which only one can have, and the tray icon with its menu. The icon is
//! a StatusNotifierItem and the menu a dbusmenu: the desktop draws both, and asks for them over the bus.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

use rune_dbus::{
    CallContext, Connection, Decoder, DbusDecode, EncodedBody, Interface, MethodError, ObjectPath, PollSource, Signature, TryRecv, Value,
    VarDict, WakeSender, dbus_properties, poll_until, wake_channel,
};

use clept::preview::decoder;
use clept::settings::Hotkey;

use super::hotkey::held;
use super::{ID, has_started, owner_changes};

const PATH: &str = "/io/github/microck/clept";
const ITEM_PATH: &str = "/StatusNotifierItem";
const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const MENU: &str = "com.canonical.dbusmenu";
/// The desktop's list of icons.
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const REPLY: Duration = Duration::from_secs(5);

type Failure = Box<dyn std::error::Error>;

/// What the user wants from the tray, or from a second `clept`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    /// A second `clept` was started. Where the desktop has no hotkeys for programs, the user's own
    /// shortcut does that.
    Show,
    /// The icon was pressed.
    Open,
    Pause,
    SkipNext,
    ClearRecent,
    Clear,
    SignIn,
    Settings,
    Quit,
}

/// The menu in its order, with the number of each item. The letter after _ picks it from the keyboard.
const ITEMS: [(i32, Wish, &str); 8] = [
    (1, Wish::Open, "_Open"),
    (3, Wish::Pause, "_Pause"),
    (4, Wish::SkipNext, "_Ignore next copy"),
    (5, Wish::ClearRecent, "Clear _last 15 minutes..."),
    (6, Wish::Clear, "_Clear history..."),
    (8, Wish::SignIn, "_Start at sign-in"),
    (9, Wish::Settings, "S_ettings..."),
    (10, Wish::Quit, "_Quit"),
];
const SEPARATORS: [i32; 2] = [2, 7];
const ITEMS_MAX: i32 = 10;

/// What the tray's own part answers.
#[derive(Clone, Copy)]
pub struct Answers {
    /// Runs on the tray's thread, which must not wait for anything.
    pub wish: fn(Wish),
    /// Whether an item has a tick. None when it never has one.
    pub ticked: fn(Wish) -> Option<bool>,
    /// What opens the list, unless it is up to the user's own desktop settings.
    pub hotkey: fn() -> Option<Hotkey>,
}

pub struct Tray(WakeSender<()>);

impl Tray {
    /// Another tick or another hotkey: the desktop asks again.
    pub fn changed(&self) {
        self.0.send(()).ok();
    }
}

/// None when Clept already runs. That one was asked for its list.
pub fn start(answers: Answers) -> Result<Option<Tray>, Failure> {
    let bus = Connection::session_timeout(REPLY)?;
    // Before the name, so whoever finds the name finds them too.
    bus.serve_at(PATH, Clept(answers));
    bus.serve_at(ITEM_PATH, Icon(answers));
    bus.serve_at(MENU_PATH, Menu(answers));
    const DO_NOT_QUEUE: u32 = 4;
    const OWNER: u32 = 1;
    if bus.request_name(ID, DO_NOT_QUEUE, REPLY)? != OWNER {
        bus.call::<_, ()>(Some(ID), PATH, Some(ID), "Show", &(), REPLY)?;
        return Ok(None);
    }
    let owners = bus.subscribe(owner_changes(WATCHER), REPLY)?;
    let (change, changed) = wake_channel()?;
    std::thread::spawn(move || {
        register(&bus);
        loop {
            let mut sources = [PollSource::read(bus.as_fd()), PollSource::read(changed.as_fd())];
            // Without the bus there is no desktop left either.
            if poll_until(&mut sources, None).is_err() || sources[0].is_readable() && bus.pump_incoming().is_err() {
                eprintln!("clept: the connection to the session bus ended");
                std::process::exit(0);
            }
            changed.clear_wakeup();
            while let TryRecv::Item(()) = changed.try_recv() {
                bus.emit_signal(None, MENU_PATH, MENU, "LayoutUpdated", &(next_revision(), 0)).ok();
            }
            // A panel that starts, or starts again, knows no icons.
            while let Some(message) = bus.try_next_signal(owners) {
                if has_started(&message) {
                    register(&bus);
                }
            }
        }
    });
    Ok(Some(Tray(change)))
}

/// Not every desktop has a list of icons, and then there is none to be on.
fn register(bus: &Connection) {
    let name = bus.unique_name().unwrap_or_default();
    bus.call::<_, ()>(Some(WATCHER), WATCHER_PATH, Some(WATCHER), "RegisterStatusNotifierItem", &(name,), REPLY).ok();
}

/// Rune refuses a call while an argument of it is unread, and Clept has no use for some.
fn skip_rest(args: &mut Decoder) -> Result<(), MethodError> {
    while args.remaining() > 0 {
        args.read_u8()?;
    }
    Ok(())
}

/// The number of the menu's state. The desktop asks for the menu again only when it is a new one.
static REVISION: AtomicU32 = AtomicU32::new(1);

fn next_revision() -> u32 {
    REVISION.fetch_add(1, Relaxed) + 1
}

/// Clept itself.
struct Clept(Answers);

impl Interface for Clept {
    fn name(&self) -> &'static str {
        ID
    }

    fn call(&self, _: &CallContext, method: &str, _: &mut Decoder) -> Result<EncodedBody, MethodError> {
        (self.0.wish)(match method {
            "Show" => Wish::Show,
            // For desktops without a tray, from the menu of Clept's desktop file.
            "Settings" => Wish::Settings,
            "Quit" => Wish::Quit,
            _ => return Err(MethodError::unknown_method(method)),
        });
        Ok(EncodedBody::empty())
    }

    fn introspect_methods(&self, out: &mut String) {
        out.push_str("<method name=\"Show\"/><method name=\"Settings\"/><method name=\"Quit\"/>");
    }
}

/// Asks the running Clept for something, and answers whether there is one.
pub fn tell_running(method: &str) -> bool {
    let bus = Connection::session_timeout(REPLY);
    bus.is_ok_and(|bus| bus.call::<_, ()>(Some(ID), PATH, Some(ID), method, &(), REPLY).is_ok())
}

struct Icon(Answers);

impl Interface for Icon {
    fn name(&self) -> &'static str {
        ITEM
    }

    dbus_properties!(
        self,
        get: {
            "Category": "s" => Ok::<_, MethodError>("ApplicationStatus"),
            "Id": "s" => Ok::<_, MethodError>("clept"),
            "Title": "s" => Ok::<_, MethodError>("Clept"),
            "Status": "s" => Ok::<_, MethodError>("Active"),
            "WindowId": "i" => Ok::<_, MethodError>(0),
            "IconName": "s" => Ok::<_, MethodError>(""),
            "IconPixmap": "a(iiay)" => Ok::<_, MethodError>(pictures()),
            "ToolTip": "(sa(iiay)ss)" => Ok::<_, MethodError>(tooltip()),
            "ItemIsMenu": "b" => Ok::<_, MethodError>(false),
            "Menu": "o" => Ok::<_, MethodError>(ObjectPath::from_static(MENU_PATH)),
        }
    );

    fn call(&self, _: &CallContext, method: &str, args: &mut Decoder) -> Result<EncodedBody, MethodError> {
        skip_rest(args)?;
        match method {
            "Activate" => (self.0.wish)(Wish::Open),
            // The desktop shows the menu itself, and there is nothing to scroll.
            "SecondaryActivate" | "ContextMenu" | "Scroll" | "ProvideXdgActivationToken" => {}
            _ => return Err(MethodError::unknown_method(method)),
        }
        Ok(EncodedBody::empty())
    }

    fn introspect_methods(&self, out: &mut String) {
        for method in ["Activate", "SecondaryActivate", "ContextMenu"] {
            out.push_str(&format!(r#"<method name="{method}"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>"#));
        }
        out.push_str(r#"<method name="Scroll"><arg type="i" direction="in"/><arg type="s" direction="in"/></method>"#);
    }
}

/// Every size in assets/tray.ico, so the desktop has one that fits. The bus wants each pixel as alpha,
/// red, green, blue.
fn pictures() -> Value {
    static PICTURES: OnceLock<Value> = OnceLock::new();
    let made = PICTURES.get_or_init(|| {
        let file = include_bytes!("../../assets/tray.ico");
        let number = |at: usize| u32::from_le_bytes(*file[at..].first_chunk().expect("the file is whole")) as usize;
        // Each picture has 16 bytes at the start of the file, which end with its length and its place.
        let pictures = (0..file[4] as usize).map(|at| {
            let (length, place) = (number(6 + 16 * at + 8), number(6 + 16 * at + 12));
            let mut reader = decoder(&file[place..place + length]).expect("make-icons.py writes PNGs");
            let (width, height) = reader.info().size();
            let mut pixels = vec![0; reader.output_buffer_size().expect("it is small")];
            reader.next_frame(&mut pixels).expect("the picture is whole");
            pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.rotate_right(1));
            Value::Struct(vec![Value::from(width as i32), Value::from(height as i32), Value::Bytes(pixels)])
        });
        Value::Array(Signature::from_static("(iiay)"), pictures.collect())
    });
    made.clone()
}

/// The name of an icon, its pictures, the title and a text.
fn tooltip() -> Value {
    let no_pictures = Value::Array(Signature::from_static("(iiay)"), Vec::new());
    Value::Struct(vec![Value::from(""), no_pictures, Value::from("Clept"), Value::from("")])
}

struct Menu(Answers);

impl Menu {
    fn properties(&self, id: i32) -> VarDict {
        let mut all = VarDict::new();
        let mut add = |name: &str, value: Value| _ = all.insert(name.to_owned(), value);
        if id == 0 {
            add("children-display", Value::from("submenu"));
        } else if SEPARATORS.contains(&id) {
            add("type", Value::from("separator"));
        } else if let Some((_, wish, label)) = ITEMS.iter().find(|item| item.0 == id) {
            add("label", Value::from(*label));
            if *wish == Wish::Open
                && let Some(hotkey) = (self.0.hotkey)()
            {
                add("shortcut", shortcut(hotkey));
            }
            if let Some(ticked) = (self.0.ticked)(*wish) {
                add("toggle-type", Value::from("checkmark"));
                add("toggle-state", Value::from(ticked as i32));
            }
        }
        all
    }

    /// An item with its properties, and with those in it when `depth` is not 0.
    fn layout(&self, id: i32, depth: i32) -> (i32, VarDict, Vec<Value>) {
        let children = if id == 0 && depth != 0 { 1..ITEMS_MAX + 1 } else { 0..0 };
        let children = children.map(|child| {
            let nothing = Value::Array(Signature::from_static("v"), Vec::new());
            Value::Struct(vec![Value::from(child), Value::from(self.properties(child)), nothing])
        });
        (id, self.properties(id), children.collect())
    }

    fn event(&self, id: i32, event: &str) {
        if event == "clicked"
            && let Some((_, wish, _)) = ITEMS.iter().find(|item| item.0 == id)
        {
            (self.0.wish)(*wish);
        }
    }
}

/// As a list of lists, of which each is one press. The desktop writes it in its own way.
fn shortcut(hotkey: Hotkey) -> Value {
    let held = held(hotkey, ["Control", "Alt", "Shift", "Super"]).into_iter().map(Value::from);
    let names = held.chain([Value::from(hotkey.key.to_string())]);
    let press = Value::Array(Signature::from_static("s"), names.collect());
    Value::Array(Signature::from_static("as"), vec![press])
}

impl Interface for Menu {
    fn name(&self) -> &'static str {
        MENU
    }

    dbus_properties!(
        self,
        get: {
            "Version": "u" => Ok::<_, MethodError>(3u32),
            "TextDirection": "s" => Ok::<_, MethodError>("ltr"),
            "Status": "s" => Ok::<_, MethodError>("normal"),
            "IconThemePath": "as" => Ok::<_, MethodError>(Vec::<String>::new()),
        }
    );

    fn call(&self, _: &CallContext, method: &str, args: &mut Decoder) -> Result<EncodedBody, MethodError> {
        let reply = match method {
            "GetLayout" => {
                let (id, depth) = (i32::decode(args)?, i32::decode(args)?);
                EncodedBody::encode(&(REVISION.load(Relaxed), self.layout(id, depth)))?
            }
            "GetGroupProperties" => {
                let ids = Vec::<i32>::decode(args)?;
                // None means all.
                let ids = if ids.is_empty() { (0..=ITEMS_MAX).collect() } else { ids };
                EncodedBody::encode(&(ids.into_iter().map(|id| (id, self.properties(id))).collect::<Vec<_>>(),))?
            }
            "GetProperty" => {
                let (id, name) = (i32::decode(args)?, String::decode(args)?);
                let value = self.properties(id).remove(&name).ok_or_else(|| MethodError::invalid_args("no such property"))?;
                EncodedBody::encode(&(value,))?
            }
            "Event" => {
                self.event(i32::decode(args)?, &String::decode(args)?);
                EncodedBody::empty()
            }
            "EventGroup" => {
                Vec::<(i32, String, Value, u32)>::decode(args)?.iter().for_each(|(id, event, ..)| self.event(*id, event));
                EncodedBody::encode(&(Vec::<i32>::new(),))?
            }
            // changed() has told the desktop already.
            "AboutToShow" => EncodedBody::encode(&(false,))?,
            "AboutToShowGroup" => EncodedBody::encode(&(Vec::<i32>::new(), Vec::<i32>::new()))?,
            _ => return Err(MethodError::unknown_method(method)),
        };
        skip_rest(args)?;
        Ok(reply)
    }

    fn introspect_methods(&self, out: &mut String) {
        out.push_str(
            r#"<method name="GetLayout"><arg type="i" direction="in"/><arg type="i" direction="in"/><arg type="as" direction="in"/><arg type="u" direction="out"/><arg type="(ia{sv}av)" direction="out"/></method>
<method name="GetGroupProperties"><arg type="ai" direction="in"/><arg type="as" direction="in"/><arg type="a(ia{sv})" direction="out"/></method>
<method name="GetProperty"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
<method name="Event"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/><arg type="u" direction="in"/></method>
<method name="EventGroup"><arg type="a(isvu)" direction="in"/><arg type="ai" direction="out"/></method>
<method name="AboutToShow"><arg type="i" direction="in"/><arg type="b" direction="out"/></method>
<method name="AboutToShowGroup"><arg type="ai" direction="in"/><arg type="ai" direction="out"/><arg type="ai" direction="out"/></method>
<signal name="LayoutUpdated"><arg type="u"/><arg type="i"/></signal>
"#,
        );
    }
}
