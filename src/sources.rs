use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, bail};
use notify::{RecursiveMode, Watcher};
use serde::Deserialize;

use crate::waiting::Incoming;
use crate::writing::{self, Access, Kind, Piece, Source};
use crate::{apple, mail, messages, train, voice};

pub const NOTES_SCRIPT: &str = "const N = Application('Notes'); const names = N.notes.name(); const texts = N.notes.plaintext(); const dates = N.notes.modificationDate(); JSON.stringify(names.map((n, i) => ({ name: n, text: texts[i], when: Math.floor(dates[i].getTime() / 1000) })))";
pub const SCREENSHOT_PREFIXES: [&str; 6] = ["screenshot", "screen shot", "bildschirmfoto", "capture d", "captura de pantalla", "skärmavbild"];

#[derive(Deserialize)]
struct AppleNote {
    #[serde(default)]
    name: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    when: Option<u64>,
}

pub fn parse_notes(json: &str) -> Result<Vec<Piece>> {
    let notes: Vec<AppleNote> = serde_json::from_str(json.trim())?;
    Ok(notes
        .into_iter()
        .filter_map(|n| {
            let mut text = n.text.trim().to_string();
            let name = n.name.trim().to_string();
            if let Some(rest) = text.strip_prefix(&name) {
                text = rest.trim().to_string();
            }
            (!text.is_empty()).then(|| Piece { text: text.clone(), title: if name.is_empty() { voice::about(&text) } else { name }, when: n.when, language: apple::language(&text), ..Default::default() })
        })
        .collect())
}

pub fn notes_access_of(stderr: &str, ok: bool) -> Access {
    if ok {
        Access::Granted
    } else if stderr.contains("-1743") || stderr.to_lowercase().contains("not authorized") || stderr.to_lowercase().contains("not allowed") {
        Access::Missing
    } else {
        Access::Absent
    }
}

pub fn read_apple_notes() -> Result<Vec<Piece>> {
    let out = std::process::Command::new("/usr/bin/osascript").args(["-l", "JavaScript", "-e", NOTES_SCRIPT]).output()?;
    match notes_access_of(&String::from_utf8_lossy(&out.stderr), out.status.success()) {
        Access::Granted => parse_notes(&String::from_utf8_lossy(&out.stdout)),
        Access::Missing => bail!("slf needs permission to read Notes. Allow it in System Settings, Privacy & Security, Automation."),
        Access::Absent => bail!("Notes didn't answer"),
    }
}

pub const AUTOMATION_URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Automation";

pub fn screenshot_dir() -> PathBuf {
    let out = std::process::Command::new("/usr/bin/defaults").args(["read", "com.apple.screencapture", "location"]).output();
    let custom = out.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty());
    match custom {
        Some(p) if p.starts_with("~/") => writing::home().join(&p[2..]),
        Some(p) => PathBuf::from(p),
        None => writing::home().join("Desktop"),
    }
}

pub fn is_screenshot(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    crate::files::type_of(path) == Some(crate::files::Type::Image) && SCREENSHOT_PREFIXES.iter().any(|p| name.starts_with(p))
}

pub fn screenshots(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| is_screenshot(p)).collect()).unwrap_or_default();
    out.sort();
    out
}

pub fn read_screenshots(dir: &Path, say: &dyn Fn(String)) -> Vec<Piece> {
    let files = screenshots(dir);
    let plan = if files.is_empty() { Default::default() } else { crate::ocr::plan(&crate::store::data_dir()) };
    let mut out = Vec::new();
    for (i, f) in files.iter().enumerate() {
        if i % 20 == 0 {
            say(format!("Reading screenshots, {} of {}", writing::count(i as u64), writing::count(files.len() as u64)));
        }
        out.extend(crate::files::read_file(f, &plan));
    }
    out
}

fn incoming_path(data: &Path, kind: Kind) -> PathBuf {
    writing::dir(data).join(format!("incoming-{}.json", writing::source_id(kind, "")))
}

pub fn incoming(data: &Path) -> Vec<Incoming> {
    [Kind::Mail, Kind::Messages].iter().flat_map(|k| std::fs::read(incoming_path(data, *k)).ok().and_then(|b| serde_json::from_slice::<Vec<Incoming>>(&b).ok()).unwrap_or_default()).collect()
}

