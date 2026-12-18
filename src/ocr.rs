use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Result, bail};
use objc2::msg_send;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSData, NSString};

use crate::apple;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Model {
    pub name: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    pub bundled: bool,
}

pub const ICELANDIC: Model = Model { name: "Icelandic", file: "isl.traineddata", url: "https://raw.githubusercontent.com/tesseract-ocr/tessdata_best/main/isl.traineddata", bytes: 9_486_436, bundled: true };
pub const FAROESE: Model = Model { name: "Faroese", file: "fao.traineddata", url: "https://raw.githubusercontent.com/tesseract-ocr/tessdata_best/main/fao.traineddata", bytes: 10_030_003, bundled: true };
pub const LATIN: Model = Model { name: "Latin script", file: "Latin.traineddata", url: "https://raw.githubusercontent.com/tesseract-ocr/tessdata_best/main/script/Latin.traineddata", bytes: 101_402_885, bundled: true };

pub const TESSERACT_ONLY: [(&str, Model); 4] = [("is", ICELANDIC), ("fo", FAROESE), ("kl", LATIN), ("se", LATIN)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Vision,
    Tesseract,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub hints: Vec<String>,
    pub models: Vec<String>,
    pub languages: Vec<String>,
}

fn resources() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let contents = exe.parent()?.parent()?.to_path_buf();
    (contents.file_name()? == "Contents").then(|| contents.join("Resources/ocr"))
}

#[cfg(not(test))]
fn vendor() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().skip(1).take(5).map(|d| d.join("vendor/ocr")).find(|d| d.is_dir())
}

#[cfg(test)]
fn vendor() -> Option<PathBuf> {
    Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/ocr"))
}

pub fn binary() -> Option<PathBuf> {
    [resources().map(|r| r.join("tesseract")), vendor().map(|v| v.join("bin/tesseract"))].into_iter().flatten().find(|p| p.is_file())
}

pub fn bundled_dir() -> Option<PathBuf> {
    [resources().map(|r| r.join("tessdata")), vendor().map(|v| v.join("tessdata"))].into_iter().flatten().find(|p| p.is_dir())
}

pub fn downloaded_dir(data: &Path) -> PathBuf {
    data.join("ocr/tessdata")
}

pub fn has(data: &Path, model: &Model) -> bool {
    downloaded_dir(data).join(model.file).is_file() || bundled_dir().is_some_and(|d| d.join(model.file).is_file())
}

pub fn needed(languages: &[String]) -> Vec<Model> {
    let mut out: Vec<Model> = Vec::new();
    for l in languages {
        if let Some((_, m)) = TESSERACT_ONLY.iter().find(|(c, _)| c == l)
            && !out.contains(m)
        {
            out.push(*m);
        }
    }
    out
}

pub fn missing(data: &Path, languages: &[String]) -> Vec<Model> {
    needed(languages).into_iter().filter(|m| !has(data, m)).collect()
}

pub fn fetch(data: &Path, model: &Model, progress: &dyn Fn(f32)) -> Result<()> {
    let dir = downloaded_dir(data);
    std::fs::create_dir_all(&dir)?;
    let part = dir.join(format!("{}.part", model.file));
    crate::setup::download(model.url, &part, progress)?;
    let got = std::fs::metadata(&part)?.len();
    if got != model.bytes {
        std::fs::remove_file(&part).ok();
        bail!("The {} text model did not download completely. Try again.", model.name);
    }
    std::fs::rename(part, dir.join(model.file))?;
    Ok(())
}

pub fn mac_languages() -> Vec<String> {
    let Some(cls) = objc2::runtime::AnyClass::get(c"NSLocale") else { return Vec::new() };
    autoreleasepool(|_| unsafe {
        let list: Option<Retained<NSArray<NSString>>> = msg_send![cls, preferredLanguages];
        list.map(|l| l.iter().filter_map(|s| s.to_string().split(['-', '_']).next().map(str::to_lowercase)).collect()).unwrap_or_default()
    })
}

pub fn user_languages(data: &Path) -> Vec<String> {
    let mut out: Vec<String> = mac_languages();
    for (_, pieces) in crate::writing::all_pieces(data) {
        out.extend(pieces.into_iter().filter_map(|p| p.language));
    }
    out.sort();
    out.dedup();
    out
}

