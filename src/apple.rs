use std::path::Path;

use objc2::rc::{Allocated, Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::msg_send;
use objc2_foundation::{NSArray, NSDictionary, NSError, NSRange, NSString, NSStringCompareOptions, NSURL, NSValue};

#[link(name = "NaturalLanguage", kind = "framework")]
unsafe extern "C" {}
#[link(name = "Vision", kind = "framework")]
unsafe extern "C" {}
#[link(name = "PDFKit", kind = "framework")]
unsafe extern "C" {}
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

pub const TARGET_LANGUAGES: [(&str, &str); 42] = [
    ("en", "English"),
    ("bg", "Bulgarian"),
    ("hr", "Croatian"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("nl", "Dutch"),
    ("et", "Estonian"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("de", "German"),
    ("el", "Greek"),
    ("hu", "Hungarian"),
    ("ga", "Irish"),
    ("it", "Italian"),
    ("lv", "Latvian"),
    ("lt", "Lithuanian"),
    ("mt", "Maltese"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("ro", "Romanian"),
    ("sk", "Slovak"),
    ("sl", "Slovenian"),
    ("es", "Spanish"),
    ("sv", "Swedish"),
    ("nb", "Norwegian"),
    ("nn", "Norwegian Nynorsk"),
    ("is", "Icelandic"),
    ("fo", "Faroese"),
    ("kl", "Greenlandic"),
    ("se", "Northern Sami"),
    ("uk", "Ukrainian"),
    ("sr", "Serbian"),
    ("bs", "Bosnian"),
    ("mk", "Macedonian"),
    ("sq", "Albanian"),
    ("ca", "Catalan"),
    ("eu", "Basque"),
    ("gl", "Galician"),
    ("cy", "Welsh"),
    ("lb", "Luxembourgish"),
    ("tr", "Turkish"),
    ("ru", "Russian"),
];

pub fn language_name(code: &str) -> Option<&'static str> {
    TARGET_LANGUAGES.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}

fn class(name: &std::ffi::CStr) -> Option<&'static AnyClass> {
    AnyClass::get(name)
}

pub fn nfc(text: &str) -> String {
    autoreleasepool(|_| NSString::from_str(text).precomposedStringWithCanonicalMapping().to_string())
}

pub fn lower(text: &str) -> String {
    nfc(text).to_lowercase()
}

pub fn strip_marks(text: &str) -> String {
    let folded = autoreleasepool(|_| {
        let s = NSString::from_str(text);
        let options = NSStringCompareOptions::CaseInsensitiveSearch | NSStringCompareOptions::DiacriticInsensitiveSearch | NSStringCompareOptions::WidthInsensitiveSearch;
        s.stringByFoldingWithOptions_locale(options, None).to_string()
    });
    let mut out = String::with_capacity(folded.len());
    for c in folded.chars() {
        match c {
            'æ' => out.push_str("ae"),
            'ø' => out.push('o'),
            'œ' => out.push_str("oe"),
            'ð' => out.push('d'),
            'þ' => out.push_str("th"),
            'ß' => out.push_str("ss"),
            'ł' => out.push('l'),
            'đ' => out.push('d'),
            'ŋ' => out.push('n'),
            'ŧ' => out.push('t'),
            'ı' => out.push('i'),
            _ => out.extend(c.to_lowercase()),
        }
    }
    out
}

pub fn spelled_out(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in lower(text).chars() {
        match c {
            'ä' | 'æ' => out.push_str("ae"),
            'ö' | 'ø' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'å' => out.push_str("aa"),
            _ => out.push(c),
        }
    }
    strip_marks(&out)
}

pub fn fallback_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

thread_local! {
    static TOKENIZER: std::cell::RefCell<Option<Retained<AnyObject>>> = const { std::cell::RefCell::new(None) };
}

pub fn words(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let Some(cls) = class(c"NLTokenizer") else { return fallback_words(text) };
    autoreleasepool(|_| unsafe {
        let ns = NSString::from_str(text);
        let tok = TOKENIZER.with(|t| {
            let mut t = t.borrow_mut();
            if t.is_none() {
                let alloc: Allocated<AnyObject> = msg_send![cls, alloc];
                *t = msg_send![alloc, initWithUnit: 0isize];
            }
            t.clone()
        });
        let Some(tok) = tok else { return fallback_words(text) };
        let _: () = msg_send![&*tok, setString: &*ns];
        let ranges: Option<Retained<NSArray<NSValue>>> = msg_send![&*tok, tokensForRange: NSRange::new(0, ns.length())];
        let Some(ranges) = ranges else { return fallback_words(text) };
        let mut out = Vec::with_capacity(ranges.count());
        for v in ranges.iter() {
            if let Some(r) = v.get_range() {
                let w = ns.substringWithRange(r).to_string();
                if w.chars().any(char::is_alphanumeric) {
                    out.push(w);
                }
            }
        }
        out
    })
}

const RECOGNIZED: [&str; 33] = ["en", "bg", "hr", "cs", "da", "nl", "fi", "fr", "de", "el", "hu", "it", "pl", "pt", "ro", "sk", "es", "sv", "nb", "is", "uk", "ru", "tr", "ca", "lt", "lv", "et", "sl", "sr", "mk", "sq", "cy", "nn"];

thread_local! {
    static RECOGNIZER: std::cell::RefCell<Option<Retained<AnyObject>>> = const { std::cell::RefCell::new(None) };
}

pub const DETECT_CHARS: usize = 4000;

fn sample(text: &str) -> &str {
    match text.char_indices().nth(DETECT_CHARS) {
        Some((i, _)) => &text[..i],
        None => text,
    }
}

pub fn recognizer_language(text: &str) -> Option<String> {
    let cls = class(c"NLLanguageRecognizer")?;
    RECOGNIZER.with(|slot| {
        let mut slot = slot.borrow_mut();
        autoreleasepool(|_| unsafe {
            if slot.is_none() {
                let rec: Option<Retained<AnyObject>> = msg_send![cls, new];
                let rec = rec?;
                let codes: Vec<Retained<NSString>> = RECOGNIZED.iter().map(|c| NSString::from_str(c)).collect();
                let refs: Vec<&NSString> = codes.iter().map(|c| &**c).collect();
                let list = NSArray::from_slice(&refs);
                let _: () = msg_send![&*rec, setLanguageConstraints: &*list];
                *slot = Some(rec);
            }
            let rec = slot.as_ref()?;
            let _: () = msg_send![&**rec, reset];
            let ns = NSString::from_str(sample(text));
            let _: () = msg_send![&**rec, processString: &*ns];
            let lang: Option<Retained<NSString>> = msg_send![&**rec, dominantLanguage];
            let code = lang?.to_string();
            Some(if code == "no" { "nb".into() } else { code })
        })
    })
}

const FAROESE_WORDS: [&str; 14] = ["ikki", "eg", "tað", "hetta", "hesin", "hesi", "eri", "vit", "mær", "tær", "eisini", "kanska", "nakað", "sjálvur"];
const SAMI_WORDS: [&str; 14] = ["lea", "leat", "lean", "dát", "dál", "maid", "sáhttá", "livččii", "galgá", "dahje", "muhto", "giitu", "boahtte", "go"];
const SAMI_LETTERS: &str = "áčđŋšŧž";
const GREENLANDIC_LETTERS: &str = "aefgijklmnopqrstuv";

pub fn cue_language(text: &str) -> Option<&'static str> {
    let lower = lower(text);
    let ws = fallback_words(&lower);
    if ws.is_empty() {
        return None;
    }
    let has = |c: char| lower.contains(c);
    let sami_words = ws.iter().filter(|w| SAMI_WORDS.contains(&w.as_str())).collect::<std::collections::BTreeSet<_>>().len();
    let icelandic = has('þ') || has('é') || has('ö') || ws.iter().any(|w| matches!(w.as_str(), "ekki" | "það" | "ég" | "þú" | "mig" | "hún"));
    let czech = has('ě') || has('ř') || has('ů');
    let only_sami_marks = lower.chars().filter(|c| c.is_alphabetic() && !c.is_ascii()).all(|c| SAMI_LETTERS.contains(c));
    let sami_pairs = ws.iter().filter(|w| w.contains("oa") || w.contains("ea") || w.contains("uo")).count();
    if has('ŋ') || has('ŧ') || (has('đ') && has('á') && sami_words >= 2) || (has('á') && !czech && !icelandic && !has('ð') && (sami_words >= 3 || (only_sami_marks && sami_words + sami_pairs >= 3))) {
        return Some("se");
    }
    let faroese = ws.iter().filter(|w| FAROESE_WORDS.contains(&w.as_str())).count();
    if has('ð') && !icelandic && (has('ø') || faroese >= 2) {
        return Some("fo");
    }
    let letters: Vec<char> = lower.chars().filter(|c| c.is_alphabetic()).collect();
    let native = letters.iter().filter(|c| GREENLANDIC_LETTERS.contains(**c)).count();
    let q_words = ws.iter().filter(|w| {
        let chars: Vec<char> = w.chars().collect();
        chars.iter().enumerate().any(|(i, c)| *c == 'q' && chars.get(i + 1) != Some(&'u'))
    }).count();
    if ws.len() >= 2 && native * 10 >= letters.len() * 9 && q_words >= 2 && q_words * 4 >= ws.len() {
        return Some("kl");
    }
    None
}

pub fn language(text: &str) -> Option<String> {
    if let Some(cue) = cue_language(text) {
        return Some(cue.to_string());
    }
    recognizer_language(text)
}

pub fn pdf_pages(path: &Path) -> Option<Vec<String>> {
    let cls = class(c"PDFDocument")?;
    autoreleasepool(|_| unsafe {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let alloc: Allocated<AnyObject> = msg_send![cls, alloc];
        let doc: Option<Retained<AnyObject>> = msg_send![alloc, initWithURL: &*url];
        let doc = doc?;
        let count: usize = msg_send![&*doc, pageCount];
        let mut pages = Vec::with_capacity(count);
        for i in 0..count {
            let page: Option<Retained<AnyObject>> = msg_send![&*doc, pageAtIndex: i];
            let text = page.and_then(|p| {
                let s: Option<Retained<NSString>> = msg_send![&*p, string];
                s.map(|s| s.to_string())
            });
            pages.push(text.unwrap_or_default());
        }
        Some(pages)
    })
}

pub fn document_text(path: &Path) -> Option<String> {
    let cls = class(c"NSAttributedString")?;
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let kind = match ext.as_str() {
        "docx" => "NSOfficeOpenXML",
        "doc" => "NSDocFormat",
        "rtf" => "NSRTF",
        "rtfd" => "NSRTFD",
        "odt" => "NSOpenDocument",
        _ => return None,
    };
    autoreleasepool(|_| unsafe {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let key = NSString::from_str("DocumentType");
        let value = NSString::from_str(kind);
        let options = NSDictionary::<NSString, AnyObject>::from_slices(&[&*key], &[&*value as &AnyObject]);
        let alloc: Allocated<AnyObject> = msg_send![cls, alloc];
        let attrs: *mut *mut AnyObject = std::ptr::null_mut();
        let error: *mut *mut NSError = std::ptr::null_mut();
        let doc: Option<Retained<AnyObject>> = msg_send![alloc, initWithURL: &*url, options: &*options, documentAttributes: attrs, error: error];
        let s: Option<Retained<NSString>> = msg_send![&*doc?, string];
        let text = s?.to_string();
        (!text.trim().is_empty()).then_some(text)
    })
}

fn ns_list(items: &[String]) -> Retained<NSArray<NSString>> {
    let codes: Vec<Retained<NSString>> = items.iter().map(|c| NSString::from_str(c)).collect();
    let refs: Vec<&NSString> = codes.iter().map(|c| &**c).collect();
    NSArray::from_slice(&refs)
}

pub fn vision_languages() -> Vec<String> {
    let Some(cls) = class(c"VNRecognizeTextRequest") else { return Vec::new() };
    autoreleasepool(|_| unsafe {
        let req: Option<Retained<AnyObject>> = msg_send![cls, new];
        let Some(req) = req else { return Vec::new() };
        let _: () = msg_send![&*req, setRecognitionLevel: 0isize];
        let error: *mut *mut NSError = std::ptr::null_mut();
        let list: Option<Retained<NSArray<NSString>>> = msg_send![&*req, supportedRecognitionLanguagesAndReturnError: error];
        list.map(|l| l.iter().map(|s| s.to_string()).collect()).unwrap_or_default()
    })
}

pub fn ocr_hints(supported: &[String], wanted: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for w in wanted {
        if let Some(s) = supported.iter().find(|s| s.as_str() == *w || s.split(['-', '_']).next() == Some(w)) {
            if !out.contains(s) {
                out.push(s.clone());
            }
        }
    }
    out
}

pub fn full_ocr_languages(supported: &[String]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = TARGET_LANGUAGES.iter().filter(|(c, _)| !ocr_hints(supported, &[c]).is_empty() || (*c == "nb" && !ocr_hints(supported, &["no"]).is_empty())).map(|(_, n)| *n).collect();
    out.dedup();
    out
}

pub fn ocr(path: &Path, hints: &[String]) -> Option<String> {
    let handler_cls = class(c"VNImageRequestHandler")?;
    autoreleasepool(|_| unsafe {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let options = NSDictionary::<NSString, AnyObject>::new();
        let alloc: Allocated<AnyObject> = msg_send![handler_cls, alloc];
        let handler: Option<Retained<AnyObject>> = msg_send![alloc, initWithURL: &*url, options: &*options];
        let handler = handler?;
        recognize(&handler, hints)
    })
}

pub fn ocr_image(image: *const std::ffi::c_void, hints: &[String]) -> Option<String> {
    if image.is_null() {
        return None;
    }
    let handler_cls = class(c"VNImageRequestHandler")?;
    autoreleasepool(|_| unsafe {
        let options = NSDictionary::<NSString, AnyObject>::new();
        let alloc: Allocated<AnyObject> = msg_send![handler_cls, alloc];
        let handler: Option<Retained<AnyObject>> = msg_send![alloc, initWithCGImage: image, options: &*options];
        let handler = handler?;
        recognize(&handler, hints)
    })
}

unsafe fn recognize(handler: &AnyObject, hints: &[String]) -> Option<String> {
    let req_cls = class(c"VNRecognizeTextRequest")?;
    unsafe {
        let req: Option<Retained<AnyObject>> = msg_send![req_cls, new];
        let req = req?;
        let _: () = msg_send![&*req, setRecognitionLevel: 0isize];
        let _: () = msg_send![&*req, setUsesLanguageCorrection: Bool::YES];
        if !hints.is_empty() {
            let list = ns_list(hints);
            let _: () = msg_send![&*req, setRecognitionLanguages: &*list];
        }
        let reqs = NSArray::from_slice(&[&*req]);
        let error: *mut *mut NSError = std::ptr::null_mut();
        let ok: Bool = msg_send![handler, performRequests: &*reqs, error: error];
        if !ok.as_bool() {
            return None;
        }
        let results: Option<Retained<NSArray<AnyObject>>> = msg_send![&*req, results];
        let mut lines = Vec::new();
        for obs in results?.iter() {
            let top: Option<Retained<NSArray<AnyObject>>> = msg_send![&*obs, topCandidates: 1usize];
            if let Some(first) = top.and_then(|t| t.firstObject()) {
                let s: Option<Retained<NSString>> = msg_send![&*first, string];
                if let Some(s) = s {
                    lines.push(s.to_string());
                }
            }
        }
        let text = lines.join("\n");
        (!text.trim().is_empty()).then_some(text)
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    w: f64,
    h: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

unsafe impl objc2::Encode for Size {
    const ENCODING: objc2::Encoding = objc2::Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}

unsafe impl objc2::Encode for Rect {
    const ENCODING: objc2::Encoding = objc2::Encoding::Struct("CGRect", &[objc2::Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]), Size::ENCODING]);
}

unsafe impl objc2::RefEncode for Rect {
    const ENCODING_REF: objc2::Encoding = objc2::Encoding::Pointer(&<Rect as objc2::Encode>::ENCODING);
}

pub const PAGE_SCALE: f64 = 2.5;

pub fn pdf_page_image<R>(path: &Path, index: usize, use_image: &dyn Fn(*const std::ffi::c_void) -> Option<R>) -> Option<R> {
    let cls = class(c"PDFDocument")?;
    autoreleasepool(|_| unsafe {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let alloc: Allocated<AnyObject> = msg_send![cls, alloc];
        let doc: Option<Retained<AnyObject>> = msg_send![alloc, initWithURL: &*url];
        let doc = doc?;
        let page: Option<Retained<AnyObject>> = msg_send![&*doc, pageAtIndex: index];
        let page = page?;
        let bounds: Rect = msg_send![&*page, boundsForBox: 1isize];
        if bounds.w <= 0.0 || bounds.h <= 0.0 {
            return None;
        }
        let size = Size { w: (bounds.w * PAGE_SCALE).min(6000.0), h: (bounds.h * PAGE_SCALE).min(6000.0) };
        let image: Option<Retained<AnyObject>> = msg_send![&*page, thumbnailOfSize: size, forBox: 1isize];
        let image = image?;
        let mut proposed = Rect { x: 0.0, y: 0.0, w: size.w, h: size.h };
        let cg: *const std::ffi::c_void = msg_send![&*image, CGImageForProposedRect: &mut proposed, context: std::ptr::null::<AnyObject>(), hints: std::ptr::null::<AnyObject>()];
        use_image(cg)
    })
}

pub fn local_date(unix: u64) -> String {
    let Some(fmt_cls) = class(c"NSDateFormatter") else { return unix.to_string() };
    let Some(date_cls) = class(c"NSDate") else { return unix.to_string() };
    autoreleasepool(|_| unsafe {
        let fmt: Option<Retained<AnyObject>> = msg_send![fmt_cls, new];
        let Some(fmt) = fmt else { return unix.to_string() };
        let _: () = msg_send![&*fmt, setDateStyle: 2usize];
        let _: () = msg_send![&*fmt, setTimeStyle: 0usize];
        let date: Option<Retained<AnyObject>> = msg_send![date_cls, dateWithTimeIntervalSince1970: unix as f64];
        let Some(date) = date else { return unix.to_string() };
        let s: Option<Retained<NSString>> = msg_send![&*fmt, stringFromDate: &*date];
        s.map(|s| s.to_string()).unwrap_or_else(|| unix.to_string())
    })
}

fn formatted(unix: u64, setup: &dyn Fn(&AnyObject)) -> String {
    let Some(fmt_cls) = class(c"NSDateFormatter") else { return unix.to_string() };
    let Some(date_cls) = class(c"NSDate") else { return unix.to_string() };
    autoreleasepool(|_| unsafe {
        let fmt: Option<Retained<AnyObject>> = msg_send![fmt_cls, new];
        let Some(fmt) = fmt else { return unix.to_string() };
        setup(&fmt);
        let date: Option<Retained<AnyObject>> = msg_send![date_cls, dateWithTimeIntervalSince1970: unix as f64];
        let Some(date) = date else { return unix.to_string() };
        let s: Option<Retained<NSString>> = msg_send![&*fmt, stringFromDate: &*date];
        s.map(|s| s.to_string()).unwrap_or_else(|| unix.to_string())
    })
}

pub fn local_time(unix: u64) -> String {
    formatted(unix, &|f| unsafe {
        let _: () = msg_send![f, setDateStyle: 0usize];
        let _: () = msg_send![f, setTimeStyle: 1usize];
    })
}

pub fn local_day(unix: u64) -> String {
    formatted(unix, &|f| unsafe {
        let _: () = msg_send![f, setDateStyle: 2usize];
        let _: () = msg_send![f, setTimeStyle: 0usize];
        let _: () = msg_send![f, setDoesRelativeDateFormatting: Bool::YES];
    })
}

pub fn local_moment(unix: u64) -> String {
    format!("{} at {}", local_day(unix), local_time(unix))
}

pub fn local_month(unix: u64) -> String {
    formatted(unix, &|f| unsafe {
        let template = NSString::from_str("MMM");
        let _: () = msg_send![f, setLocalizedDateFormatFromTemplate: &*template];
    })
}

pub fn local_number(n: u64) -> String {
    let Some(cls) = class(c"NSNumberFormatter") else { return crate::writing::grouped(n) };
    autoreleasepool(|_| unsafe {
        let fmt: Option<Retained<AnyObject>> = msg_send![cls, new];
        let Some(fmt) = fmt else { return crate::writing::grouped(n) };
        let _: () = msg_send![&*fmt, setNumberStyle: 1usize];
        let num = objc2_foundation::NSNumber::new_u64(n);
        let s: Option<Retained<NSString>> = msg_send![&*fmt, stringFromNumber: &*num];
        s.map(|s| s.to_string()).unwrap_or_else(|| crate::writing::grouped(n))
    })
}

pub fn app_icon_png(app: &Path, size: f64) -> Option<Vec<u8>> {
    let ws_cls = class(c"NSWorkspace")?;
    let rep_cls = class(c"NSBitmapImageRep")?;
    autoreleasepool(|_| unsafe {
        let ws: Option<Retained<AnyObject>> = msg_send![ws_cls, sharedWorkspace];
        let ws = ws?;
        let icon: Option<Retained<AnyObject>> = msg_send![&*ws, iconForFile: &*NSString::from_str(&app.to_string_lossy())];
        let icon = icon?;
        let _: () = msg_send![&*icon, setSize: objc2_foundation::NSSize::new(size, size)];
        let tiff: Option<Retained<objc2_foundation::NSData>> = msg_send![&*icon, TIFFRepresentation];
        let rep: Option<Retained<AnyObject>> = msg_send![rep_cls, imageRepWithData: &*tiff?];
        let props = NSDictionary::<NSString, AnyObject>::new();
        let png: Option<Retained<objc2_foundation::NSData>> = msg_send![&*rep?, representationUsingType: 4usize, properties: &*props];
        Some(png?.to_vec())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_normalized_and_folded_for_every_script() {
        assert_eq!(nfc("Zu\u{308}rich"), "Zürich");
        assert_eq!(lower("ÅRHUS"), "århus");
        assert_eq!(strip_marks("Zürich Ærø Þórshöfn Łódź Kraków"), "zurich aero thorshofn lodz krakow");
        assert_eq!(strip_marks("Ελληνικά Україна"), "ελληνικα украіна");
        assert_eq!(spelled_out("Zürich Göteborg Ærø"), "zuerich goeteborg aeroe");
    }

    #[test]
    fn words_come_from_the_system_tokenizer() {
        assert_eq!(words("Das ist schön, oder?"), vec!["Das", "ist", "schön", "oder"]);
        assert_eq!(words("Привіт, як справи?"), vec!["Привіт", "як", "справи"]);
        assert!(words("   ").is_empty());
        assert_eq!(fallback_words("a-b c"), vec!["a", "b", "c"]);
    }

    #[test]
    fn languages_are_detected_across_europe_and_the_nordics() {
        let cases = [
            ("en", "I will send the slides to the whole team before the meeting on Friday morning."),
            ("de", "Ich schicke dir die Unterlagen morgen früh, bevor wir uns im Büro treffen."),
            ("fr", "Je t'envoie les documents demain matin avant notre réunion au bureau."),
            ("pl", "Wyślę ci dokumenty jutro rano, zanim spotkamy się w biurze."),
            ("el", "Θα σου στείλω τα έγγραφα αύριο το πρωί πριν από τη συνάντηση."),
            ("cs", "Pošlu ti dokumenty zítra ráno, než se sejdeme v kanceláři."),
            ("sv", "Jag skickar dokumenten till dig i morgon bitti innan vi ses på kontoret."),
            ("uk", "Я надішлю тобі документи завтра вранці, перш ніж ми зустрінемося в офісі."),
            ("da", "Jeg sender dig dokumenterne i morgen tidlig, før vi mødes på kontoret."),
            ("nb", "Jeg sender deg dokumentene i morgen tidlig før vi møtes på kontoret i byen."),
            ("fi", "Lähetän sinulle asiakirjat huomenna aamulla ennen kuin tapaamme toimistolla."),
            ("is", "Ég sendi þér skjölin á morgun áður en við hittumst á skrifstofunni."),
        ];
        for (code, text) in cases {
            assert_eq!(language(text).as_deref(), Some(code), "{text}");
        }
    }

    #[test]
    fn small_nordic_languages_are_found_by_their_letters_and_words() {
        assert_eq!(cue_language("Eg eri ikki heima í dag, men vit síggjast í morgin við húsið og tað er gott."), Some("fo"));
        assert_eq!(cue_language("Mun boađán ihttin, ja don sáhtát boahtit maid. Dát lea buorre."), Some("se"));
        assert_eq!(cue_language("Mun lean vuolgime ruovttoluotta. Giitu go veahkehit, oaidnaleapmái boahtte vahkus."), Some("se"));
        assert_eq!(cue_language("Đây là bài hát mà tôi đã nghe nhiều lần. Cám ơn bạn đã đến."), None);
        assert_eq!(cue_language("Hyvää huomenta, menemme huomenna mökille ja saunomme illalla."), None);
        assert_eq!(cue_language("Mañana voy a la playa con mi hermano, está muy cerca."), None);
        assert_eq!(cue_language("Ullumi angalaarusaarpunga qimmiullu nuannaarpoq aallaaniarnissamut piareersarpunga"), Some("kl"));
        assert_eq!(cue_language("Ég sendi þér skjölin á morgun."), None);
        assert_eq!(cue_language("Hann fer til Akureyrar og kemur heim á morgun með bróður sínum."), None);
        assert_eq!(cue_language("Í dag fer hann til Reykjavíkur með konunni sinni og börnunum."), None);
        assert_eq!(cue_language("Đurđa je kupila čokoladu i šećer, a Željko je došao kući."), None);
        assert_eq!(cue_language("Đorđe živi u Beogradu, ali često putuje u Niš i Zagreb."), None);
        assert_eq!(cue_language("Lentokonesuihkuturbiinimoottoriapumekaanikkoaliupseerioppilas saapuu huomenna aamulla Tampereelle"), None);
        assert_eq!(cue_language("Rindfleischetikettierungsueberwachungsaufgabenuebertragungsgesetz wurde gestern aufgehoben"), None);
        assert_eq!(cue_language("Přijdu zítra ráno, máme schůzku v kanceláři."), None);
        assert_eq!(cue_language("Kérem, hogy holnap reggel hívjon fel."), None);
        assert_eq!(cue_language("Hans aallarpoq Danmarkimut qimmeqarlunilu qaqqamut ingerlavoq."), Some("kl"));
        assert_eq!(cue_language("Ég mun fara á morgun, hún mun koma og þú mun sjá það."), None);
        assert_eq!(cue_language("Don Pedro y don Juan hablaron con don Luis sobre la casa."), None);
        assert_eq!(cue_language("Ein quasi qualitativer Quarkkuchen aus Quedlinburg"), None);
        assert_eq!(cue_language("I will be home soon."), None);
        assert_eq!(cue_language(""), None);
    }

    #[test]
    fn ocr_hints_use_what_vision_supports() {
        let supported = vec!["en-US".to_string(), "de-DE".to_string(), "fr-FR".to_string(), "uk-UA".to_string()];
        assert_eq!(ocr_hints(&supported, &["de", "is", "en"]), vec!["de-DE".to_string(), "en-US".to_string()]);
        assert!(full_ocr_languages(&supported).contains(&"Ukrainian"));
        assert!(!full_ocr_languages(&supported).contains(&"Icelandic"));
        assert_eq!(language_name("fo"), Some("Faroese"));
    }

    #[test]
    fn dates_and_numbers_follow_the_mac() {
        assert!(!local_date(1_764_720_000).is_empty());
        assert!(local_number(1234567).chars().filter(|c| c.is_ascii_digit()).count() == 7);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        assert!(!local_time(now).is_empty() && local_time(now).chars().any(|c| c.is_ascii_digit()));
        assert_ne!(local_day(now), local_date(now), "today reads as a word, not a date");
        assert!(local_moment(now).starts_with(&local_day(now)));
        assert!(!local_month(1_764_720_000).is_empty() && !local_month(1_764_720_000).chars().any(|c| c.is_ascii_digit()));
    }
}
