//! Native Accessibility reads and actions. Keep all CF references on one
//! blocking thread and never cache an AX handle across observations.
use super::{osascript, InputCheck, NodeError, Result, ScreenObservation, UiElement};
use std::{
    ffi::c_void,
    ptr,
    time::{Duration, Instant},
};
use tokio::task::spawn_blocking;

const BUDGET: Duration = Duration::from_millis(300);
const MAX_ELEMENTS: usize = 120;
const MAX_NODES: usize = 600;
const MAX_DEPTH: usize = 24;

// NSWorkspace works even when Accessibility or Automation permission is absent.
pub(super) async fn frontmost() -> (i32, String) {
    const SCRIPT: &str = r#"
ObjC.import("AppKit");
const app = $.NSWorkspace.sharedWorkspace.frontmostApplication;
JSON.stringify([app.processIdentifier, ObjC.unwrap(app.localizedName) || ""]);
"#;
    let Ok(Ok(output)) = tokio::time::timeout(BUDGET, osascript("JavaScript", SCRIPT)).await else {
        return Default::default();
    };
    serde_json::from_str(&output).unwrap_or_default()
}

pub(super) async fn keyboard_focus() -> (String, Vec<UiElement>) {
    let (pid, app) = frontmost().await;
    if pid <= 0 {
        return (app, vec![]);
    }
    let task = spawn_blocking(move || {
        let mut elements = Vec::new();
        if unsafe { AXIsProcessTrusted() } == 0 {
            return elements;
        }
        let Some(application) = Object::owned(unsafe { AXUIElementCreateApplication(pid) }) else {
            return elements;
        };
        application.limit_timeout();
        let attrs = attributes();
        let focused = application.attribute("AXFocusedUIElement");
        let default = application
            .attribute("AXFocusedWindow")
            .filter(Object::is_element)
            .and_then(|w| w.attribute("AXDefaultButton"));
        for (node, is_default) in [(focused, false), (default, true)] {
            if let Some(mut e) = node.filter(Object::is_element).and_then(|n| n.describe(&attrs)) {
                if is_default {
                    e.role = "default button".into();
                } else {
                    e.focused = true;
                }
                elements.push(e);
            }
        }
        elements
    });
    (app, tokio::time::timeout(BUDGET, task).await.ok().and_then(|v| v.ok()).unwrap_or_default())
}

pub(super) async fn observe() -> ScreenObservation {
    let (pid, app) = frontmost().await;
    let deadline = Instant::now() + BUDGET;
    let mut result = ScreenObservation {
        app,
        window_title: String::new(),
        screenshot: None,
        elements: Vec::new(),
        screen_hash: String::new(),
        capabilities: Vec::new(),
    };
    if pid > 0 {
        let tree = spawn_blocking(move || tree(pid, deadline));
        if let Ok(Ok(Some((title, elements)))) =
            tokio::time::timeout_at(deadline.into(), tree).await
        {
            result.window_title = title;
            result.elements = elements;
            result.capabilities.push("ax".into());
        }
    }
    result
}

