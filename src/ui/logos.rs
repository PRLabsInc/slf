use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{AnyElement, Image, ImageFormat, IntoElement, ParentElement, Styled, div, img, px, rgb, svg};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::{NSSize, NSString};

use super::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Logo {
    App(&'static str),
    Folder,
    OpenAi,
    Claude,
    Qwen,
    Meta,
    Mistral,
    Gemma,
    Ollama,
    DeepSeek,
    OpenRouter,
    Anthropic,
    Server,
    Edits,
    Cohere,
}

static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<Image>>>>> = OnceLock::new();

fn icon_png(path: &str) -> Option<Vec<u8>> {
    unsafe {
        let ws: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if ws.is_null() {
            return None;
        }
        let file = NSString::from_str(path);
        let image: *mut AnyObject = msg_send![ws, iconForFile: &*file];
        if image.is_null() {
            return None;
        }
        let side = 96.0;
        let _: () = msg_send![image, setSize: NSSize::new(side, side)];
        let rep_alloc: *mut AnyObject = msg_send![class!(NSBitmapImageRep), alloc];
        let null: *const u8 = std::ptr::null();
        let color = NSString::from_str("NSCalibratedRGBColorSpace");
        let rep: *mut AnyObject = msg_send![rep_alloc, initWithBitmapDataPlanes: &null, pixelsWide: side as isize, pixelsHigh: side as isize, bitsPerSample: 8isize, samplesPerPixel: 4isize, hasAlpha: true, isPlanar: false, colorSpaceName: &*color, bytesPerRow: 0isize, bitsPerPixel: 0isize];
        if rep.is_null() {
            return None;
        }
        let ctx: *mut AnyObject = msg_send![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: rep];
        if ctx.is_null() {
            return None;
        }
        let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
        let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: ctx];
        let rect = objc2_foundation::NSRect::new(objc2_foundation::NSPoint::new(0.0, 0.0), NSSize::new(side, side));
        let zero = objc2_foundation::NSRect::new(objc2_foundation::NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
        let _: () = msg_send![image, drawInRect: rect, fromRect: zero, operation: 2usize, fraction: 1.0f64];
        let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
        let props: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
        let png: *mut AnyObject = msg_send![rep, representationUsingType: 4usize, properties: props];
        if png.is_null() {
            return None;
        }
        let len: usize = msg_send![png, length];
        let bytes: *const u8 = msg_send![png, bytes];
        if bytes.is_null() || len == 0 {
            return None;
        }
        Some(std::slice::from_raw_parts(bytes, len).to_vec())
    }
}

fn system_icon(path: &str) -> Option<Arc<Image>> {
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(g) = cache.lock()
        && let Some(hit) = g.get(path)
    {
        return hit.clone();
    }
    let made = icon_png(path).map(|b| Arc::new(Image::from_bytes(ImageFormat::Png, b)));
    if let Ok(mut g) = cache.lock() {
        g.insert(path.to_string(), made.clone());
    }
    made
}

fn folder_path() -> String {
    slf::writing::home().join("Documents").to_string_lossy().to_string()
}

pub fn view(logo: Logo, size: f32) -> AnyElement {
    let p = theme::p();
    let frame = div().flex_none().size(px(size)).flex().items_center().justify_center();
    match logo {
        Logo::App(path) => match system_icon(path) {
            Some(image) => frame.child(img(image).size(px(size))).into_any_element(),
            None => frame.child(super::parts::icon("learned", size * 0.7, p.soft)).into_any_element(),
        },
        Logo::Folder => match system_icon(&folder_path()) {
            Some(image) => frame.child(img(image).size(px(size))).into_any_element(),
            None => frame.child(super::parts::icon("learned", size * 0.7, p.soft)).into_any_element(),
        },
        Logo::OpenAi => frame.child(svg().path("slf/openai.svg").size(px(size * 0.78)).text_color(p.text)).into_any_element(),
        Logo::Claude => frame.child(svg().path("slf/claude.svg").size(px(size * 0.82)).text_color(rgb(0xd97757))).into_any_element(),
        Logo::Qwen => frame.child(svg().path("slf/qwen.svg").size(px(size * 0.8)).text_color(rgb(0x615ced))).into_any_element(),
        Logo::Meta => frame.child(svg().path("slf/meta.svg").size(px(size * 0.8)).text_color(rgb(0x0081fb))).into_any_element(),
        Logo::Mistral => frame.child(svg().path("slf/mistral.svg").size(px(size * 0.74)).text_color(rgb(0xfa520f))).into_any_element(),
        Logo::Gemma => frame.child(svg().path("slf/gemma.svg").size(px(size * 0.8)).text_color(rgb(0x4285f4))).into_any_element(),
        Logo::Ollama => frame.child(svg().path("slf/ollama.svg").size(px(size * 0.8)).text_color(p.text)).into_any_element(),
        Logo::DeepSeek => frame.child(svg().path("slf/deepseek.svg").size(px(size * 0.8)).text_color(rgb(0x4d6bfe))).into_any_element(),
        Logo::OpenRouter => frame.child(svg().path("slf/openrouter.svg").size(px(size * 0.78)).text_color(p.text)).into_any_element(),
        Logo::Anthropic => frame.child(svg().path("slf/anthropic.svg").size(px(size * 0.78)).text_color(p.text)).into_any_element(),
        Logo::Server => frame.child(super::parts::icon("settings", size * 0.8, p.soft)).into_any_element(),
        Logo::Edits => frame.child(super::parts::icon("write", size * 0.7, p.mark)).into_any_element(),
        Logo::Cohere => frame.child(img("slf/cohere.svg").size(px(size * 0.86))).into_any_element(),
    }
}

pub fn for_base(base: &slf::train::Base) -> Logo {
    let n = base.name.to_lowercase();
    if n.starts_with("llama") { Logo::Meta } else if n.starts_with("ministral") || n.starts_with("mistral") { Logo::Mistral } else if n.starts_with("gemma") { Logo::Gemma } else { Logo::Qwen }
}

pub fn spark() -> Logo {
    static APP: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
    match APP.get_or_init(|| slf::mail::spark_app().map(|p| &*Box::leak(p.to_string_lossy().to_string().into_boxed_str()))) {
        Some(path) => Logo::App(path),
        None => Logo::Folder,
    }
}

pub fn for_app(app: &str) -> Option<Logo> {
    match app {
        "Ollama" => Some(Logo::Ollama),
        "LM Studio" if std::path::Path::new("/Applications/LM Studio.app").exists() => Some(Logo::App("/Applications/LM Studio.app")),
        _ => None,
    }
}

pub fn in_text(text: &str) -> Option<Logo> {
    Some(for_model_name(text, "")).filter(|l| *l != Logo::Server)
}

pub fn for_model_name(name: &str, app: &str) -> Logo {
    let n = name.to_lowercase().replace("ollama", "");
    if n.contains("cohere") {
        Logo::Cohere
    } else if n.contains("llama") {
        Logo::Meta
    } else if n.contains("mistral") || n.contains("ministral") || n.contains("mixtral") {
        Logo::Mistral
    } else if n.contains("gemma") {
        Logo::Gemma
    } else if n.contains("deepseek") {
        Logo::DeepSeek
    } else if n.contains("qwen") {
        Logo::Qwen
    } else if n.contains("gpt") || n.starts_with("o1") || n.starts_with("o3") || n.starts_with("o4") {
        Logo::OpenAi
    } else if n.contains("claude") {
        Logo::Claude
    } else if app == "Ollama" {
        Logo::Ollama
    } else if app == "LM Studio" && std::path::Path::new("/Applications/LM Studio.app").exists() {
        Logo::App("/Applications/LM Studio.app")
    } else {
        Logo::Server
    }
}

pub fn chip(id: impl Into<gpui::ElementId>, logo: Logo, text: String, on: bool) -> gpui::Stateful<gpui::Div> {
    use gpui::InteractiveElement;
    let p = theme::p();
    let d = div().id(id).flex().items_center().gap(px(7.)).px(px(10.)).py(px(5.)).rounded(px(7.)).border_1().cursor_pointer().child(view(logo, 16.)).child(text);
    if on { d.bg(p.tint_strong).border_color(p.accent).text_color(p.text) } else { d.border_color(p.line).text_color(p.soft).hover(move |s| s.text_color(p.text)) }
}

pub fn model_chip(id: impl Into<gpui::ElementId>, logo: Logo, name: String, note: String, on: bool) -> gpui::Stateful<gpui::Div> {
    use gpui::InteractiveElement;
    let p = theme::p();
    let d = div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(10.))
        .py(px(7.))
        .rounded(px(8.))
        .border_1()
        .cursor_pointer()
        .child(view(logo, 18.))
        .child(div().flex().flex_col().child(div().text_color(p.text).child(name)).child(div().text_size(px(12.)).text_color(p.soft).child(note)));
    if on { d.bg(p.tint_strong).border_color(p.accent) } else { d.border_color(p.line).hover(move |s| s.border_color(p.soft)) }
}

