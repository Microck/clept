// The throwaway X11 desktop. GTK owns the test field and the clipboard. XTest
// sends input to the X server, where the tools registered their shortcuts.
#include <gtk/gtk.h>
#include <gdk/gdkx.h>
#include <X11/extensions/XTest.h>
#include <X11/extensions/XRes.h>
#include <stdbool.h>
#include <unistd.h>

static Display *display;
static Window root;
static GtkWidget *cover, *field, *list, *rows;
static GtkClipboard *clipboard;
static int width, height;

void pump(void) {
    while (gtk_events_pending()) gtk_main_iteration();
}

void panel(bool visible, bool ink) {
    gtk_widget_set_visible(rows, ink);
    gtk_widget_set_visible(list, visible);
    pump();
    gdk_display_flush(gdk_display_get_default());
}

static gboolean control(GtkWidget *widget, GdkEventKey *event, gpointer unused) {
    if (event->keyval == GDK_KEY_Escape && gtk_widget_get_visible(list)) {
        panel(false, false);
        return TRUE;
    }
    if (event->keyval == GDK_KEY_K && (event->state & GDK_CONTROL_MASK)) {
        panel(true, true);
        return TRUE;
    }
    return FALSE;
}

void front(void) {
    gtk_window_present(GTK_WINDOW(cover));
    gtk_entry_set_text(GTK_ENTRY(field), "");
    gtk_widget_grab_focus(field);
    XWarpPointer(display, None, root, 0, 0, 0, 0, width / 2, 200);
    XFlush(display);
}

bool setup(size_t *w, size_t *h, bool show) {
    if (!getuid() || !gtk_init_check(NULL, NULL)) return false;
    display = GDK_DISPLAY_XDISPLAY(gdk_display_get_default());
    root = DefaultRootWindow(display);
    *w = width = DisplayWidth(display, DefaultScreen(display));
    *h = height = DisplayHeight(display, DefaultScreen(display));
    clipboard = gtk_clipboard_get(GDK_SELECTION_CLIPBOARD);
    if (!show) return true;
    GtkCssProvider *style = gtk_css_provider_new();
    gtk_css_provider_load_from_data(style, "#cover { background: #808080; } #list { background: white; }"
        "label { font: 16px sans-serif; color: black; }", -1, NULL);
    gtk_style_context_add_provider_for_screen(gdk_screen_get_default(), GTK_STYLE_PROVIDER(style),
                                               GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
    cover = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_widget_set_name(cover, "cover");
    gtk_window_set_decorated(GTK_WINDOW(cover), FALSE);
    gtk_window_set_default_size(GTK_WINDOW(cover), width, height - 1);
    gtk_window_move(GTK_WINDOW(cover), 0, 0);
    GtkWidget *layout = gtk_fixed_new();
    gtk_container_add(GTK_CONTAINER(cover), layout);
    field = gtk_entry_new();
    gtk_widget_set_size_request(field, 600, 28);
    gtk_fixed_put(GTK_FIXED(layout), field, 300, 250);
    g_signal_connect(cover, "key-press-event", G_CALLBACK(control), NULL);
    gtk_widget_show_all(cover);
    list = gtk_window_new(GTK_WINDOW_POPUP);
    gtk_widget_set_name(list, "list");
    gtk_window_set_default_size(GTK_WINDOW(list), 560, 420);
    gtk_window_move(GTK_WINDOW(list), 300, 290);
    rows = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    for (int i = 0; i < 12; ++i) {
        GtkWidget *line = gtk_label_new("Some text on the clipboard, ready to read and paste.");
        gtk_box_pack_start(GTK_BOX(rows), line, TRUE, TRUE, 0);
    }
    gtk_container_add(GTK_CONTAINER(list), rows);
    gtk_widget_show_all(rows);
    gtk_widget_realize(list);
    return true;
}

bool capture(unsigned char *gray) {
    XImage *image = XGetImage(display, root, 0, 0, width, height, AllPlanes, ZPixmap);
    if (!image) return false;
    bool valid = image->bits_per_pixel == 32 && image->red_mask == 0xff0000 && image->byte_order == LSBFirst;
    if (valid) {
        for (int y = 0; y < height; ++y) {
            unsigned char *p = (unsigned char *)image->data + y * image->bytes_per_line;
            for (int x = 0; x < width; ++x, p += 4) *gray++ = p[1];
        }
    }
    XDestroyImage(image);
    return valid;
}

// Follow Openbox's frame down to the actual client's window. XRes gives
// the PID of the X connection even if the client omitted _NET_WM_PID.
int owner(size_t x, size_t y) {
    Window at = root, child;
    int a, b;
    while (XTranslateCoordinates(display, root, at, x, y, &a, &b, &child) && child != None) at = child;
    XResClientIdSpec spec = { at, XRES_CLIENT_ID_PID_MASK };
    long count = 0;
    XResClientIdValue *values = NULL;
    int pid = -1;
    XResQueryClientIds(display, 1, &spec, &count, &values);
    for (long i = 0; i < count; ++i) {
        if (values[i].spec.mask & XRES_CLIENT_ID_PID_MASK) pid = XResGetClientPid(&values[i]);
    }
    XResClientIdsDestroy(count, values);
    return pid;
}

static bool edge(KeySym sym, bool down) {
    KeyCode code = XKeysymToKeycode(display, sym);
    return code && XTestFakeKeyEvent(display, code, down, CurrentTime);
}

bool key(const char *name, unsigned mods, bool down) {
    KeySym sym = XStringToKeysym(name);
    if (!strcmp(name, "enter")) sym = XK_Return;
    if (!strcmp(name, "escape")) sym = XK_Escape;
    if (!strcmp(name, "backspace")) sym = XK_BackSpace;
    if (!strcmp(name, "f10")) sym = XK_F10;
    const KeySym held[] = { XK_Control_L, XK_Shift_L, XK_Alt_L, XK_Super_L };
    if (!down && !edge(sym, false)) return false;
    for (int i = 0; i < 4; ++i) {
        int at = down ? i : 3 - i;
        if ((mods & (1u << at)) && !edge(held[at], down)) return false;
    }
    if (down && !edge(sym, true)) return false;
    XFlush(display);
    return true;
}

bool click(int x, int y, bool down) {
    if (down && !XTestFakeMotionEvent(display, DefaultScreen(display), x, y, CurrentTime)) return false;
    if (!XTestFakeButtonEvent(display, 1, down, CurrentTime)) return false;
    XFlush(display);
    return true;
}

bool copy_text(const char *text) {
    gtk_clipboard_set_text(clipboard, text, -1);
    return XGetSelectionOwner(display, XInternAtom(display, "CLIPBOARD", False)) != None;
}

bool copy_picture(const unsigned char *pixels) {
    GdkPixbuf *image = gdk_pixbuf_new(GDK_COLORSPACE_RGB, TRUE, 8, 640, 360);
    memcpy(gdk_pixbuf_get_pixels(image), pixels, 640 * 360 * 4);
    gtk_clipboard_set_image(clipboard, image);
    g_object_unref(image);
    return XGetSelectionOwner(display, XInternAtom(display, "CLIPBOARD", False)) != None;
}

bool holds(const char *text) {
    char *value = gtk_clipboard_wait_for_text(clipboard);
    bool same = value && !strcmp(value, text);
    g_free(value);
    return same;
}