pub fn waiting_on_you(data: &Path, now: u64) -> Vec<Incoming> {
    let sent: Vec<(String, u64)> = writing::all_pieces(data)
        .into_iter()
        .filter(|(s, _)| matches!(s.kind, Kind::Mail | Kind::Messages))
        .flat_map(|(_, pieces)| pieces.into_iter().filter_map(|p| Some((p.contact?, p.when.unwrap_or(0)))))
        .collect();
    crate::waiting::waiting(&incoming(data), &sent, now)
}

fn save_incoming(data: &Path, kind: Kind, items: &[Incoming]) -> Result<()> {
    std::fs::create_dir_all(writing::dir(data))?;
    std::fs::write(incoming_path(data, kind), serde_json::to_vec(items)?)?;
    Ok(())
}

fn cursor_path(data: &Path) -> PathBuf {
    writing::dir(data).join("messages-cursor-3")
}

fn messages_cursor(data: &Path) -> i64 {
    std::fs::read_to_string(cursor_path(data)).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

fn scratch_dir(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    std::env::temp_dir().join(format!("slf-{name}-{}-{n}-{nanos}", std::process::id()))
}

fn with_languages(mut pieces: Vec<Piece>) -> Vec<Piece> {
    for p in pieces.iter_mut().filter(|p| p.language.is_none()) {
        p.language = apple::language(&p.text);
    }
    pieces
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Export(PathBuf),
    Folder(PathBuf),
    Mail,
    MailFile(PathBuf),
    Spark,
    Messages,
    AppleNotes,
    Screenshots,
    VoiceMemos,
}

pub fn read(data: &Path, pick: &Pick, now: u64, say: &dyn Fn(String)) -> Result<Source> {
    match pick {
        Pick::Export(path) => {
            say("Reading your chats".into());
            let (kind, pieces) = writing::read_export_at(path)?;
            writing::save(data, kind, kind.label(), &writing::export_file(path).to_string_lossy(), with_languages(pieces), now)
        }
        Pick::Folder(path) => {
            let id = writing::source_id(Kind::Notes, &path.to_string_lossy());
            let mut stamps = writing::stamps(data, &id);
            let mut still_empty: Vec<writing::Skipped> = Vec::new();
            if let Some(before) = writing::sources(data).into_iter().find(|s| s.id == id) {
                for s in before.skipped.iter().filter(|s| s.why == writing::Skip::NoText) {
                    let file = Path::new(&s.file);
                    let older = std::fs::metadata(file).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).is_some_and(|t| t.as_secs() < before.added);
                    if let Some(st) = writing::stamp(file).filter(|_| older && !stamps.contains_key(&s.file)) {
                        stamps.insert(s.file.clone(), st);
                        still_empty.push(s.clone());
                    }
                }
            }
            let mut notes = writing::read_notes_again(path, &writing::pieces(data, &id), &stamps, say)?;
            let found: std::collections::BTreeSet<String> = notes.pieces.iter().filter_map(|p| p.file.clone()).chain(notes.skipped.iter().map(|s| s.file.clone())).collect();
            notes.skipped.extend(still_empty.into_iter().filter(|s| !found.contains(&s.file)));
            notes.skipped.sort_by(|a, b| a.file.cmp(&b.file));
            let name = if writing::whole_mac(path) { "This Mac".to_string() } else { path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.display().to_string()) };
            writing::save_notes(data, Kind::Notes, &name, &path.to_string_lossy(), notes, now)
        }
        Pick::Mail => {
            let found = mail::read_mail(&mail::root(), now, say)?;
            save_incoming(data, Kind::Mail, &found.incoming)?;
            let known: BTreeMap<String, String> = writing::pieces(data, &writing::source_id(Kind::Mail, "")).into_iter().filter_map(|p| p.language.map(|l| (p.text, l))).collect();
            let mut pieces = found.pieces;
            for p in pieces.iter_mut().filter(|p| p.language.is_none()) {
                p.language = known.get(&p.text).cloned();
            }
            writing::save(data, Kind::Mail, "Mail", "mail", with_languages(pieces), now)
        }
        Pick::MailFile(path) => {
            let pieces = mail::read_other(path, say)?;
            let name = if mail::thunderbird().is_some_and(|t| path.starts_with(&t)) { "Thunderbird".to_string() } else { path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Mail".into()) };
            writing::save(data, Kind::Mail, &name, &path.to_string_lossy(), with_languages(pieces), now)
        }
        Pick::Spark => {
            let tool = mail::spark_tool().ok_or_else(|| anyhow::anyhow!("Spark hasn't let slf in yet. In Spark, open Settings, then AI Agents, choose Setup CLI and set your account to Read. Keep Spark open, then choose Spark here again."))?;
            let pieces = mail::read_spark(&tool, say)?;
            writing::save(data, Kind::Mail, "Spark", mail::SPARK, with_languages(pieces), now)
        }
        Pick::Messages => {
            let id = writing::source_id(Kind::Messages, "");
            let mut have = writing::pieces(data, &id);
            let after = if have.is_empty() { 0 } else { messages_cursor(data) };
            if after == 0 {
                have.clear();
            }
            let found = messages::read_db_after(&messages::db_path(), &scratch_dir("messages"), after, now.saturating_sub(crate::waiting::WINDOW_DAYS * 86_400), say)?;
            save_incoming(data, Kind::Messages, &found.incoming)?;
            have.extend(with_languages(found.pieces));
            let source = writing::save(data, Kind::Messages, "Messages", "messages", have, now)?;
            std::fs::write(cursor_path(data), found.last_row.to_string()).ok();
            Ok(source)
        }
        Pick::AppleNotes => {
            say("Reading Notes".into());
            let pieces = read_apple_notes()?;
            writing::save(data, Kind::Notes, "Notes", "apple-notes", pieces, now)
        }
        Pick::VoiceMemos => {
            let dir = crate::memos::dir();
            let found = crate::memos::read_memos_with_data(data, &dir, &crate::memos::speech_locale(), say)?;
            writing::save_notes(data, Kind::Notes, "Voice Memos", &dir.to_string_lossy(), writing::Notes { pieces: found.pieces, skipped: found.skipped, ..Default::default() }, now)
        }
        Pick::Screenshots => {
            let dir = screenshot_dir();
            let pieces = read_screenshots(&dir, say);
            writing::save(data, Kind::Notes, "Screenshots", &dir.to_string_lossy(), pieces, now)
        }
    }
}

