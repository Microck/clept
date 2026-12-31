// What only GNOME Shell itself can do for Clept: hear the hotkey, open the list where the user types,
// press the keys that paste, and say which program is in front. It changes no settings. All of it ends
// when Clept does, or this extension.

import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Mtk from 'gi://Mtk';
import Shell from 'gi://Shell';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {getIBusManager} from 'resource:///org/gnome/shell/misc/ibusManager.js';

const CLEPT = 'io.github.microck.clept';
const NAME = `${CLEPT}.Shell`;
const PATH = '/io/github/microck/clept/Shell';
/** What the list's window is called (window/src/main.rs). */
const LIST = `${CLEPT}.list`;

/** Between the text and the list, and above it when it does not open where the user types. */
const GAP = 4;
const MARGIN = 160;

const INTERFACE = `<node><interface name="${NAME}">
  <method name="SetHotkey"><arg name="keys" type="s" direction="in"/><arg name="taken" type="b" direction="out"/></method>
  <method name="Place"><arg name="atCursor" type="b" direction="in"/></method>
  <method name="Paste"><arg name="terminal" type="b" direction="in"/><arg name="pasted" type="b" direction="out"/></method>
  <method name="GetWindows"><arg name="front" type="s" direction="out"/><arg name="open" type="as" direction="out"/></method>
  <signal name="Pressed"/>
  <signal name="Windows"><arg name="front" type="s"/><arg name="open" type="as"/></signal>
</interface></node>`;

const KEYBINDINGS = 'org.gnome.shell.keybindings';
/** GNOME's list of messages, which has Super+V and Super+M. */
const MESSAGES = 'toggle-message-tray';
const MODES = Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW | Shell.ActionMode.POPUP;

/** Evdev's numbers, the same on every keyboard. */
const KEY_LEFTCTRL = 29;
const KEY_LEFTSHIFT = 42;
const KEY_V = 47;

export default class CleptExtension extends Extension {
    enable() {
        /** The last text cursor of each window. Forgotten with the window. */
        this._cursors = new WeakMap();
        /** Where the list opens next. */
        this._place = null;
        /** Keys taken with grab_accelerator, and what each does. */
        this._grabs = new Map();
        this._shown = new Map();
        this._messagesFreed = false;

        // GNOME tells its own input method where the text cursor is, and programs that talk to IBus
        // themselves tell that. The second is in the program's own pixels.
        this._connect(Main.inputMethod, 'cursor-location-changed', (_from, rect) =>
            this._cursorMoved(rect.get_x(), rect.get_y(), rect.get_width(), rect.get_height()));
        this._connect(getIBusManager(), 'set-cursor-location', (_from, rect) => {
            const window = global.display.focus_window;
            const {x, y, width, height} = window?.protocol_to_stage_rect?.(new Mtk.Rectangle(rect)) ?? rect;
            this._cursorMoved(x, y, width, height);
        });
        this._connect(global.display, 'window-created', (_display, window) => this._windowCreated(window));
        this._connect(global.display, 'notify::focus-window', () => this._tellWindows());
        this._connect(global.display, 'accelerator-activated', (_display, action) => this._grabs.get(action)?.());

        this._object = Gio.DBusExportedObject.wrapJSObject(INTERFACE, this);
        this._object.export(Gio.DBus.session, PATH);
        this._name = Gio.bus_own_name_on_connection(Gio.DBus.session, NAME, Gio.BusNameOwnerFlags.NONE, null, null);
        // Also when it crashes, the keys go back to what they were.
        this._watch = Gio.bus_watch_name(Gio.BusType.SESSION, CLEPT, Gio.BusNameWatcherFlags.NONE, null, () => this._letGo());
    }

    // While the screen is locked, GNOME turns extensions off. Clept asks for its hotkey again when the
    // name is back.
    disable() {
        this._letGo();
        Gio.bus_unwatch_name(this._watch);
        Gio.bus_unown_name(this._name);
        this._object.unexport();
        this._connections.forEach(([object, id]) => object.disconnect(id));
        this._connections = null;
        for (const [window, id] of this._shown ?? [])
            window.disconnect(id);
        this._shown = null;
        this._keyboard = null;
        this._object = null;
        this._cursors = null;
        this._place = null;
        this._grabs = null;
    }

    _connect(object, signal, handler) {
        this._connections ??= [];
        this._connections.push([object, object.connect(signal, handler)]);
    }

    // ---- the hotkey -------------------------------------------------------------------

    SetHotkey(keys) {
        this._letGo();
        if (!keys)
            return true;
        const messages = new Gio.Settings({schema_id: KEYBINDINGS}).get_strv(MESSAGES);
        const same = other => this._parse(other) === this._parse(keys);
        if (messages.some(same)) {
            // Only in memory. Its other keys are taken one by one, as GNOME can only let go of all.
            Main.wm.removeKeybinding(MESSAGES);
            this._messagesFreed = true;
            messages.filter(other => !same(other)).forEach(other => this._grab(other, () => Main.panel.toggleCalendar()));
        }
        const taken = this._grab(keys, () => this._object.emit_signal('Pressed', null));
        if (!taken)
            this._letGo();
        return taken;
    }