thread_local! {
    static CHARS: std::cell::RefCell<Option<(usize, f64)>> = const { std::cell::RefCell::new(None) };
}

pub fn chars_for(data: &std::path::Path, total: usize) -> f64 {
    if let Some(c) = CHARS.with(|c| c.borrow().filter(|(t, _)| *t == total).map(|(_, v)| v)) {
        return c;
    }
    let v = slf::estimate::chars_per_example(&super::training::examples(data));
    CHARS.with(|c| *c.borrow_mut() = Some((total, v)));
    v
}

thread_local! {
    static MODEL_NOTES: std::cell::RefCell<(Option<std::time::Instant>, HashMap<(&'static str, usize, bool), String>)> = std::cell::RefCell::new((None, HashMap::new()));
}

pub fn model_note(base: &'static slf::train::Base, mac: &slf::setup::Mac, data: &std::path::Path, total: usize, best: bool) -> String {
    let key = (base.id, total, best);
    let hit = MODEL_NOTES.with(|n| {
        let mut n = n.borrow_mut();
        if n.0.is_none_or(|t| t.elapsed().as_secs() > 30) {
            n.0 = Some(std::time::Instant::now());
            n.1.clear();
        }
        n.1.get(&key).cloned()
    });
    if let Some(note) = hit {
        return note;
    }
    let note = fresh_note(base, mac, data, total, best);
    MODEL_NOTES.with(|n| n.borrow_mut().1.insert(key, note.clone()));
    note
}

fn fresh_note(base: &slf::train::Base, mac: &slf::setup::Mac, data: &std::path::Path, total: usize, best: bool) -> String {
    let steps = slf::estimate::fitted_steps(slf::store::Settings::load(data).training().steps, total);
    let secs = slf::estimate::seconds(base, mac, chars_for(data, total), steps, slf::estimate::load(data));
    let speed = if base.download_gb < 1.0 { "fastest" } else if base.download_gb < 2.0 { "fast" } else if base.download_gb < 4.0 { "writes more like you" } else { "best writing" };
    let mut note = format!("{} to train · {speed}", slf::estimate::label(secs));
    if best {
        note.push_str(" · recommended for you");
    }
    note
}

pub const THUNDERBIRD_APP: &str = "/Applications/Thunderbird.app";
pub const OBSIDIAN_APP: &str = "/Applications/Obsidian.app";
pub const MAIL: Logo = Logo::App("/System/Applications/Mail.app");
pub const MESSAGES: Logo = Logo::App("/System/Applications/Messages.app");
pub const NOTES: Logo = Logo::App("/System/Applications/Notes.app");
pub const CALENDAR: Logo = Logo::App(slf::days::CALENDAR_APP);
pub const VOICE_MEMOS: Logo = Logo::App("/System/Applications/VoiceMemos.app");
pub const SCREENSHOTS: Logo = Logo::App("/System/Applications/Utilities/Screenshot.app");