pub fn turn_off(data: &Path, id: &str) -> Result<String> {
    let gone = writing::remove(data, id)?;
    if let Some(s) = &gone
        && matches!(s.kind, Kind::Mail | Kind::Messages)
        && matches!(s.path.as_str(), "mail" | "messages" | "")
    {
        std::fs::remove_file(incoming_path(data, s.kind)).ok();
        std::fs::remove_file(cursor_path(data)).ok();
    }
    forget_copies(data)?;
    voice::clear_check(data);
    Ok(match gone {
        Some(s) => format!("Removed {} from slf, and the facts taken from them. Train again to leave them out of your model.", s.found()),
        None => "Nothing to remove".into(),
    })
}

pub fn close_private_folders(data: &Path) -> Result<bool> {
    let mark = writing::dir(data).join("private-closed");
    if mark.is_file() || !writing::dir(data).is_dir() {
        return Ok(false);
    }
    let changed = writing::close_private_saved(data)?;
    if changed {
        forget_copies(data)?;
    }
    std::fs::write(mark, "1")?;
    Ok(changed)
}

fn forget_copies(data: &Path) -> Result<()> {
    std::fs::remove_file(data.join("profile").join("catalog.json")).ok();
    if crate::fts::path(data).is_file() {
        crate::fts::rebuild_sources(data, &writing::all_pieces(data))?;
    }
    crate::reader::prune(data)?;
    let root = train::training_root(data);
    std::fs::remove_dir_all(train::snapshots_dir(&root, voice::TASK)).ok();
    for run in voice::runs(&root) {
        for folder in [run.adapter.parent().map(Path::to_path_buf), Some(train::run_dir(&root, &run))].into_iter().flatten() {
            for name in ["answers.jsonl", "base-answers.jsonl"] {
                std::fs::remove_file(folder.join(name)).ok();
            }
        }
    }
    Ok(())
}