    /** The keys in one way of writing, as "<Super><Shift>v" and "<shift><super>V" are the same. */
    _parse(keys) {
        const lower = keys.toLowerCase().replaceAll('<primary>', '<control>').replaceAll('<ctrl>', '<control>');
        const mods = [...lower.matchAll(/<[^>]+>/g)].map(match => match[0]).sort();
        const key = lower.replace(/<[^>]+>/g, '');
        return mods.join('') + key;
    }

    _grab(keys, does) {
        const action = global.display.grab_accelerator(keys, Meta.KeyBindingFlags.IGNORE_AUTOREPEAT);
        if (action === Meta.KeyBindingAction.NONE)
            return false;
        Main.wm.allowKeybinding(Meta.external_binding_name_for_action(action), MODES);
        this._grabs.set(action, does);
        return true;
    }

    _letGo() {
        for (const action of this._grabs.keys()) {
            Main.wm.allowKeybinding(Meta.external_binding_name_for_action(action), Shell.ActionMode.NONE);
            global.display.ungrab_accelerator(action);
        }
        this._grabs.clear();
        if (this._messagesFreed) {
            // As js/ui/windowManager.js in GNOME Shell does it.
            Main.wm.addKeybinding(MESSAGES, new Gio.Settings({schema_id: KEYBINDINGS}), Meta.KeyBindingFlags.IGNORE_AUTOREPEAT, MODES,
                () => Main.panel.toggleCalendar());
            this._messagesFreed = false;
        }
    }

    // ---- the list ---------------------------------------------------------------------

    _cursorMoved(x, y, width, height) {
        const window = global.display.focus_window;
        // Programs without a text cursor say that it is nowhere and has no size.
        if (window && window.get_wm_class() !== LIST && (x || y || width || height))
            this._cursors.set(window, {x, y, height});
    }

    Place(atCursor) {
        const window = global.display.focus_window;
        const cursor = atCursor && window ? this._cursors.get(window) : null;
        const [x, y] = global.get_pointer();
        this._place = {...cursor ?? {x, y, height: 0}, atCursor};
        // The list's window stays when it is hidden, so it may not be a new one.
        const list = global.get_window_actors().map(actor => actor.meta_window).find(each => each.get_wm_class() === LIST);
        if (list)
            this._placeList(list);
    }

    _windowCreated(window) {
        // It has neither a name nor a size before it is shown.
        const shown = window.connect('shown', () => {
            window.disconnect(shown);
            this._shown?.delete(window);
            if (window.get_wm_class() === LIST)
                this._placeList(window);
        });
        this._shown.set(window, shown);
        this._tellWindows();
    }

    /** Under the cursor, or over it where there is no room, and always on the screen: as place() in window/src/main.rs. */
    _placeList(window) {
        if (!this._place)
            return;
        const {x, y, height, atCursor} = this._place;
        const monitor = global.display.get_monitor_index_for_rect(new Mtk.Rectangle({x: Math.round(x), y: Math.round(y), width: 1, height: 1}));
        const area = window.get_work_area_for_monitor(Math.max(monitor, 0));
        const size = window.get_frame_rect();
        const [right, bottom] = [area.x + area.width - size.width, area.y + area.height - size.height];
        const [below, above] = [y + height + GAP, y - GAP - size.height];
        const [outBelow, outAbove] = [below - bottom, area.y - above];
        const under = outBelow <= 0 || outBelow <= outAbove ? below : above;
        const left = Math.max(area.x, Math.min(atCursor ? x : (area.x + right) / 2, right));
        const top = Math.max(area.y, Math.min(atCursor ? under : area.y + MARGIN, bottom));
        window.move_frame(true, Math.round(left), Math.round(top));
        window.make_above();
        window.stick();
        window.activate(global.get_current_time());
    }

    // ---- other programs ---------------------------------------------------------------

    Paste(terminal) {
        const window = global.display.focus_window;
        if (!window || window.get_wm_class() === LIST)
            return false;
        // GNOME 46 has no context on its stage, and GNOME 51 has no default backend any more.
        const {context} = global.stage;
        this._keyboard ??= (context ? context.get_backend() : Clutter.get_default_backend())
            .get_default_seat().create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);
        const held = terminal ? [KEY_LEFTCTRL, KEY_LEFTSHIFT] : [KEY_LEFTCTRL];
        const press = (key, state) => this._keyboard.notify_key(GLib.get_monotonic_time(), key, state);
        [...held, KEY_V].forEach(key => press(key, Clutter.KeyState.PRESSED));
        [KEY_V, ...held.reverse()].forEach(key => press(key, Clutter.KeyState.RELEASED));
        return true;
    }

    /** The name of the desktop file, which is how Clept knows programs everywhere. */
    _program(window) {
        const id = Shell.WindowTracker.get_default().get_window_app(window)?.get_id();
        return id?.replace(/\.desktop$/, '') ?? window.get_wm_class() ?? '';
    }

    GetWindows() {
        const front = global.display.focus_window;
        const open = global.get_window_actors().map(actor => actor.meta_window).filter(window => !window.is_skip_taskbar());
        return [front ? this._program(front) : '', [...new Set(open.map(window => this._program(window)))].filter(name => name)];
    }

    _tellWindows() {
        this._object.emit_signal('Windows', new GLib.Variant('(sas)', this.GetWindows()));
    }
}
