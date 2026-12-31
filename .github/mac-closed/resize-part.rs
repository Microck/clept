
// ---- a drag, then Return ------------------------------------------------------------
// Follows the unchanged probe in a file of its own, as addendum-resize.md says. It only looks: grade.py judges the one
// line that it prints.

/// Lets go of the mouse button, also when the test fails meanwhile.
struct Dragged(CGPoint);

impl Dragged {
    fn post(kind: CGEventType, at: CGPoint) {
        let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState);
        let event = CGEvent::new_mouse_event(source.as_deref(), kind, at, CGMouseButton::Left);
        CGEvent::post(CGEventTapLocation::HIDEventTap, event.as_deref());
    }
}

impl Drop for Dragged {
    fn drop(&mut self) {
        Dragged::post(CGEventType::LeftMouseUp, self.0);
    }
}

/// Whether it became true in this time. Unlike until(), no panic.
fn soon(ms: u64, mut ready: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while !ready() {
        if start.elapsed() > Duration::from_millis(ms) {
            return false;
        }
        wait(5);
    }
    true
}

#[test]
#[ignore = "takes over the clipboard, the keyboard and the mouse, see the top of this file"]
fn a_drag_and_then_return_pastes() {
    let run = Running::start(Some(Settings { at_cursor: false, ..Settings::default() }));
    run.copy_text("two");
    until_on_top(&run, "two");
    run.copy_text("one");
    until_on_top(&run, "one");
    let field = Field::new(&run);
    let saved_before = run.settings().size;
    let before = hotkey();
    // Looked up before the drag, as pgrep is slow.
    let picker = window_process().unwrap();
    let list = || windows().into_iter().find(|window| is_panel(window, picker)).map(|window| window.place);
    let size = |place: Option<CGRect>| place.map_or((0.0, 0.0), |place| (place.size.width, place.size.height));

    // Within the outermost 4 points of the right edge, and away from both corners.
    let from = CGPoint::new(before.origin.x + before.size.width - 2.0, before.origin.y + before.size.height / 2.0);
    Dragged::post(CGEventType::MouseMoved, from);
    wait(200);
    let mut button = Dragged(from);
    Dragged::post(CGEventType::LeftMouseDown, from);
    wait(50);
    for _ in 0..16 {
        button.0.x -= 5.0;
        Dragged::post(CGEventType::LeftMouseDragged, button.0);
        wait(15);
    }
    // What the window server says, not Clept.
    soon(1000, || size(list()).0 <= before.size.width - 40.0);
    wait(200);
    let during = size(list());
    drop(button);
    let released = Instant::now();
    let after = size(list());
    let gap = released.elapsed().as_millis();
    key_event(RETURN, true, NONE);
    key_event(RETURN, false, NONE);

    let closed = soon(5000, || list().is_none());
    let pasted = soon(5000, || field.text().is_some_and(|text| !text.is_empty()));
    let saved = soon(2000, || run.settings().size != saved_before);
    wait(500);
    let session = CGEventSourceStateID::CombinedSessionState;
    let held: Vec<_> = [(55, "Cmd"), (V, "V"), (RETURN, "Return")].into_iter()
        .filter(|&(key, _)| CGEventSource::key_state(session, key)).map(|(_, name)| name)
        .chain(CGEventSource::button_state(session, CGMouseButton::Left).then_some("button"))
        .chain(CGEventSource::flags_state(session).contains(CMD).then_some("Cmd flag")).collect();
    let pair = |(width, height): (f64, f64)| format!("[{width}, {height}]");
    let kept = |(width, height): (u16, u16)| format!("[{width}, {height}]");
    let clipboard = run.read(TEXT).map(|text| String::from_utf8_lossy(&text).into_owned());
    // {:?} of these made-up texts is also JSON.
    println!(
        "\nRESIZE {{\"before\": {}, \"during\": {}, \"after\": {}, \"gap_ms\": {gap}, \"closed\": {closed}, \"pasted\": {pasted}, \
         \"saved\": {saved}, \"saved_before\": {}, \"saved_after\": {}, \"field\": {:?}, \"clipboard\": {:?}, \"held\": {held:?}}}",
        pair(size(Some(before))), pair(during), pair(after), kept(saved_before), kept(run.settings().size),
        field.text().unwrap_or_else(|| "?".into()), clipboard.unwrap_or_else(|| "?".into()),
    );
}