fn tree(pid: i32, deadline: Instant) -> Option<(String, Vec<UiElement>)> {
    // Leave time to release objects and return the partial tree before the outer timeout.
    let deadline = deadline - Duration::from_millis(35);
    if Instant::now() >= deadline || unsafe { AXIsProcessTrusted() } == 0 {
        return None;
    }
    let app = Object::owned(unsafe { AXUIElementCreateApplication(pid) })?;
    app.limit_timeout();
    let window = app
        .attribute("AXFocusedWindow")
        .or_else(|| app.attribute("AXMainWindow"))
        .filter(Object::is_element)?;
    window.limit_timeout();
    let title = window.attribute("AXTitle").and_then(|s| s.text()).unwrap_or_default();
    let attributes = attributes();
    let children = Object::string("AXChildren");
    let mut elements = Vec::new();
    let mut stack = vec![(window, 0)];
    let mut remaining = MAX_NODES - 1;
    while let Some((node, depth)) = stack.pop() {
        if Instant::now() >= deadline || elements.len() >= MAX_ELEMENTS {
            break;
        }
        node.limit_timeout();
        if let Some(item) = node.describe(&attributes) {
            elements.push(item);
        }
        if elements.len() >= MAX_ELEMENTS {
            break;
        }
        if depth >= MAX_DEPTH || remaining == 0 || Instant::now() >= deadline {
            continue;
        }
        let mut values = ptr::null();
        let status = unsafe {
            AXUIElementCopyAttributeValues(
                node.0,
                children.0,
                0,
                remaining.min(MAX_ELEMENTS) as isize,
                &mut values,
            )
        };
        if status != 0 {
            continue;
        }
        if let Some(array) = Object::owned(values) {
            let count = array.len().min(remaining);
            remaining -= count;
            for i in (0..count).rev() {
                if let Some(child) = array.at(i).filter(Object::is_element) {
                    stack.push((child, depth + 1));
                }
            }
        }
    }
    Some((title, elements))
}

pub(super) async fn hit_test(x: i32, y: i32) -> Result<(String, Vec<UiElement>)> {
    let hit = spawn_blocking(move || hit_at(x, y).map(|(_, item)| item));
    let ((_, app), hit) = tokio::join!(frontmost(), tokio::time::timeout(BUDGET, hit));
    Ok((app, hit.ok().and_then(|result| result.ok()).flatten().into_iter().collect()))
}

fn hit_at(x: i32, y: i32) -> Option<(Object, UiElement)> {
    if unsafe { AXIsProcessTrusted() } == 0 {
        return None;
    }
    let system = Object::owned(unsafe { AXUIElementCreateSystemWide() })?;
    let mut raw = ptr::null();
    if unsafe { AXUIElementCopyElementAtPosition(system.0, x as f32, y as f32, &mut raw) } != 0 {
        return None;
    }
    let mut node = Object::owned(raw)?;
    let attributes = attributes();
    // A hit on the text or icon inside a button should resolve to the button.
    for _ in 0..8 {
        node.limit_timeout();
        if let Some(item) = node.describe(&attributes) {
            return Some((node, item));
        }
        node = node.attribute("AXParent").filter(Object::is_element)?;
    }
    None
}

fn same_target(expected: &UiElement, actual: &UiElement) -> bool {
    actual.enabled
        && expected.enabled
        && actual.role == expected.role
        && actual.label == expected.label
        && (actual.x, actual.y, actual.width, actual.height)
            == (expected.x, expected.y, expected.width, expected.height)
}

pub(super) async fn action(
    expected: &UiElement,
    (x, y): (i32, i32),
    value: Option<&str>,
    check: InputCheck,
) -> Result<bool> {
    if expected.source != "ax" {
        return Ok(false);
    }
    let expected = expected.clone();
    let value = value.map(str::to_owned);
    spawn_blocking(move || {
        let (node, _) =
            hit_at(x, y).filter(|(_, actual)| same_target(&expected, actual)).ok_or_else(|| {
                NodeError::Conflict("Accessibility target changed; observe again".into())
            })?;
        let key = Object::string(if value.is_some() { "AXValue" } else { "AXPress" });
        let value = value.as_deref().map(Object::string);
        if value.is_some() {
            let mut writable = 0;
            let status = unsafe { AXUIElementIsAttributeSettable(node.0, key.0, &mut writable) };
            if !supported(status)? || writable == 0 {
                return Ok(false);
            }
        }
        // Dispatch can take longer than an attribute read, e.g. opening a menu.
        unsafe { AXUIElementSetMessagingTimeout(node.0, 1.0) };
        if !check() {
            return Err(NodeError::Conflict("input canceled".into()));
        }
        let status = unsafe {
            match value {
                Some(text) => AXUIElementSetAttributeValue(node.0, key.0, text.0),
                None => AXUIElementPerformAction(node.0, key.0),
            }
        };
        supported(status)
    })
    .await
    .map_err(|e| NodeError::ComputerUse(e.to_string()))?
}