pub fn plan_for(data: &Path, languages: &[String]) -> Plan {
    let supported = apple::vision_languages();
    let mut wanted: Vec<&str> = languages.iter().map(String::as_str).collect();
    wanted.extend(apple::TARGET_LANGUAGES.iter().map(|(c, _)| *c));
    let mut found: Vec<Model> = needed(languages).into_iter().filter(|m| has(data, m)).collect();
    found.sort_by_key(|m| *m != LATIN);
    let models = found.into_iter().map(|m| m.file.trim_end_matches(".traineddata").to_string()).collect();
    Plan { hints: apple::ocr_hints(&supported, &wanted), models, languages: languages.to_vec() }
}

pub fn plan(data: &Path) -> Plan {
    static LAST: std::sync::Mutex<Option<(PathBuf, std::time::Instant, Plan)>> = std::sync::Mutex::new(None);
    if let Ok(last) = LAST.lock()
        && let Some((at, when, plan)) = last.as_ref()
        && at == data
        && when.elapsed() < std::time::Duration::from_secs(60)
    {
        return plan.clone();
    }
    let fresh = plan_for(data, &user_languages(data));
    if let Ok(mut last) = LAST.lock() {
        *last = Some((data.to_path_buf(), std::time::Instant::now(), fresh.clone()));
    }
    fresh
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGImageGetWidth(image: *const std::ffi::c_void) -> usize;
    fn CGImageGetHeight(image: *const std::ffi::c_void) -> usize;
    fn CGColorSpaceCreateDeviceGray() -> *mut std::ffi::c_void;
    fn CGColorSpaceRelease(space: *mut std::ffi::c_void);
    fn CGBitmapContextCreate(data: *mut u8, width: usize, height: usize, bits: usize, row: usize, space: *mut std::ffi::c_void, info: u32) -> *mut std::ffi::c_void;
    fn CGContextSetGrayFillColor(ctx: *mut std::ffi::c_void, gray: f64, alpha: f64);
    fn CGContextFillRect(ctx: *mut std::ffi::c_void, rect: CGRect);
    fn CGContextDrawImage(ctx: *mut std::ffi::c_void, rect: CGRect, image: *const std::ffi::c_void);
    fn CGContextRelease(ctx: *mut std::ffi::c_void);
    fn CGBitmapContextCreateImage(ctx: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn CGImageRelease(image: *mut std::ffi::c_void);
}

pub fn warm_up() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::Builder::new().name("slf-vision-warm-up".into()).spawn(|| {
            let (w, h) = (96usize, 32usize);
            let mut pixels = vec![255u8; w * h];
            for y in 12..20 {
                for x in 10..86 {
                    if (x / 6) % 2 == 0 {
                        pixels[y * w + x] = 0;
                    }
                }
            }
            unsafe {
                let space = CGColorSpaceCreateDeviceGray();
                let ctx = CGBitmapContextCreate(pixels.as_mut_ptr(), w, h, 8, w, space, 0);
                CGColorSpaceRelease(space);
                if ctx.is_null() {
                    return;
                }
                let image = CGBitmapContextCreateImage(ctx);
                CGContextRelease(ctx);
                if !image.is_null() {
                    apple::ocr_image(image, &[]);
                    CGImageRelease(image);
                }
            }
        }).ok();
    });
}

pub fn gray(image: *const std::ffi::c_void) -> Option<Vec<u8>> {
    if image.is_null() {
        return None;
    }
    unsafe {
        let (w, h) = (CGImageGetWidth(image), CGImageGetHeight(image));
        if w == 0 || h == 0 || w.saturating_mul(h) > 400_000_000 {
            return None;
        }
        let mut pixels = vec![255u8; w * h];
        let space = CGColorSpaceCreateDeviceGray();
        let ctx = CGBitmapContextCreate(pixels.as_mut_ptr(), w, h, 8, w, space, 0);
        CGColorSpaceRelease(space);
        if ctx.is_null() {
            return None;
        }
        let rect = CGRect { x: 0.0, y: 0.0, w: w as f64, h: h as f64 };
        CGContextSetGrayFillColor(ctx, 1.0, 1.0);
        CGContextFillRect(ctx, rect);
        CGContextDrawImage(ctx, rect, image);
        CGContextRelease(ctx);
        let mut out = format!("P5\n{w} {h}\n255\n").into_bytes();
        out.extend_from_slice(&pixels);
        Some(out)
    }
}