pub fn by_month(sources: &[(Source, Vec<Piece>)]) -> BTreeMap<Kind, BTreeMap<String, u32>> {
    let mut out: BTreeMap<Kind, BTreeMap<String, u32>> = BTreeMap::new();
    for (s, pieces) in sources {
        for p in pieces {
            if let Some(w) = p.when {
                *out.entry(s.kind).or_default().entry(month(w)).or_insert(0) += 1;
            }
        }
    }
    out
}

pub fn month(unix: u64) -> String {
    let days = (unix / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}")
}

pub struct Watch {
    _watcher: notify::RecommendedWatcher,
    pub changes: smol::channel::Receiver<PathBuf>,
}

pub fn watch(paths: &[PathBuf]) -> Result<Watch> {
    let (tx, rx) = smol::channel::unbounded();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(e) = event
            && (e.kind.is_create() || e.kind.is_modify() || e.kind.is_remove())
        {
            for p in e.paths {
                tx.try_send(p).ok();
            }
        }
    })?;
    for p in paths {
        if p.exists() {
            watcher.watch(p, RecursiveMode::Recursive)?;
        }
    }
    Ok(Watch { _watcher: watcher, changes: rx })
}

pub fn screenshots_folder() -> PathBuf {
    screenshot_dir()
}

pub fn watch_paths(sources: &[Source]) -> Vec<PathBuf> {
    watch_paths_at(sources, &mail::root(), &messages::db_path())
}

