//! Real mouse input through CoreGraphics. `click at` of System Events only
//! presses accessibility elements, which browsers and web views often ignore.

use crate::{NodeError, Result};
use std::{ffi::c_void, sync::Mutex, time::Duration};

/// Lets programs notice each event before the next one.
const PAUSE: Duration = Duration::from_millis(20);

const LEFT_DOWN: u32 = 1; // kCGEventLeftMouseDown
const LEFT_UP: u32 = 2; // kCGEventLeftMouseUp
const RIGHT_DOWN: u32 = 3; // kCGEventRightMouseDown
const RIGHT_UP: u32 = 4; // kCGEventRightMouseUp
const MOVED: u32 = 5; // kCGEventMouseMoved
const CLICK_STATE: u32 = 1; // kCGMouseEventClickState
const HID_EVENT_TAP: u32 = 0; // kCGHIDEventTap
const UNIT_LINE: u32 = 1; // kCGScrollEventUnitLine

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
struct Point {
    x: f64,
    y: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventCreateMouseEvent(
        source: *const c_void,
        kind: u32,
        at: Point,
        button: u32,
    ) -> *mut c_void;
    // Variadic arguments are passed differently on Apple silicon.
    fn CGEventCreateScrollWheelEvent(
        source: *const c_void,
        units: u32,
        wheels: u32,
        wheel1: i32,
        ...
    ) -> *mut c_void;
    fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
    fn CGEventSetLocation(event: *mut c_void, at: Point);
    fn CGEventPost(tap: u32, event: *mut c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(object: *const c_void);
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
}

#[derive(Clone, Copy)]
pub(super) enum Button {
    Left = 0,
    Right = 1,
}

/// Releases the event when it is dropped.
struct Event(*mut c_void);

impl Drop for Event {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) };
    }
}

impl Event {
    fn new(event: *mut c_void) -> Result<Self> {
        if event.is_null() {
            return Err(not_allowed());
        }
        Ok(Self(event))
    }

    fn mouse(kind: u32, at: Point, button: Button) -> Result<Self> {
        Self::new(unsafe { CGEventCreateMouseEvent(std::ptr::null(), kind, at, button as u32) })
    }
}

fn not_allowed() -> NodeError {
    NodeError::PermissionDenied(
        "Accessibility permission is required (System Settings > Privacy & Security)".into(),
    )
}

fn point(x: i32, y: i32) -> Point {
    Point { x: x.into(), y: y.into() }
}

fn click_events(at: Point, button: Button, times: i64) -> Result<Vec<Event>> {
    let (down, up) = match button {
        Button::Left => (LEFT_DOWN, LEFT_UP),
        Button::Right => (RIGHT_DOWN, RIGHT_UP),
    };
    let mut events = vec![Event::mouse(MOVED, at, Button::Left)?];
    for state in 1..=times {
        for kind in [down, up] {
            let event = Event::mouse(kind, at, button)?;
            unsafe { CGEventSetIntegerValueField(event.0, CLICK_STATE, state) };
            events.push(event);
        }
    }
    Ok(events)
}

fn scroll_events(at: Point, delta_x: i32, delta_y: i32) -> Result<Vec<Event>> {
    // Here a positive horizontal wheel is left.
    let left = delta_x.saturating_neg();
    let wheel = Event::new(unsafe {
        CGEventCreateScrollWheelEvent(std::ptr::null(), UNIT_LINE, 2, delta_y, left)
    })?;
    // It would otherwise be where the pointer is now, before the move.
    unsafe { CGEventSetLocation(wheel.0, at) };
    Ok(vec![Event::mouse(MOVED, at, Button::Left)?, wheel])
}

/// Posts the events one after another, on a thread that may block and that goes
/// on when the client goes away, so no button stays down.
async fn post(
    check: super::InputCheck,
    events: impl FnOnce() -> Result<Vec<Event>> + Send + 'static,
) -> Result<()> {
    static MOUSE: Mutex<()> = Mutex::new(());
    let task = tokio::task::spawn_blocking(move || {
        let _one = MOUSE.lock().unwrap_or_else(|e| e.into_inner());
        if unsafe { AXIsProcessTrusted() } == 0 {
            return Err(not_allowed());
        }
        // All exist before the first is posted.
        for (index, event) in events()?.into_iter().enumerate() {
            // Index zero moves the pointer. Even positive indices release a held button.
            if index == 0 || index % 2 == 1 {
                super::super::ensure_input(&check)?;
            }
            unsafe { CGEventPost(HID_EVENT_TAP, event.0) };
            std::thread::sleep(PAUSE);
        }
        Ok(())
    });
    task.await.map_err(|e| NodeError::ComputerUse(format!("mouse input failed: {e}")))?
}

pub(super) async fn click(
    x: i32,
    y: i32,
    button: Button,
    times: i64,
    check: super::InputCheck,
) -> Result<()> {
    post(check, move || click_events(point(x, y), button, times)).await
}

/// Positive deltas are up and right.
pub(super) async fn scroll(
    x: i32,
    y: i32,
    delta_x: i32,
    delta_y: i32,
    check: super::InputCheck,
) -> Result<()> {
    post(check, move || scroll_events(point(x, y), delta_x, delta_y)).await
}

/// Only creates events; none is posted to the real desktop.
#[cfg(test)]
mod tests {
    use super::*;

    extern "C" {
        fn CGEventGetType(event: *mut c_void) -> u32;
        fn CGEventGetLocation(event: *mut c_void) -> Point;
        fn CGEventGetIntegerValueField(event: *mut c_void, field: u32) -> i64;
    }

    const SCROLL_WHEEL: u32 = 22; // kCGEventScrollWheel
    const DELTA_AXIS_1: u32 = 11; // kCGScrollWheelEventDeltaAxis1
    const DELTA_AXIS_2: u32 = 12; // kCGScrollWheelEventDeltaAxis2

    fn kind(event: &Event) -> u32 {
        unsafe { CGEventGetType(event.0) }
    }
    fn field(event: &Event, field: u32) -> i64 {
        unsafe { CGEventGetIntegerValueField(event.0, field) }
    }

    #[test]
    fn clicks_move_first_and_count_up() {
        let at = point(30, 40);
        let events = |button, times| {
            let events = click_events(at, button, times).unwrap();
            assert!(events.iter().all(|e| unsafe { CGEventGetLocation(e.0) } == at));
            assert_eq!(kind(&events[0]), MOVED);
            events[1..].iter().map(|e| (kind(e), field(e, CLICK_STATE))).collect::<Vec<_>>()
        };
        assert_eq!(events(Button::Left, 1), [(LEFT_DOWN, 1), (LEFT_UP, 1)]);
        assert_eq!(events(Button::Right, 1), [(RIGHT_DOWN, 1), (RIGHT_UP, 1)]);
        assert_eq!(
            events(Button::Left, 2),
            [(LEFT_DOWN, 1), (LEFT_UP, 1), (LEFT_DOWN, 2), (LEFT_UP, 2)]
        );
    }

    #[test]
    fn scrolling_happens_at_the_position() {
        let at = point(30, 40);
        let events = scroll_events(at, 2, -5).unwrap();
        assert_eq!(events.iter().map(kind).collect::<Vec<_>>(), [MOVED, SCROLL_WHEEL]);
        assert_eq!(unsafe { CGEventGetLocation(events[1].0) }, at);
        assert_eq!(field(&events[1], DELTA_AXIS_1), -5);
        assert_eq!(field(&events[1], DELTA_AXIS_2), -2);
    }
}