fn supported(status: i32) -> Result<bool> {
    // Never replay a potentially delivered action on a messaging error.
    match status {
        0 => Ok(true),
        -25205 | -25206 | -25208 => Ok(false), // unsupported attribute, action or API
        -25211 => Err(NodeError::PermissionDenied("Accessibility permission is required".into())),
        _ => Err(NodeError::ComputerUse(format!("Accessibility operation failed ({status})"))),
    }
}

fn interactive(role: &str) -> Option<&'static str> {
    Some(match role {
        "AXButton" => "button",
        "AXCheckBox" => "checkbox",
        "AXRadioButton" => "radiobutton",
        "AXLink" => "link",
        "AXTextField" | "AXSearchField" => "textfield",
        "AXTextArea" => "textarea",
        "AXComboBox" => "combobox",
        "AXPopUpButton" => "popupbutton",
        "AXMenuButton" => "menubutton",
        "AXMenuItem" => "menuitem",
        "AXMenuBarItem" => "menubaritem",
        "AXSlider" => "slider",
        "AXIncrementor" => "incrementor",
        "AXDisclosureTriangle" => "disclosuretriangle",
        "AXTab" => "tab",
        "AXSwitch" => "switch",
        _ => return None,
    })
}

fn attributes() -> Object {
    let names = [
        "AXRole",
        "AXPosition",
        "AXSize",
        "AXTitle",
        "AXDescription",
        "AXPlaceholderValue",
        "AXHelp",
        "AXEnabled",
        "AXFocused",
        "AXSubrole",
        "AXValue",
    ];
    let array = unsafe { CFArrayCreateMutable(ptr::null(), 0, &kCFTypeArrayCallBacks) };
    let array = Object::owned(array).expect("CFArray allocation failed");
    for name in names {
        // kCFTypeArrayCallBacks retains the strings.
        unsafe { CFArrayAppendValue(array.0, Object::string(name).0) };
    }
    array
}

type Ref = *const c_void;
struct Object(Ref);

impl Drop for Object {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) };
    }
}

impl Object {
    fn owned(raw: Ref) -> Option<Self> {
        (!raw.is_null()).then(|| Self(raw))
    }

    fn string(text: &str) -> Self {
        const UTF8: u32 = 0x08000100;
        Self::owned(unsafe {
            CFStringCreateWithBytes(ptr::null(), text.as_ptr(), text.len() as isize, UTF8, 0)
        })
        .expect("CFString allocation failed")
    }

    fn text(&self) -> Option<String> {
        let mut units = [0u16; 256];
        unsafe {
            if CFGetTypeID(self.0) != CFStringGetTypeID() {
                return None;
            }
            let len = CFStringGetLength(self.0).min(units.len() as isize);
            CFStringGetCharacters(self.0, Range { start: 0, len }, units.as_mut_ptr());
            let text = String::from_utf16_lossy(&units[..len as usize]).trim().to_owned();
            (!text.is_empty()).then_some(text)
        }
    }

    fn boolean(&self) -> Option<bool> {
        unsafe {
            (CFGetTypeID(self.0) == CFBooleanGetTypeID()).then(|| CFBooleanGetValue(self.0) != 0)
        }
    }

    fn value(&self) -> Option<String> {
        if let Some(value) = self.boolean() {
            return Some(value.to_string());
        }
        unsafe {
            if CFGetTypeID(self.0) == CFNumberGetTypeID() {
                let mut number = 0.0;
                // kCFNumberFloat64Type
                return (CFNumberGetValue(self.0, 6, &mut number) != 0).then(|| number.to_string());
            }
        }
        self.text()
    }

    fn pair(&self, kind: u32) -> Option<[f64; 2]> {
        // CGPoint (1) and CGSize (2) are both two CGFloats on 64-bit macOS.
        let mut pair = [0.0_f64; 2];
        unsafe {
            if CFGetTypeID(self.0) != AXValueGetTypeID()
                || AXValueGetValue(self.0, kind, pair.as_mut_ptr().cast()) == 0
                || !pair.iter().all(|v| v.is_finite())
            {
                return None;
            }
        }
        Some(pair)
    }