pub fn watch_paths_at(sources: &[Source], mail_root: &Path, chat_db: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for s in sources {
        let p = match (s.kind, s.path.as_str()) {
            (Kind::Mail, "mail" | "") => {
                let boxes = mail::sent_boxes(mail_root);
                if boxes.is_empty() { vec![mail_root.to_path_buf()] } else { boxes }
            }
            (Kind::Messages, _) => chat_db.parent().map(Path::to_path_buf).into_iter().collect(),
            (Kind::Notes, "apple-notes") => Vec::new(),
            (Kind::Notes, path) => Some(PathBuf::from(path)).filter(|p| p.is_dir()).into_iter().collect(),
            _ => Vec::new(),
        };
        for p in p {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

fn real(p: &Path) -> PathBuf {
    if let Ok(c) = p.canonicalize() {
        return c;
    }
    match (p.parent(), p.file_name()) {
        (Some(parent), Some(name)) => real(parent).join(name),
        _ => p.to_path_buf(),
    }
}

pub fn changed_picks(sources: &[Source], changed: &[PathBuf]) -> Vec<Pick> {
    changed_picks_at(sources, changed, &mail::root(), &messages::db_path())
}

pub fn changed_picks_at(sources: &[Source], changed: &[PathBuf], mail_root: &Path, chat_db: &Path) -> Vec<Pick> {
    let mut out: Vec<Pick> = Vec::new();
    let mail_root = real(mail_root);
    let chat_db = real(chat_db);
    let chat_name = chat_db.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    for c in changed.iter().map(|c| real(c)) {
        let name = c.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        for s in sources {
            let pick = match s.kind {
                Kind::Mail if matches!(s.path.as_str(), "mail" | "") && c.starts_with(&mail_root) && name.ends_with(".emlx") && mail::in_sent_box(&c) => Some(Pick::Mail),
                Kind::Messages if c.parent() == chat_db.parent() && name.starts_with(&chat_name) => Some(Pick::Messages),
                Kind::Notes if s.path == screenshot_dir().to_string_lossy() && c.starts_with(real(Path::new(&s.path))) => Some(Pick::Screenshots),
                Kind::Notes if s.path == crate::memos::dir().to_string_lossy() && c.starts_with(real(Path::new(&s.path))) => c.extension().is_some_and(|e| crate::memos::EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x))).then_some(Pick::VoiceMemos),
                Kind::Notes if s.path != "apple-notes" && !s.path.is_empty() && crate::files::type_of(&c).is_some() && writing::worth_a_reread(&real(Path::new(&s.path)), &c) => Some(Pick::Folder(PathBuf::from(&s.path))),
                _ => None,
            };
            if let Some(p) = pick
                && !out.contains(&p)
            {
                out.push(p);
            }
        }
    }
    out
}

pub fn refresh(data: &Path, changed: &[PathBuf], now: u64, say: &dyn Fn(String)) -> Vec<Result<Source>> {
    let picks = changed_picks(&writing::sources(data), changed);
    picks.iter().map(|p| read(data, p, now, say)).collect()
}

const MESSAGES_GAP: u64 = 60;
const WHOLE_MAC_GAP: u64 = 1800;

pub struct Keeper {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

pub fn keep_fresh(data: PathBuf, on_change: impl Fn(Vec<Result<Source, String>>) + Send + 'static) -> Keeper {
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stopped = stop.clone();
    std::thread::Builder::new()
        .name("slf-keep-fresh".into())
        .spawn(move || {
            let quiet = Duration::from_secs(2);
            let mut paths: Vec<PathBuf> = Vec::new();
            let mut watching: Option<Watch> = None;
            let mut pending: Vec<PathBuf> = if writing::sources(&data).iter().any(|s| s.kind == Kind::Messages) { vec![messages::db_path()] } else { Vec::new() };
            let mut messages_at = 0u64;
            let mut whole_at = train::now();
            while !stopped.load(std::sync::atomic::Ordering::SeqCst) {
                let wanted = watch_paths(&writing::sources(&data));
                if wanted != paths || watching.is_none() {
                    paths = wanted;
                    watching = watch(&paths).ok();
                }
                match watching.as_ref() {
                    Some(w) => {
                        for p in settle(&w.changes, quiet) {
                            if !pending.contains(&p) {
                                pending.push(p);
                            }
                        }
                    }
                    None => std::thread::sleep(quiet),
                }
                if pending.is_empty() {
                    continue;
                }
                let now = train::now();
                let picks = changed_picks(&writing::sources(&data), &pending);
                let whole = |p: &Pick| matches!(p, Pick::Folder(f) if writing::whole_mac(f));
                let (wait, go): (Vec<Pick>, Vec<Pick>) = picks.into_iter().partition(|p| (*p == Pick::Messages && now < messages_at + MESSAGES_GAP) || (whole(p) && now < whole_at + WHOLE_MAC_GAP));
                if go.contains(&Pick::Messages) {
                    messages_at = now;
                }
                if go.iter().any(whole) {
                    whole_at = now;
                }
                let sources = writing::sources(&data);
                let mut held: Vec<Pick> = Vec::new();
                pending.retain(|p| {
                    let mine: Vec<Pick> = changed_picks(&sources, std::slice::from_ref(p)).into_iter().filter(|k| wait.contains(k) && !held.contains(k)).collect();
                    held.extend(mine.iter().cloned());
                    !mine.is_empty()
                });
                if go.is_empty() {
                    continue;
                }
                let results: Vec<Result<Source, String>> = go.iter().map(|p| read(&data, p, now, &|_| {}).map_err(|e| e.to_string())).collect();
                let lines: Vec<String> = go.iter().zip(&results).map(|(p, r)| format!("{now} {p:?} {}", r.as_ref().map(|_| "ok".to_string()).unwrap_or_else(|e| e.clone()))).collect();
                std::fs::write(writing::dir(&data).join("refresh.log"), lines.join("\n")).ok();
                on_change(results);
            }
        })
        .ok();
    Keeper { stop }
}

pub fn watched_root(sources: &[Source], changed: &Path) -> Option<String> {
    sources.iter().filter(|s| s.kind == Kind::Notes).find(|s| changed.starts_with(&s.path)).map(|s| s.id.clone())
}

pub fn settle(changes: &smol::channel::Receiver<PathBuf>, quiet: Duration) -> Vec<PathBuf> {
    let mut out = Vec::new();
    while let Ok(p) = smol::block_on(async {
        smol::future::or(async { changes.recv().await.map_err(|_| ()) }, async {
            smol::Timer::after(quiet).await;
            Err(())
        })
        .await
    }) {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

pub fn status_line(added_today: usize) -> String {
    match added_today {
        0 => "Up to date".into(),
        1 => "Up to date · 1 file added today".into(),
        n => format!("Up to date · {} files added today", writing::count(n as u64)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("slf-sources-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn apple_notes_are_read_from_the_scripting_answer() {
        let json = r#"[{"name":"Packing list","text":"Packing list\nPassport, charger and the blue jacket.","when":1796000000},{"name":"","text":"  ","when":1},{"name":"","text":"Untitled thoughts about the garden layout.","when":null}]"#;
        let notes = parse_notes(json).unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].title, "Packing list");
        assert_eq!(notes[0].text, "Passport, charger and the blue jacket.");
        assert_eq!(notes[0].when, Some(1_796_000_000));
        assert_eq!(notes[1].title, "Untitled thoughts about the garden layout.");
        assert!(parse_notes("nope").is_err());
        assert_eq!(notes_access_of("execution error: Not authorized to send Apple events to Notes. (-1743)", false), Access::Missing);
        assert_eq!(notes_access_of("", true), Access::Granted);
        assert_eq!(notes_access_of("Notes got an error", false), Access::Absent);
    }

    #[test]
    fn only_screenshots_are_picked_from_the_folder() {
        let dir = scratch("shots");
        for n in ["Screenshot 2026-12-01 at 10.00.00.png", "Bildschirmfoto 2026.png", "holiday.jpg", "Screenshot notes.txt"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        let names: Vec<String> = screenshots(&dir).iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect();
        assert_eq!(names, vec!["Bildschirmfoto 2026.png", "Screenshot 2026-12-01 at 10.00.00.png"]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn turning_a_source_off_removes_its_data_and_training_copies() {
        let data = scratch("off");
        let p = vec![Piece { text: "A message I sent to someone.".into(), ..Default::default() }];
        let s = writing::save(&data, Kind::Messages, "Messages", "messages", p, 1).unwrap();
        save_incoming(&data, Kind::Messages, &[]).unwrap();
        let snaps = train::snapshots_dir(&train::training_root(&data), voice::TASK);
        std::fs::create_dir_all(snaps.join("abc")).unwrap();
        let root = train::training_root(&data);
        let mut run = train::new_run(&root, voice::TASK, &train::BASES[0], "h", train::Settings::default(), 3);
        std::fs::create_dir_all(&run.adapter).unwrap();
        run.status = train::Status::Done;
        train::record(&root, &run).unwrap();
        let folder = run.adapter.parent().unwrap().to_path_buf();
        for name in ["answers.jsonl", "base-answers.jsonl"] {
            std::fs::write(folder.join(name), "{\"prompt\":\"A message I sent to someone.\"}\n").unwrap();
        }
        voice::save_check(&data, &voice::Check { run: run.id.clone(), picks: vec![0], knows: None }).unwrap();
        assert_eq!(turn_off(&data, &s.id).unwrap(), "Removed 1 message you sent from slf, and the facts taken from them. Train again to leave them out of your model.");
        assert!(writing::sources(&data).is_empty());
        assert!(writing::pieces(&data, &s.id).is_empty());
        assert!(!snaps.exists());
        assert!(!folder.join("answers.jsonl").exists() && !folder.join("base-answers.jsonl").exists());
        assert_eq!(voice::load_check(&data), voice::Check::default());
        assert!(!incoming_path(&data, Kind::Messages).exists());
        assert_eq!(turn_off(&data, "missing").unwrap(), "Nothing to remove");
        std::fs::remove_dir_all(data).ok();
    }

    #[test]
    fn a_picked_folder_or_export_becomes_a_source() {
        let data = scratch("pick-data");
        let notes = scratch("pick-notes");
        std::fs::write(notes.join("trip.md"), "# Trip\n\nBook the ferry for the morning crossing.").unwrap();
        let s = read(&data, &Pick::Folder(notes.clone()), 7, &|_| {}).unwrap();
        assert_eq!((s.kind, s.count, s.found()), (Kind::Notes, 1, "1 note".to_string()));
        let export = scratch("pick-export");
        std::fs::write(export.join("conversations.json"), r#"[{"name":"x","chat_messages":[{"sender":"human","text":"Could you help me write a toast for my sister?"}]}]"#).unwrap();
        let e = read(&data, &Pick::Export(export.clone()), 8, &|_| {}).unwrap();
        assert_eq!((e.kind, e.found()), (Kind::Claude, "1 message you wrote".to_string()));
        assert_eq!(writing::pieces(&data, &e.id)[0].language.as_deref(), Some("en"));
        for d in [data, notes, export] {
            std::fs::remove_dir_all(d).ok();
        }
    }

    #[test]
    fn months_and_status_lines_read_plainly() {
        assert_eq!(month(0), "1970-01");
        assert_eq!(month(1_796_119_200), "2026-12");
        assert_eq!(month(1_709_251_200), "2024-03");
        let src = Source { id: "m".into(), kind: Kind::Messages, name: "Messages".into(), path: String::new(), count: 2, added: 0, skipped: Vec::new(), left_out: 0 };
        let pieces = vec![Piece { when: Some(1_796_119_200), ..Default::default() }, Piece { when: Some(1_796_119_300), ..Default::default() }, Piece::default()];
        assert_eq!(by_month(&[(src, pieces)])[&Kind::Messages]["2026-12"], 2);
        assert_eq!(status_line(3), "Up to date · 3 files added today");
        assert_eq!(status_line(0), "Up to date");
    }

    #[test]
    fn new_files_in_a_watched_folder_are_noticed() {
        let dir = scratch("watch");
        let w = watch(std::slice::from_ref(&dir)).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(dir.join("new.md"), "fresh note").unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        let mut seen = Vec::new();
        while !seen.iter().any(|p: &PathBuf| p.ends_with("new.md")) && std::time::Instant::now() < deadline {
            seen.extend(settle(&w.changes, Duration::from_secs(2)));
        }
        assert!(seen.iter().any(|p| p.ends_with("new.md")), "{seen:?}");
        let src = vec![Source { id: "n1".into(), kind: Kind::Notes, name: "x".into(), path: dir.to_string_lossy().to_string(), count: 0, added: 0, skipped: Vec::new(), left_out: 0 }];
        assert_eq!(watched_root(&src, &dir.join("new.md")).as_deref(), Some("n1"));
        assert_eq!(watched_root(&src, Path::new("/elsewhere/a.md")), None);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn new_sent_mail_new_messages_and_new_files_map_to_their_source() {
        let root = scratch("picks");
        let mail_root = root.join("Mail");
        let chat = root.join("Messages/chat.db");
        let notes = root.join("Notes");
        for d in [&mail_root, &notes, &chat.parent().unwrap().to_path_buf()] {
            std::fs::create_dir_all(d).unwrap();
        }
        let src = |id: &str, kind, path: &Path| Source { id: id.into(), kind, name: id.into(), path: path.to_string_lossy().to_string(), count: 0, added: 0, skipped: Vec::new(), left_out: 0 };
        let all = vec![src("m", Kind::Mail, Path::new("mail")), src("t", Kind::Messages, Path::new("messages")), src("n", Kind::Notes, &notes), src("a", Kind::Notes, Path::new("apple-notes"))];
        assert_eq!(watch_paths_at(&all, &mail_root, &chat), vec![mail_root.clone(), chat.parent().unwrap().to_path_buf(), notes.clone()]);
        let changed = vec![
            mail_root.join("V10/ACC/Sent Messages.mbox/Messages/9.emlx"),
            mail_root.join("V10/MailData/Envelope Index"),
            chat.with_file_name("chat.db-wal"),
            chat.with_file_name("other.db"),
            notes.join("trip/plan.md"),
            notes.join("trip/.DS_Store"),
        ];
        assert_eq!(changed_picks_at(&all, &changed, &mail_root, &chat), vec![Pick::Mail, Pick::Messages, Pick::Folder(notes.clone())]);
        assert!(changed_picks_at(&all[..1], &[notes.join("a.md")], &mail_root, &chat).is_empty());
        std::fs::remove_dir_all(root).ok();
    }

    fn on_disk(data: &Path, word: &str) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut stack = vec![data.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                if e.path().is_dir() {
                    stack.push(e.path());
                } else if std::fs::read(e.path()).unwrap().windows(word.len()).any(|w| w.eq_ignore_ascii_case(word.as_bytes())) {
                    found.push(e.path());
                }
            }
        }
        found
    }

    fn card(what: &str, print: &str) -> crate::reader::Card {
        crate::reader::Card { what: what.into(), lines: vec![format!("{what} on 4 March 2027")], print: print.into(), at: 1 }
    }

    #[test]
    fn turning_a_source_off_leaves_no_fact_behind() {
        let data = scratch("facts-data");
        let (gone, kept) = (scratch("facts-gone"), scratch("facts-kept"));
        std::fs::write(gone.join("clinic.txt"), "The Quillmere clinic confirms the visit for Maya Ortiz next spring.").unwrap();
        std::fs::write(kept.join("lease.txt"), "The Brackenholt lease for Maya Ortiz runs until next summer.").unwrap();
        let off = read(&data, &Pick::Folder(gone.clone()), 1, &|_| {}).unwrap();
        read(&data, &Pick::Folder(kept.clone()), 1, &|_| {}).unwrap();
        crate::fts::sync_sources(&data, &writing::all_pieces(&data)).unwrap();
        let file = |d: &Path, n: &str| d.join(n).to_string_lossy().to_string();
        let cards = crate::reader::Cards::from([(file(&gone, "clinic.txt"), card("Visit to Quillmere", "a")), (file(&kept, "lease.txt"), card("Lease with Brackenholt", "b"))]);
        crate::reader::merge_and_save(&data, &cards).unwrap();
        assert!(!crate::fts::search(&data, "Quillmere", 5).unwrap().is_empty());
        turn_off(&data, &off.id).unwrap();
        assert!(crate::fts::search(&data, "Quillmere", 5).unwrap().is_empty());
        assert!(!crate::fts::search(&data, "Brackenholt", 5).unwrap().is_empty());
        assert_eq!(crate::reader::load(&data).len(), 1);
        assert_eq!(on_disk(&data, "Quillmere"), Vec::<PathBuf>::new());
        for d in [data, gone, kept] {
            std::fs::remove_dir_all(d).ok();
        }
    }

    #[test]
    fn files_in_a_password_folder_are_kept_by_name_only() {
        let data = scratch("closed-data");
        let root = scratch("closed-root");
        std::fs::create_dir_all(root.join("Passwords")).unwrap();
        let secret = root.join("Passwords/cabin.txt");
        std::fs::write(&secret, "The cabin alarm code is Wrenfield and the gate opens after the beep.").unwrap();
        std::fs::write(root.join("trip.txt"), "Book the ferry for the morning crossing.").unwrap();
        for _ in 0..2 {
            let s = read(&data, &Pick::Folder(root.clone()), 1, &|_| {}).unwrap();
            let pieces = writing::pieces(&data, &s.id);
            let cabin: Vec<&Piece> = pieces.iter().filter(|p| p.title == "cabin").collect();
            assert_eq!((pieces.len(), cabin.len(), cabin[0].text.as_str()), (2, 1, ""));
        }
        crate::fts::sync_sources(&data, &writing::all_pieces(&data)).unwrap();
        assert!(crate::fts::search(&data, "Wrenfield", 5).unwrap().is_empty());
        assert_eq!(on_disk(&data, "Wrenfield"), Vec::<PathBuf>::new());
        for d in [data, root] {
            std::fs::remove_dir_all(d).ok();
        }
    }

    #[test]
    fn text_an_older_version_took_from_a_password_folder_is_wiped_once() {
        let data = scratch("closed-old");
        let s = writing::save(&data, Kind::Notes, "Papers", "/papers", vec![Piece { text: "old".into(), title: "cabin".into(), file: Some("/papers/Passwords/cabin.txt".into()), ..Default::default() }], 1).unwrap();
        let old = vec![Piece { text: "The alarm code is Wrenfield.".into(), title: "cabin".into(), file: Some("/papers/Passwords/cabin.txt".into()), ..Default::default() }];
        std::fs::write(writing::dir(&data).join(format!("{}.json", s.id)), serde_json::to_vec(&old).unwrap()).unwrap();
        crate::fts::sync_sources(&data, &[(Source { kind: Kind::Messages, ..s.clone() }, old)]).unwrap();
        assert_eq!(crate::fts::search(&data, "Wrenfield", 5).unwrap().len(), 1);
        assert!(close_private_folders(&data).unwrap());
        assert!(crate::fts::search(&data, "Wrenfield", 5).unwrap().is_empty());
        assert_eq!(on_disk(&data, "Wrenfield"), Vec::<PathBuf>::new());
        assert_eq!(writing::pieces(&data, &s.id).len(), 1);
        assert!(!close_private_folders(&data).unwrap());
        std::fs::remove_dir_all(data).ok();
    }
}
