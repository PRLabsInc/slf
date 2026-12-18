use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Result, bail};
use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::{Allocated, Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2_foundation::{NSError, NSString, NSURL};

use crate::apple;
use crate::writing::{self, Access, Piece};

#[link(name = "Speech", kind = "framework")]
unsafe extern "C" {}


pub const EXTENSIONS: [&str; 2] = ["m4a", "qta"];
pub const SPEECH_KEY: &str = "NSSpeechRecognitionUsageDescription";
pub const SPEECH_URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_SpeechRecognition";

pub const COHERE_LICENSE: &str = "Apache-2.0";
pub const COHERE_TRANSCRIBE_2_MLX: &str = "mlx-community/cohere-transcribe-2.0-6bit";
pub const COHERE_TRANSCRIBE_2_NANO_MLX: &str = "mlx-community/cohere-transcribe-2.0-nano-bf16";
pub const COHERE_TRANSCRIBE_2_HF: &str = "CohereLabs/cohere-transcribe-2.0";
pub const COHERE_TRANSCRIBE_2_NANO_HF: &str = "CohereLabs/cohere-transcribe-2.0-nano";

pub fn pick_cohere_model(_mac: &crate::setup::Mac) -> (&'static str, &'static str) {
    (COHERE_TRANSCRIBE_2_NANO_MLX, COHERE_TRANSCRIBE_2_NANO_HF)
}

static COHERE_WORKER: std::sync::Mutex<Option<(crate::train::Worker, String, &'static str)>> = std::sync::Mutex::new(None);
static COHERE_RUNTIME_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn ensure_cohere_runtime(data: &Path) -> Result<()> {
    if COHERE_RUNTIME_OK.load(std::sync::atomic::Ordering::Acquire) {
        return Ok(());
    }
    if !crate::train::installed(data) {
        bail!("training engine not installed yet");
    }
    let py = crate::train::python(data);
    let check = std::process::Command::new(&py)
        .args(["-I", "-c", "import mlx_audio.stt"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    if check.is_ok_and(|s| s.success()) {
        COHERE_RUNTIME_OK.store(true, std::sync::atomic::Ordering::Release);
        return Ok(());
    }
    let uv = crate::train::ensure_uv(data, &|_| {})?;
    let out = std::process::Command::new(&uv)
        .args(["pip", "install", "--python"])
        .arg(&py)
        .arg("mlx-audio==0.6.10")
        .stdin(std::process::Stdio::null())
        .output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("installing mlx-audio for Cohere Transcribe 2 failed: {}", err.trim());
    }
    COHERE_RUNTIME_OK.store(true, std::sync::atomic::Ordering::Release);
    Ok(())
}

pub fn warmup_cohere(data: &Path) {
    if !crate::train::installed(data) {
        return;
    }
    if COHERE_WORKER.try_lock().ok().is_some_and(|g| g.is_some()) {
        return;
    }
    let data = data.to_path_buf();
    std::thread::spawn(move || {
        let _ = ensure_cohere_runtime(&data);
        let Ok(mut guard) = COHERE_WORKER.lock() else { return };
        if guard.is_some() {
            return;
        }
        let mac = crate::setup::hardware();
        let (default_mlx, default_hf) = pick_cohere_model(&mac);
        let model = std::env::var("SLF_TRANSCRIBE_MODEL").unwrap_or_else(|_| default_mlx.to_string());
        if let Ok(launch) = crate::train::Launch::installed(&data).map(|l| l.with_downloads())
            && let Ok(mut worker) = crate::train::Worker::start(&launch)
        {
            let _ = worker.warmup_asr(&model, default_hf);
            *guard = Some((worker, model, default_hf));
        }
    });
}

pub fn transcribe_with_cohere(data: &Path, path: &Path, language: Option<&str>) -> Result<String> {
    let _ = ensure_cohere_runtime(data);
    let mut guard = COHERE_WORKER.lock().map_err(|_| anyhow::anyhow!("transcribe worker lock poisoned"))?;
    if guard.is_none() {
        let mac = crate::setup::hardware();
        let (default_mlx, default_hf) = pick_cohere_model(&mac);
        let model = std::env::var("SLF_TRANSCRIBE_MODEL").unwrap_or_else(|_| default_mlx.to_string());
        let launch = crate::train::Launch::installed(data)?.with_downloads();
        let worker = crate::train::Worker::start(&launch)?;
        *guard = Some((worker, model, default_hf));
    }
    let (worker, model, hf_fallback) = guard.as_mut().unwrap();
    let res = worker.transcribe(path, model, hf_fallback, language, "clean");
    if res.is_err() {
        *guard = None;
    }
    let text = res?;
    if text.is_empty() {
        bail!("No speech was found in this recording");
    }
    Ok(text)
}

pub fn dir() -> PathBuf {
    writing::home().join("Library/Group Containers/group.com.apple.VoiceMemos.shared/Recordings")
}

pub fn access_at(dir: &Path) -> Access {
    writing::access_of(std::fs::read_dir(dir).map(|_| ()))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub path: PathBuf,
    pub title: String,
    pub when: Option<u64>,
}

fn apple_time(seconds: f64) -> Option<u64> {
    (seconds > 0.0).then(|| (seconds as u64).saturating_add(978_307_200))
}

fn from_db(dir: &Path) -> Option<Vec<Recording>> {
    let db = dir.join("CloudRecordings.db");
    let conn = rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    let mut stmt = conn.prepare("SELECT ZPATH, ZENCRYPTEDTITLE, ZDATE FROM ZCLOUDRECORDING WHERE ZPATH IS NOT NULL ORDER BY ZDATE").ok()?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<f64>>(2)?)))
        .ok()?
        .filter_map(|r| r.ok())
        .map(|(path, title, date)| {
            let p = if Path::new(&path).is_absolute() { PathBuf::from(&path) } else { dir.join(&path) };
            let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            Recording { title: title.filter(|t| !t.trim().is_empty()).unwrap_or(stem), when: date.and_then(apple_time), path: p }
        })
        .collect();
    Some(rows)
}