pub fn pnm(path: &Path) -> Option<Vec<u8>> {
    let cls = objc2::runtime::AnyClass::get(c"NSBitmapImageRep")?;
    autoreleasepool(|_| unsafe {
        let bytes = std::fs::read(path).ok()?;
        let data = NSData::with_bytes(&bytes);
        let rep: Option<Retained<AnyObject>> = msg_send![cls, imageRepWithData: &*data];
        let rep = rep?;
        let image: *const std::ffi::c_void = msg_send![&*rep, CGImage];
        gray(image)
    })
}

fn tessdata(data: &Path, models: &[String]) -> Option<PathBuf> {
    let bundled = bundled_dir();
    let downloaded = downloaded_dir(data);
    let all_bundled = bundled.as_ref().is_some_and(|b| models.iter().all(|m| b.join(format!("{m}.traineddata")).is_file()));
    if all_bundled {
        return bundled;
    }
    std::fs::create_dir_all(&downloaded).ok()?;
    for m in models {
        let file = format!("{m}.traineddata");
        let here = downloaded.join(&file);
        if !here.exists()
            && let Some(b) = &bundled
        {
            std::os::unix::fs::symlink(b.join(&file), &here).ok();
        }
    }
    models.iter().all(|m| downloaded.join(format!("{m}.traineddata")).exists()).then_some(downloaded)
}

pub fn tesseract(data: &Path, image: &[u8], models: &[String]) -> Option<String> {
    if models.is_empty() {
        return None;
    }
    let bin = binary()?;
    let dir = tessdata(data, models)?;
    let mut child = Command::new(bin)
        .arg("stdin")
        .arg("stdout")
        .arg("--tessdata-dir")
        .arg(&dir)
        .arg("-l")
        .arg(models.join("+"))
        .arg("--psm")
        .arg("3")
        .env("OMP_THREAD_LIMIT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let feed = image.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&feed));
    let out = child.wait_with_output().ok()?;
    writer.join().ok()?.ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).replace('\u{c}', "").trim().to_string();
    (!text.is_empty()).then_some(text)
}

pub fn read_image(data: &Path, path: &Path, plan: &Plan) -> Option<(String, Engine)> {
    if !plan.models.is_empty()
        && let Some(text) = pnm(path).and_then(|b| tesseract(data, &b, &plan.models))
    {
        let lang = apple::language(&text);
        if lang.is_some_and(|l| TESSERACT_ONLY.iter().any(|(c, _)| *c == l)) {
            return Some((text, Engine::Tesseract));
        }
    }
    if let Some(t) = apple::ocr(path, &plan.hints) {
        return Some((t, Engine::Vision));
    }
    let latin = [LATIN.file.trim_end_matches(".traineddata").to_string()];
    pnm(path).and_then(|b| tesseract(data, &b, &latin)).map(|t| (t, Engine::Tesseract))
}

