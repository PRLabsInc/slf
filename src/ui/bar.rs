use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObject, Sel};
use objc2::{ClassType, define_class, msg_send, sel};
use objc2_foundation::NSString;

static CLICKS: OnceLock<smol::channel::Sender<()>> = OnceLock::new();
static TARGET: Mutex<usize> = Mutex::new(0);
static BUTTON: std::sync::atomic::AtomicPtr<AnyObject> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
static SHOWN: Mutex<String> = Mutex::new(String::new());

pub const ACCESSIBILITY_URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "SlfBarTarget"]
    struct BarTarget;

    impl BarTarget {
        #[unsafe(method(clicked:))]
        fn clicked(&self, _sender: *mut AnyObject) {
            if let Some(tx) = CLICKS.get() {
                tx.try_send(()).ok();
            }
        }
    }
);

pub fn start() -> Option<smol::channel::Receiver<()>> {
    let (tx, rx) = smol::channel::unbounded();
    CLICKS.set(tx).ok()?;
    unsafe {
        let bar_cls = AnyClass::get(c"NSStatusBar")?;
        let bar: *mut AnyObject = msg_send![bar_cls, systemStatusBar];
        if bar.is_null() {
            return None;
        }
        let item: *mut AnyObject = msg_send![bar, statusItemWithLength: -1.0f64];
        if item.is_null() {
            return None;
        }
        let _: *mut AnyObject = msg_send![item, retain];
        let button: *mut AnyObject = msg_send![item, button];
        if button.is_null() {
            return None;
        }
        let bytes: &[u8] = include_bytes!("../../assets/brand/menubar-badge.png");
        let data_cls = AnyClass::get(c"NSData")?;
        let data: *mut AnyObject = msg_send![data_cls, dataWithBytes: bytes.as_ptr() as *const c_void, length: bytes.len()];
        let image_cls = AnyClass::get(c"NSImage")?;
        let alloc: *mut AnyObject = msg_send![image_cls, alloc];
        let image: *mut AnyObject = msg_send![alloc, initWithData: data];
        if image.is_null() {
            return None;
        }
        let _: () = msg_send![image, setSize: objc2_foundation::NSSize::new(18.0, 18.0)];
        let _: () = msg_send![image, setTemplate: false];
        let _: () = msg_send![button, setImage: image];
        let _: () = msg_send![button, setImagePosition: 2isize];
        BUTTON.store(button, std::sync::atomic::Ordering::SeqCst);
        let label = NSString::from_str("slf");
        let _: () = msg_send![button, setAccessibilityLabel: &*label];
        let target: Retained<BarTarget> = msg_send![BarTarget::class(), new];
        let raw = Retained::into_raw(target);
        let action: Sel = sel!(clicked:);
        let _: () = msg_send![button, setTarget: raw as *mut AnyObject];
        let _: () = msg_send![button, setAction: action];
    }
    Some(rx)
}

pub fn set_title(text: &str) {
    if let Ok(mut g) = SHOWN.lock() {
        if *g == text {
            return;
        }
        *g = text.to_string();
    }
    let button = BUTTON.load(std::sync::atomic::Ordering::SeqCst);
    if button.is_null() {
        return;
    }
    let shown = if text.is_empty() { String::new() } else { format!(" {text}") };
    let title = NSString::from_str(&shown);
    unsafe {
        let _: () = msg_send![button, setTitle: &*title];
    }
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateSystemWide() -> *const c_void;
    fn AXUIElementCopyAttributeValue(element: *const c_void, attribute: *const c_void, value: *mut *const c_void) -> i32;
    fn AXUIElementSetAttributeValue(element: *const c_void, attribute: *const c_void, value: *const c_void) -> i32;
    fn AXIsProcessTrusted() -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(p: *const c_void);
    fn CFGetTypeID(p: *const c_void) -> usize;
    fn CFStringGetTypeID() -> usize;
}

pub fn trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

fn attr(element: *const c_void, name: &str) -> Option<*const c_void> {
    let key = NSString::from_str(name);
    let mut out: *const c_void = std::ptr::null();
    let err = unsafe { AXUIElementCopyAttributeValue(element, Retained::as_ptr(&key) as *const c_void, &mut out) };
    (err == 0 && !out.is_null()).then_some(out)
}

fn forget_target() {
    if let Ok(mut t) = TARGET.lock() {
        if *t != 0 {
            unsafe { CFRelease(*t as *const c_void) };
        }
        *t = 0;
    }
}

pub fn grab_selection() -> Option<String> {
    forget_target();
    if !trusted() {
        return None;
    }
    unsafe {
        let system = AXUIElementCreateSystemWide();
        if system.is_null() {
            return None;
        }
        let focused = attr(system, "AXFocusedUIElement");
        CFRelease(system);
        let focused = focused?;
        let text = match attr(focused, "AXSelectedText") {
            Some(v) if CFGetTypeID(v) == CFStringGetTypeID() => {
                let s = (*(v as *const NSString)).to_string();
                CFRelease(v);
                Some(s)
            }
            Some(v) => {
                CFRelease(v);
                None
            }
            None => None,
        };
        if let Ok(mut t) = TARGET.lock() {
            *t = focused as usize;
        }
        text.filter(|t| !t.trim().is_empty())
    }
}

pub fn can_replace() -> bool {
    TARGET.lock().map(|t| *t != 0).unwrap_or(false)
}

pub fn replace_selection(text: &str) -> bool {
    let Ok(t) = TARGET.lock() else { return false };
    if *t == 0 {
        return false;
    }
    let key = NSString::from_str("AXSelectedText");
    let value = NSString::from_str(text);
    unsafe { AXUIElementSetAttributeValue(*t as *const c_void, Retained::as_ptr(&key) as *const c_void, Retained::as_ptr(&value) as *const c_void) == 0 }
}