pub fn recordings(dir: &Path) -> Vec<Recording> {
    if let Some(list) = from_db(dir).filter(|l| !l.is_empty()) {
        return list;
    }
    let mut out: Vec<Recording> = std::fs::read_dir(dir)
        .map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x))))
        .map(|p| {
            let when = std::fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
            Recording { title: p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(), when, path: p }
        })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

const CONTAINERS: [&[u8; 4]; 4] = [b"moov", b"trak", b"udta", b"meta"];

fn find_box<'a>(bytes: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    let mut at = 0usize;
    while at + 8 <= bytes.len() {
        let size32 = u32::from_be_bytes(bytes[at..at + 4].try_into().ok()?) as usize;
        let name = &bytes[at + 4..at + 8];
        let (header, size) = match size32 {
            1 => {
                let big = u64::from_be_bytes(bytes.get(at + 8..at + 16)?.try_into().ok()?) as usize;
                (16, big)
            }
            0 => (8, bytes.len() - at),
            n => (8, n),
        };
        let end = at.checked_add(size)?;
        if size < header || end > bytes.len() {
            return None;
        }
        let body = &bytes[at + header..end];
        if name == kind {
            return Some(body);
        }
        if CONTAINERS.iter().any(|c| name == *c) {
            let inner = if name == b"meta" && body.len() >= 4 { &body[4..] } else { body };
            if let Some(found) = find_box(inner, kind) {
                return Some(found);
            }
        }
        at = end;
    }
    None
}