    fn len(&self) -> usize {
        unsafe { CFArrayGetCount(self.0) as usize }
    }

    fn at(&self, index: usize) -> Option<Self> {
        if index >= self.len() {
            return None;
        }
        // Array entries are borrowed. Retain before letting the owner go.
        let raw = unsafe { CFArrayGetValueAtIndex(self.0, index as isize) };
        if raw.is_null() {
            return None;
        }
        Self::owned(unsafe { CFRetain(raw) })
    }

    fn is_element(&self) -> bool {
        unsafe { CFGetTypeID(self.0) == AXUIElementGetTypeID() }
    }

    fn limit_timeout(&self) {
        // Never set this on the system-wide element: that changes the process default.
        unsafe { AXUIElementSetMessagingTimeout(self.0, 0.025) };
    }

    fn attribute(&self, name: &str) -> Option<Self> {
        let mut value = ptr::null();
        let status =
            unsafe { AXUIElementCopyAttributeValue(self.0, Self::string(name).0, &mut value) };
        if status != 0 {
            return None;
        }
        Self::owned(value)
    }

    fn describe(&self, attributes: &Self) -> Option<UiElement> {
        let mut values = ptr::null();
        if unsafe { AXUIElementCopyMultipleAttributeValues(self.0, attributes.0, 0, &mut values) }
            != 0
        {
            return None;
        }
        Self::owned(values)?.element()
    }

    fn element(&self) -> Option<UiElement> {
        let fields = self;
        let text = |i| fields.at(i)?.text();
        let role = interactive(&text(0)?)?;
        let [x, y] = fields.at(1)?.pair(1)?;
        let [w, h] = fields.at(2)?.pair(2)?;
        let (width, height) = (w.round() as i32, h.round() as i32);
        if width <= 0 || height <= 0 {
            return None;
        }
        let label = (3..=6).find_map(text).unwrap_or_default();
        let enabled = fields.at(7).and_then(|v| v.boolean()).unwrap_or(true);
        let focused = fields.at(8).and_then(|v| v.boolean()).unwrap_or(false);
        let value = if text(9).as_deref() == Some("AXSecureTextField") {
            None
        } else {
            fields.at(10).and_then(|v| v.value())
        };
        Some(UiElement {
            id: String::new(),
            role: role.into(),
            label,
            value,
            enabled,
            focused,
            x: x.round() as i32,
            y: y.round() as i32,
            width,
            height,
            source: "ax".into(),
        })
    }
}

