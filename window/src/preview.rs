//! On-demand full item preview modal overlay for the Rune list window.

use clept::inspect::{self, InspectedContent, PreviewBody};
use clept::preview::Preview;
use rune::tok::TextStyle;
use rune::{Color, El, Key, KeyEvent, Pixels, ScrollSpec, Tx, col, el, row, text};
use rune_kit_core::ScrollBar;

use super::{Colours, History, KEY, KEYS, NUMBERS, PANEL, SMALL, picks, scroll_bar};

pub(crate) const BODY_KEY: &str = "preview-body";

pub(crate) type PreviewOverlay = inspect::PreviewOverlay<(Pixels, (u32, u32))>;

pub(crate) fn apply(overlay: &mut PreviewOverlay, content: InspectedContent) {
    overlay.apply(content, |Preview { size, rgba }| Some((Pixels::from_rgba(size.0, size.1, rgba), size)));
}

fn preview_key(s: &mut History, press: &KeyEvent, tx: &mut Tx) -> bool {
    if !s.open {
        return true;
    }
    let plain_mods = !press.mods.ctrl && !press.mods.alt && !press.mods.logo;
    match &press.key {
        Key::Escape => s.close_over(),
        Key::Function(3) if plain_mods => {
            if !tx.key_repeat() {
                s.close_over();
            }
        }
        Key::Text(space) if space == " " && plain_mods => {
            if !tx.key_repeat() {
                s.close_over();
            }
        }
        Key::Enter if plain_mods => {
            if !tx.key_repeat() {
                s.pick_previewed(press.mods.shift);
            }
        }
        Key::Down => s.step_preview(1, tx),
        Key::Up => s.step_preview(-1, tx),
        Key::PageDown => tx.scroll_page(BODY_KEY, 1),
        Key::PageUp => tx.scroll_page(BODY_KEY, -1),
        _ => {}
    }
    true
}

pub(crate) fn panel(s: &History, overlay: &PreviewOverlay, colours: &Colours, scale: f32) -> El {
    let (card_w, card_h) = inspect::overlay_size(s.size.get());
    let title = overlay.title();
    let meta = overlay.meta();

    let header = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(12.0)
        .center_y()
        .child(text(title).font(TextStyle::new(14.0, 600.0).lh(20.0)).color(colours.text).grow(1.0))
        .children((!meta.is_empty()).then(|| text(meta).font(NUMBERS).color(colours.subtle)));

    let body = match &overlay.body {
        PreviewBody::Loading => col()
            .key("preview-loading")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .center()
            .child(text("Loading…").font(PANEL).color(colours.quiet)),
        PreviewBody::Missing => col()
            .key("preview-missing")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .center()
            .px(16.0)
            .child(text("This item is no longer in the history.").font(PANEL).color(colours.quiet).wrap()),
        PreviewBody::Text { content, truncation_note, .. } => {
            let mut inner = col().w_full().px(16.0).py(12.0).gap(10.0).child(
                text(content.as_str()).font(PANEL).color(colours.text).w_full().wrap_anywhere(),
            );
            if let Some(note) = truncation_note {
                inner = inner.child(text(note.as_str()).font(SMALL).color(colours.quiet).w_full().wrap());
            }
            col()
                .key(BODY_KEY)
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .scroll(ScrollSpec { stick_bottom: false })
                .scroll_bar_styled(scroll_bar(colours))
                .child(inner)
        }
        PreviewBody::Image { image: Some((pixels, size)), .. } => {
            let room = ((card_w - 32.0).max(64.0), (card_h - 96.0).max(64.0));
            let (draw_w, draw_h) = inspect::fit_within(*size, scale, room);
            col()
                .key("preview-image")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .center()
                .px(16.0)
                .py(12.0)
                .child(el().size(draw_w, draw_h).pixels(pixels))
        }
        PreviewBody::Image { image: None, .. } => col()
            .key("preview-unavailable")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .center()
            .px(16.0)
            .child(text("Preview unavailable").font(PANEL).color(colours.quiet)),
    };

    let left_hint = (!overlay.is_missing()).then(|| format!("{}  {}", picks(s).0, KEY.pick));
    let footer = row()
        .w_full()
        .h(32.0)
        .px(16.0)
        .gap(12.0)
        .center_y()
        .child(row().grow(1.0).children(left_hint.map(|hint| text(hint).font(KEYS).color(colours.quiet))))
        .child(text("Close  Esc / Space / F3").font(KEYS).color(colours.quiet));

    col()
        .key("preview-panel")
        .role("dialog")
        .label(title)
        .modal(true, History::close_over)
        .focusable(true)
        .autofocus()
        .on_key_preview(preview_key)
        .size(card_w, card_h)
        .radius(12.0)
        .fill(colours.ground)
        .border(1.0, colours.edge)
        .shadow(12.0, 36.0, Color::BLACK.alpha(0.4))
        .child(header)
        .child(el().h(1.0).w_full().fill(colours.line))
        .child(body)
        .child(el().h(1.0).w_full().fill(colours.line))
        .child(footer)
}