pub fn saved_transcript(bytes: &[u8]) -> Option<String> {
    let body = find_box(bytes, b"tsrp")?;
    let json: serde_json::Value = serde_json::from_slice(body).ok()?;
    let runs = json.get("attributedString")?.get("runs")?.as_array()?;
    let text: String = runs.iter().filter_map(|r| r.as_str()).collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

pub fn can_ask_for_speech() -> bool {
    let Some(cls) = AnyClass::get(c"NSBundle") else { return false };
    autoreleasepool(|_| unsafe {
        let bundle: Option<Retained<AnyObject>> = msg_send![cls, mainBundle];
        let Some(bundle) = bundle else { return false };
        let key = NSString::from_str(SPEECH_KEY);
        let value: Option<Retained<AnyObject>> = msg_send![&*bundle, objectForInfoDictionaryKey: &*key];
        value.is_some()
    })
}

pub fn speech_locale() -> String {
    let Some(cls) = AnyClass::get(c"NSLocale") else { return "en-US".into() };
    autoreleasepool(|_| unsafe {
        let locale: Option<Retained<AnyObject>> = msg_send![cls, currentLocale];
        let id: Option<Retained<NSString>> = locale.and_then(|l| msg_send![&*l, localeIdentifier]);
        id.map(|i| i.to_string().replace('_', "-")).unwrap_or_else(|| "en-US".into())
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speech {
    Allowed,
    NotAsked,
    Denied,
    Unavailable,
}

pub fn speech_status() -> Speech {
    if !can_ask_for_speech() {
        return Speech::Unavailable;
    }
    let Some(cls) = AnyClass::get(c"SFSpeechRecognizer") else { return Speech::Unavailable };
    let status: isize = unsafe { msg_send![cls, authorizationStatus] };
    match status {
        3 => Speech::Allowed,
        0 => Speech::NotAsked,
        _ => Speech::Denied,
    }
}

pub fn ask_for_speech() -> Speech {
    if speech_status() != Speech::NotAsked {
        return speech_status();
    }
    let Some(cls) = AnyClass::get(c"SFSpeechRecognizer") else { return Speech::Unavailable };
    let (tx, rx) = mpsc::channel::<isize>();
    let block = RcBlock::new(move |status: isize| {
        tx.send(status).ok();
    });
    unsafe {
        let _: () = msg_send![cls, requestAuthorization: &*block];
    }
    match rx.recv_timeout(Duration::from_secs(600)) {
        Ok(3) => Speech::Allowed,
        _ => Speech::Denied,
    }
}

pub fn transcribe(path: &Path, language: &str) -> Result<String> {
    if speech_status() != Speech::Allowed {
        bail!("slf needs permission to turn voice memos into text on this Mac");
    }
    let rec_cls = AnyClass::get(c"SFSpeechRecognizer").ok_or_else(|| anyhow::anyhow!("Speech recognition isn't available on this Mac"))?;
    let req_cls = AnyClass::get(c"SFSpeechURLRecognitionRequest").ok_or_else(|| anyhow::anyhow!("Speech recognition isn't available on this Mac"))?;
    let locale_cls = AnyClass::get(c"NSLocale").ok_or_else(|| anyhow::anyhow!("Speech recognition isn't available on this Mac"))?;
    let (tx, rx) = mpsc::channel::<Option<String>>();
    let block = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
        if !error.is_null() {
            tx.send(None).ok();
            return;
        }
        let Some(result) = (unsafe { result.as_ref() }) else { return };
        let done: Bool = unsafe { msg_send![result, isFinal] };
        if done.as_bool() {
            let best: Option<Retained<AnyObject>> = unsafe { msg_send![result, bestTranscription] };
            let text: Option<Retained<NSString>> = best.and_then(|b| unsafe { msg_send![&*b, formattedString] });
            tx.send(text.map(|t| t.to_string())).ok();
        }
    });
    let task = autoreleasepool(|_| unsafe {
        let id = NSString::from_str(language);
        let locale: Option<Retained<AnyObject>> = msg_send![locale_cls, localeWithLocaleIdentifier: &*id];
        let alloc: Allocated<AnyObject> = msg_send![rec_cls, alloc];
        let recognizer: Option<Retained<AnyObject>> = msg_send![alloc, initWithLocale: &*locale?];
        let recognizer = recognizer?;
        let on_device: Bool = msg_send![&*recognizer, supportsOnDeviceRecognition];
        if !on_device.as_bool() {
            return None;
        }
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let alloc: Allocated<AnyObject> = msg_send![req_cls, alloc];
        let request: Option<Retained<AnyObject>> = msg_send![alloc, initWithURL: &*url];
        let request = request?;
        let _: () = msg_send![&*request, setRequiresOnDeviceRecognition: Bool::YES];
        let _: () = msg_send![&*request, setAddsPunctuation: Bool::YES];
        let _: () = msg_send![&*request, setShouldReportPartialResults: Bool::NO];
        let task: Option<Retained<AnyObject>> = msg_send![&*recognizer, recognitionTaskWithRequest: &*request, resultHandler: &*block];
        Some((recognizer, task?))
    });
    if task.is_none() {
        bail!("This Mac can't turn {} speech into text without the internet, so slf skipped it", apple::language_name(language.split(['-', '_']).next().unwrap_or(language)).unwrap_or(language));
    }
    match rx.recv_timeout(Duration::from_secs(1800)) {
        Ok(Some(t)) if !t.trim().is_empty() => Ok(t),
        Ok(_) => bail!("No speech was found in this recording"),
        Err(_) => bail!("Turning this recording into text took too long"),
    }
}

pub enum Heard {
    Words(String),
    Failed(String),
}

pub struct Dictation {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    last: std::sync::Arc<std::sync::Mutex<String>>,
    done: mpsc::Receiver<()>,
}

impl Dictation {
    pub fn finish(self) -> String {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        self.done.recv_timeout(Duration::from_secs(8)).ok();
        self.last.lock().map(|t| t.trim().to_string()).unwrap_or_default()
    }
}

pub fn join_heard(kept: &str, now: &str) -> String {
    match (kept.trim(), now.trim()) {
        ("", n) => n.to_string(),
        (k, "") => k.to_string(),
        (k, n) => format!("{k} {n}"),
    }
}

pub fn dictate(data: &Path, tap: crate::speech::MicTap, heard: impl Fn(Heard) + Send + 'static) -> Dictation {
    use std::sync::atomic::Ordering;
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let last = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let (done_tx, done) = mpsc::channel::<()>();
    let (halt, said) = (stop.clone(), last.clone());
    let data = data.to_path_buf();
    std::thread::spawn(move || {
        let wav = std::env::temp_dir().join(format!("slf-mic-live-{}.wav", std::process::id()));
        let mut seen = 0usize;
        let mut failed = false;
        loop {
            let ending = halt.load(Ordering::SeqCst);
            if !ending {
                std::thread::sleep(Duration::from_millis(120));
            }
            let fresh = tap.wav(&wav).ok().filter(|n| *n > seen + if ending { 0 } else { 3200 });
            if let Some(n) = fresh {
                seen = n;
                let spoken = crate::ocr::mac_languages().into_iter().next();
                let first = match spoken.as_deref() {
                    Some(lang) => transcribe_with_cohere(&data, &wav, Some(lang)).or_else(|_| transcribe_with_cohere(&data, &wav, Some("auto"))),
                    None => transcribe_with_cohere(&data, &wav, Some("auto")),
                };
                match first {
                    Ok(text) => {
                        if let Ok(mut l) = said.lock() {
                            *l = text.clone();
                        }
                        heard(Heard::Words(text));
                    }
                    Err(e) if !failed && !crate::train::installed(&data) => {
                        failed = true;
                        let _ = e;
                        heard(Heard::Failed("Speak needs slf's engine on this Mac. Finish setup, then press Speak again.".into()));
                    }
                    Err(_) => {}
                }
            }
            if ending {
                break;
            }
        }
        std::fs::remove_file(&wav).ok();
        done_tx.send(()).ok();
    });
    Dictation { stop, last, done }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub pieces: Vec<Piece>,
    pub skipped: Vec<writing::Skipped>,
}

pub fn read_memos(dir: &Path, language: &str, say: &dyn Fn(String)) -> Result<Found> {
    read_memos_inner(None, dir, language, say)
}

pub fn read_memos_with_data(data: &Path, dir: &Path, language: &str, say: &dyn Fn(String)) -> Result<Found> {
    read_memos_inner(Some(data), dir, language, say)
}

fn read_memos_inner(data: Option<&Path>, dir: &Path, language: &str, say: &dyn Fn(String)) -> Result<Found> {
    match access_at(dir) {
        Access::Missing => bail!("slf needs Full Disk Access to read your voice memos"),
        Access::Absent => return Ok(Found::default()),
        Access::Granted => {}
    }
    let list = recordings(dir);
    let mut found = Found::default();
    let mut cohere_worker: Option<(crate::train::Worker, String, &'static str)> = None;
    let mut cohere_tried = false;
    let total = list.len();

    for (i, r) in list.iter().enumerate() {
        let pct = if total > 0 { ((i as f64 / total as f64) * 100.0).round() as u32 } else { 0 };
        say(format!("Reading voice memos · {pct}% ({} of {})", writing::count(i as u64), writing::count(total as u64)));
        let saved = std::fs::read(&r.path).ok().and_then(|b| saved_transcript(&b));
        let text = match saved {
            Some(t) => Some(t),
            None => {
                let mut cohere_text = None;
                if let Some(d) = data
                    && !cohere_tried
                    && crate::train::installed(d)
                {
                    cohere_tried = true;
                    let _ = ensure_cohere_runtime(d);
                    if let Ok(launch) = crate::train::Launch::installed(d).map(|l| l.with_downloads())
                        && let Ok(w) = crate::train::Worker::start(&launch)
                    {
                        let mac = crate::setup::hardware();
                        let (default_mlx, default_hf) = pick_cohere_model(&mac);
                        let model = std::env::var("SLF_TRANSCRIBE_MODEL").unwrap_or_else(|_| default_mlx.to_string());
                        cohere_worker = Some((w, model, default_hf));
                    }
                }
                if let Some((w, model, hf_fallback)) = cohere_worker.as_mut() {
                    if let Ok(t) = w.transcribe(&r.path, model, hf_fallback, Some("auto"), "clean")
                        && !t.trim().is_empty()
                    {
                        cohere_text = Some(t);
                    }
                }
                cohere_text.or_else(|| transcribe(&r.path, language).ok())
            }
        };
        match text {
            Some(t) => {
                let lang = apple::language(&t);
                found.pieces.push(Piece { text: writing::scrub(&t), title: r.title.clone(), file: Some(r.path.to_string_lossy().to_string()), when: r.when, language: lang, ..Default::default() });
            }
            None => found.skipped.push(writing::Skipped { file: r.path.to_string_lossy().to_string(), why: writing::Skip::NoText }),
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    pub fn memo(words: &[&str]) -> Vec<u8> {
        let mut runs = Vec::new();
        for (i, w) in words.iter().enumerate() {
            runs.push(serde_json::json!(w));
            runs.push(serde_json::json!(i));
        }
        let json = serde_json::json!({"attributedString": {"runs": runs, "attributeTable": []}, "locale": {"identifier": "en_US"}});
        let tsrp = boxed(b"tsrp", json.to_string().as_bytes());
        let udta = boxed(b"udta", &tsrp);
        let trak = boxed(b"trak", &[boxed(b"tkhd", &[0; 12]), udta].concat());
        let moov = boxed(b"moov", &[boxed(b"mvhd", &[0; 20]), trak].concat());
        [boxed(b"ftyp", b"M4A \0\0\0\0"), boxed(b"mdat", &[1; 64]), moov].concat()
    }

    #[test]
    fn transcripts_saved_by_voice_memos_are_read_from_the_file() {
        assert_eq!(saved_transcript(&memo(&["Remember", " to", " call", " the", " landlord", " on", " Friday."])).as_deref(), Some("Remember to call the landlord on Friday."));
        assert_eq!(saved_transcript(&[boxed(b"ftyp", b"M4A "), boxed(b"moov", &boxed(b"mvhd", &[0; 8]))].concat()), None);
        assert_eq!(saved_transcript(b"short"), None);
        assert_eq!(saved_transcript(&[0, 0, 0, 200, b'm', b'o', b'o', b'v']), None);
    }

    #[test]
    fn voice_memos_become_pieces_and_untranscribed_ones_are_reported() {
        let dir = std::env::temp_dir().join(format!("slf-memos-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("20260301 101500.m4a"), memo(&["The", " garage", " code", " is", " on", " the", " fridge."])).unwrap();
        std::fs::write(dir.join("20260302 090000.m4a"), memo(&[])).unwrap();
        std::fs::write(dir.join("notes.txt"), "not a memo").unwrap();
        let list = recordings(&dir);
        assert_eq!(list.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), vec!["20260301 101500", "20260302 090000"]);
        let found = read_memos(&dir, "en-US", &|_| {}).unwrap();
        assert_eq!(found.pieces.len(), 1);
        assert_eq!(found.pieces[0].text, "The garage code is on the fridge.");
        assert_eq!(found.pieces[0].language.as_deref(), Some("en"));
        assert_eq!(found.skipped.len(), 1);
        assert!(read_memos(&dir.join("absent"), "en-US", &|_| {}).unwrap().pieces.is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn speech_is_never_asked_for_outside_the_app() {
        assert!(!can_ask_for_speech());
        assert_eq!(speech_status(), Speech::Unavailable);
        assert!(transcribe(Path::new("/nope.m4a"), "en-US").is_err());
    }

    #[test]
    fn voice_memo_dates_use_apples_epoch() {
        assert_eq!(apple_time(0.0), None);
        assert_eq!(apple_time(100.0), Some(978_307_300));
    }
}
