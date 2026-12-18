use block2::RcBlock;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::msg_send;
use objc2_foundation::NSString;

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

fn center() -> Option<*mut AnyObject> {
    if super::offscreen() {
        return None;
    }
    unsafe {
        let bundle_cls = AnyClass::get(c"NSBundle")?;
        let bundle: *mut AnyObject = msg_send![bundle_cls, mainBundle];
        let id: *mut AnyObject = msg_send![bundle, bundleIdentifier];
        if id.is_null() {
            return None;
        }
        let cls = AnyClass::get(c"UNUserNotificationCenter")?;
        let c: *mut AnyObject = msg_send![cls, currentNotificationCenter];
        (!c.is_null()).then_some(c)
    }
}

pub fn ask() {
    let Some(c) = center() else { return };
    let done = RcBlock::new(|_granted: Bool, _err: *mut AnyObject| {});
    unsafe {
        let _: () = msg_send![c, requestAuthorizationWithOptions: 6usize, completionHandler: &*done];
    }
}

pub fn post(title: &str, body: &str) {
    let Some(c) = center() else { return };
    unsafe {
        let Some(content_cls) = AnyClass::get(c"UNMutableNotificationContent") else { return };
        let Some(req_cls) = AnyClass::get(c"UNNotificationRequest") else { return };
        let content: *mut AnyObject = msg_send![content_cls, new];
        let t = NSString::from_str(title);
        let b = NSString::from_str(body);
        let _: () = msg_send![content, setTitle: &*t];
        let _: () = msg_send![content, setBody: &*b];
        let id = NSString::from_str(&format!("slf-{title}"));
        let nil: *mut AnyObject = std::ptr::null_mut();
        let req: *mut AnyObject = msg_send![req_cls, requestWithIdentifier: &*id, content: content, trigger: nil];
        let _: () = msg_send![c, addNotificationRequest: req, withCompletionHandler: nil];
    }
}