pub fn read_pdf_page(data: &Path, path: &Path, index: usize, plan: &Plan) -> Option<(String, Engine)> {
    if !plan.models.is_empty()
        && let Some(text) = apple::pdf_page_image(path, index, &|img| gray(img)).and_then(|g| tesseract(data, &g, &plan.models))
        && apple::language(&text).is_some_and(|l| TESSERACT_ONLY.iter().any(|(c, _)| *c == l))
    {
        return Some((text, Engine::Tesseract));
    }
    apple::pdf_page_image(path, index, &|img| apple::ocr_image(img, &plan.hints)).map(|t| (t, Engine::Vision))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ocr")
    }

    #[test]
    fn only_icelandic_faroese_greenlandic_and_sami_need_tesseract() {
        let langs: Vec<String> = ["en", "de", "is", "se", "kl"].iter().map(|s| s.to_string()).collect();
        assert_eq!(needed(&langs), vec![ICELANDIC, LATIN]);
        assert!(needed(&["en".to_string(), "sv".to_string()]).is_empty());
        let data = std::env::temp_dir().join(format!("slf-ocr-missing-{}", std::process::id()));
        assert!(missing(&data, &["is".to_string(), "fo".to_string()]).is_empty());
        assert!(ICELANDIC.bundled && FAROESE.bundled && LATIN.bundled);
    }

    #[test]
    fn the_bundled_tesseract_reads_icelandic_and_faroese_letters_vision_drops() {
        let data = std::env::temp_dir().join(format!("slf-ocr-{}", std::process::id()));
        std::fs::remove_dir_all(&data).ok();
        assert!(binary().is_some(), "the Tesseract helper is missing");
        let is = plan_for(&data, &["is".to_string(), "en".to_string()]);
        assert_eq!(is.models, vec!["isl".to_string()]);
        let (text, engine) = read_image(&data, &fixtures().join("icelandic.png"), &is).unwrap();
        assert_eq!(engine, Engine::Tesseract);
        assert!(text.contains('þ') || text.contains('Þ'), "{text}");
        assert!(text.contains('ð'), "{text}");
        let fo = plan_for(&data, &["fo".to_string()]);
        let (text, engine) = read_image(&data, &fixtures().join("faroese.png"), &fo).unwrap();
        assert_eq!(engine, Engine::Tesseract);
        assert!(text.contains('ð') && text.contains('ø'), "{text}");
        let en = plan_for(&data, &["en".to_string()]);
        assert!(en.models.is_empty());
        let (_, engine) = read_image(&data, &fixtures().join("icelandic.png"), &en).unwrap();
        assert_eq!(engine, Engine::Vision);
        std::fs::remove_dir_all(&data).ok();
    }

    #[test]
    fn greenlandic_and_sami_are_read_with_the_latin_script_model() {
        let data = std::env::temp_dir().join(format!("slf-ocr-latin-{}", std::process::id()));
        std::fs::remove_dir_all(&data).ok();
        let kl = plan_for(&data, &["kl".to_string(), "en".to_string()]);
        assert_eq!(kl.models, vec!["Latin".to_string()]);
        let (text, engine) = read_image(&data, &fixtures().join("kl.png"), &kl).unwrap();
        assert_eq!(engine, Engine::Tesseract);
        assert!(text.contains("Qujanaq ikiorneqarama") && text.contains("nuannaarlunga"), "{text}");
        let se = plan_for(&data, &["se".to_string()]);
        let (text, engine) = read_image(&data, &fixtures().join("se.png"), &se).unwrap();
        assert_eq!(engine, Engine::Tesseract);
        assert!(text.contains("oaidnaleapmái") && text.contains("ruovttoluotta"), "{text}");
        let both = plan_for(&data, &["is".to_string(), "fo".to_string(), "kl".to_string(), "se".to_string(), "da".to_string()]);
        assert_eq!(both.models, vec!["Latin".to_string(), "isl".to_string(), "fao".to_string()]);
        for (file, want) in [("is.png", "is"), ("fo.png", "fo"), ("kl.png", "kl"), ("se.png", "se")] {
            let (text, engine) = read_image(&data, &fixtures().join(file), &both).unwrap();
            assert_eq!((engine, apple::language(&text).as_deref()), (Engine::Tesseract, Some(want)), "{file}: {text}");
        }
        let (_, engine) = read_image(&data, &fixtures().join("da.png"), &both).unwrap();
        assert_eq!(engine, Engine::Vision);
        std::fs::remove_dir_all(&data).ok();
    }

    #[test]
    fn scanned_pdf_pages_are_read_with_the_right_engine() {
        let data = std::env::temp_dir().join(format!("slf-ocr-pdf-{}", std::process::id()));
        std::fs::remove_dir_all(&data).ok();
        let pdf = fixtures().join("scanned.pdf");
        assert_eq!(apple::pdf_pages(&pdf).unwrap().iter().map(|p| p.trim().len()).sum::<usize>(), 0);
        let (text, engine) = read_pdf_page(&data, &pdf, 0, &plan_for(&data, &["en".to_string()])).unwrap();
        assert_eq!(engine, Engine::Vision);
        assert!(text.contains("Tórshavnar") || text.contains("Torshavnar"), "{text}");
        let (text, engine) = read_pdf_page(&data, &pdf, 0, &plan_for(&data, &["fo".to_string()])).unwrap();
        assert_eq!(engine, Engine::Tesseract);
        assert!(text.contains("veðri") && text.contains("Føroya"), "{text}");
        assert!(read_pdf_page(&data, &pdf, 5, &Plan::default()).is_none());
        std::fs::remove_dir_all(&data).ok();
    }

    #[test]
    fn images_become_gray_pixmaps_tesseract_can_read() {
        let pgm = pnm(&fixtures().join("faroese.png")).unwrap();
        assert!(pgm.starts_with(b"P5\n1400 400\n255\n"));
        assert_eq!(pgm.len(), "P5\n1400 400\n255\n".len() + 1400 * 400);
        assert!(pgm[20..].iter().any(|p| *p < 64) && pgm[20..].iter().any(|p| *p > 200));
        assert!(pnm(Path::new("/nope.png")).is_none());
    }
}