#[repr(C)]
struct Range {
    start: isize,
    len: isize,
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFTypeArrayCallBacks: u8;
    fn CFRetain(value: Ref) -> Ref;
    fn CFRelease(value: Ref);
    fn CFGetTypeID(value: Ref) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFStringCreateWithBytes(
        allocator: Ref,
        bytes: *const u8,
        len: isize,
        encoding: u32,
        external: u8,
    ) -> Ref;
    fn CFStringGetLength(value: Ref) -> isize;
    fn CFStringGetCharacters(value: Ref, range: Range, buffer: *mut u16);
    fn CFBooleanGetTypeID() -> usize;
    fn CFBooleanGetValue(value: Ref) -> u8;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(value: Ref, kind: isize, output: *mut f64) -> u8;
    fn CFArrayCreateMutable(allocator: Ref, capacity: isize, callbacks: *const u8) -> Ref;
    fn CFArrayAppendValue(array: Ref, value: Ref);
    fn CFArrayGetCount(array: Ref) -> isize;
    fn CFArrayGetValueAtIndex(array: Ref, index: isize) -> Ref;
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXUIElementGetTypeID() -> usize;
    fn AXUIElementCreateApplication(pid: i32) -> Ref;
    fn AXUIElementCreateSystemWide() -> Ref;
    fn AXUIElementSetMessagingTimeout(element: Ref, seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(element: Ref, name: Ref, value: *mut Ref) -> i32;
    fn AXUIElementCopyAttributeValues(
        element: Ref,
        name: Ref,
        index: isize,
        max: isize,
        array: *mut Ref,
    ) -> i32;
    fn AXUIElementCopyMultipleAttributeValues(
        element: Ref,
        names: Ref,
        options: u32,
        array: *mut Ref,
    ) -> i32;
    fn AXUIElementCopyElementAtPosition(element: Ref, x: f32, y: f32, hit: *mut Ref) -> i32;
    fn AXUIElementIsAttributeSettable(element: Ref, name: Ref, writable: *mut u8) -> i32;
    fn AXUIElementSetAttributeValue(element: Ref, name: Ref, value: Ref) -> i32;
    fn AXUIElementPerformAction(element: Ref, action: Ref) -> i32;
    fn AXValueGetTypeID() -> usize;
    fn AXValueGetValue(value: Ref, kind: u32, output: *mut c_void) -> u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    // Use real CF and AX value objects, without inspecting or changing the desktop.
    fn fields(role: &str, subrole: &str, size: [f64; 2]) -> Object {
        extern "C" {
            fn AXValueCreate(kind: u32, bytes: *const f64) -> Ref;
            static kCFBooleanTrue: Ref;
            static kCFBooleanFalse: Ref;
        }
        let fields = attributes();
        extern "C" {
            fn CFArraySetValueAtIndex(array: Ref, index: isize, value: Ref);
        }
        let put = |i, v: Object| unsafe { CFArraySetValueAtIndex(fields.0, i, v.0) };
        put(0, Object::string(role));
        put(1, Object::owned(unsafe { AXValueCreate(1, [10.4, 20.8].as_ptr()) }).unwrap());
        put(2, Object::owned(unsafe { AXValueCreate(2, size.as_ptr()) }).unwrap());
        put(3, Object::string(""));
        put(4, Object::string("검색"));
        unsafe {
            CFArraySetValueAtIndex(fields.0, 7, kCFBooleanTrue);
            CFArraySetValueAtIndex(fields.0, 8, kCFBooleanFalse);
        }
        put(9, Object::string(subrole));
        put(10, Object::string("가나다"));
        fields
    }

    #[test]
    fn reads_controls_in_points_and_omits_secure_values() {
        let item = fields("AXTextField", "", [50.0, 32.0]).element().unwrap();
        assert_eq!(
            (item.role.as_str(), item.label.as_str(), item.source.as_str()),
            ("textfield", "검색", "ax")
        );
        assert_eq!((item.x, item.y, item.width, item.height), (10, 21, 50, 32));
        assert!(item.enabled && !item.focused);
        assert_eq!(item.value.as_deref(), Some("가나다"));
        let secure = fields("AXTextField", "AXSecureTextField", [50.0, 32.0]);
        assert_eq!(secure.element().unwrap().value, None);
    }

    #[test]
    fn filters_containers_and_invalid_bounds() {
        assert!(fields("AXGroup", "", [40.0, 32.0]).element().is_none());
        assert!(fields("AXStaticText", "", [40.0, 32.0]).element().is_none());
        assert!(fields("AXButton", "", [0.0, 32.0]).element().is_none());
        assert!(fields("AXButton", "", [40.0, f64::NAN]).element().is_none());
    }

    #[test]
    fn rejects_stale_targets_and_ambiguous_dispatch_errors() {
        let expected = fields("AXButton", "", [40.0, 32.0]).element().unwrap();
        let mut actual = expected.clone();
        assert!(same_target(&expected, &actual));
        actual.x += 1;
        assert!(!same_target(&expected, &actual));
        actual.x -= 1;
        actual.enabled = false;
        assert!(!same_target(&expected, &actual));
        assert!(!supported(-25206).unwrap());
        assert!(supported(-25204).is_err());
        assert!(matches!(supported(-25211), Err(NodeError::PermissionDenied(_))));
    }
}
