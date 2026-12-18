use std::ffi::c_void;
use std::sync::OnceLock;

pub const SPACE: u32 = 49;
pub const CONTROL: u32 = 1 << 12;
pub const OPTION: u32 = 1 << 11;
pub const COMMAND: u32 = 1 << 8;
pub const SHIFT: u32 = 1 << 9;
pub const DEFAULT_LABEL: &str = "⌃⌥Space";
const KEYBOARD_CLASS: u32 = u32::from_be_bytes(*b"keyb");
const HOT_KEY_PRESSED: u32 = 5;
const SIGNATURE: u32 = u32::from_be_bytes(*b"slf ");

#[repr(C)]
struct EventTypeSpec {
    class: u32,
    kind: u32,
}

#[repr(C)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(target: *mut c_void, handler: Handler, count: u32, list: *const EventTypeSpec, user: *mut c_void, out: *mut *mut c_void) -> i32;
    fn RegisterEventHotKey(code: u32, modifiers: u32, id: HotKeyId, target: *mut c_void, options: u32, out: *mut *mut c_void) -> i32;
}

static PRESSED: OnceLock<smol::channel::Sender<()>> = OnceLock::new();

extern "C" fn on_hot_key(_: *mut c_void, _: *mut c_void, _: *mut c_void) -> i32 {
    if let Some(tx) = PRESSED.get() {
        tx.try_send(()).ok();
    }
    0
}

pub fn label(code: u32, modifiers: u32) -> String {
    let mut s = String::new();
    for (bit, sym) in [(CONTROL, "⌃"), (OPTION, "⌥"), (SHIFT, "⇧"), (COMMAND, "⌘")] {
        if modifiers & bit != 0 {
            s.push_str(sym);
        }
    }
    s.push_str(if code == SPACE { "Space" } else { "Key" });
    s
}

pub fn register(code: u32, modifiers: u32) -> Option<smol::channel::Receiver<()>> {
    let (tx, rx) = smol::channel::unbounded();
    PRESSED.set(tx).ok()?;
    unsafe {
        let target = GetApplicationEventTarget();
        let spec = EventTypeSpec { class: KEYBOARD_CLASS, kind: HOT_KEY_PRESSED };
        if InstallEventHandler(target, on_hot_key, 1, &spec, std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
            return None;
        }
        let mut handle = std::ptr::null_mut();
        if RegisterEventHotKey(code, modifiers, HotKeyId { signature: SIGNATURE, id: 1 }, target, 0, &mut handle) != 0 {
            return None;
        }
    }
    Some(rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_shortcut_is_control_option_space() {
        assert_eq!(label(SPACE, CONTROL | OPTION), DEFAULT_LABEL);
        assert_eq!(KEYBOARD_CLASS, 0x6b65_7962);
        assert_eq!(SIGNATURE, 0x736c_6620);
    }
}
