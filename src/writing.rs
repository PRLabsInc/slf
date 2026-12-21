use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::Digest;

pub const MAX_NOTE_FILES: usize = 20_000;
const SKIP_DIRS: [&str; 22] = ["node_modules", "target", "build", "dist", "out", "venv", "env", "__pycache__", "site-packages", "Pods", "DerivedData", "vendor", "bower_components", "Caches", "cache", "tmp", "temp", "logs", "Trash", "coverage", "fixtures", "testdata"];
const SKIP_BUNDLES: [&str; 14] = ["app", "framework", "bundle", "photoslibrary", "musiclibrary", "tvlibrary", "xcodeproj", "xcworkspace", "xcassets", "lproj", "pkg", "plugin", "kext", "sparsebundle"];
const SKIP_AT_HOME: [&str; 7] = ["Library", "Applications", "Music", "Movies", "Pictures", "Public", "go"];

pub fn worth_a_reread(root: &Path, file: &Path) -> bool {
    let Ok(rest) = file.strip_prefix(root) else { return false };
    let mut dir = root.to_path_buf();
    let parts: Vec<String> = rest.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    for name in parts.iter().take(parts.len().saturating_sub(1)) {
        dir.push(name);
        if name.starts_with('.') || skip_dir(root, &dir, name) {
            return false;
        }
    }
    parts.last().is_some_and(|n| !n.starts_with('.'))
}

pub fn whole_mac(root: &Path) -> bool {
    root == home()
}

fn skip_dir(root: &Path, dir: &Path, name: &str) -> bool {
    let bundle = dir.extension().and_then(|e| e.to_str()).is_some_and(|e| SKIP_BUNDLES.contains(&e.to_lowercase().as_str()));
    bundle || SKIP_DIRS.contains(&name) || (whole_mac(root) && name.to_lowercase().contains("backup")) || (whole_mac(root) && dir.parent() == Some(root) && SKIP_AT_HOME.contains(&name))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    ChatGpt,
    Claude,
    Notes,
    Mail,
    Messages,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::ChatGpt => "ChatGPT export",
            Kind::Claude => "Claude export",
            Kind::Notes => "Folder",
            Kind::Mail => "Mail",
            Kind::Messages => "Messages",
        }
    }

    pub fn found(self, n: usize) -> String {
        let (one, many) = match self {
            Kind::ChatGpt | Kind::Claude => ("message you wrote", "messages you wrote"),
            Kind::Notes => ("note", "notes"),
            Kind::Mail => ("email you sent", "emails you sent"),
            Kind::Messages => ("message you sent", "messages you sent"),
        };
        format!("{} {}", count(n as u64), if n == 1 { one } else { many })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    #[serde(default)]
    pub context: Option<String>,
    pub text: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub when: Option<u64>,
    #[serde(default)]
    pub contact: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub path: String,
    pub count: usize,
    pub added: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<Skipped>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub left_out: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl Source {
    pub fn found(&self) -> String {
        self.kind.found(self.count)
    }

    pub fn skipped_line(&self) -> Option<String> {
        let n = self.skipped.len() + self.left_out;
        (n > 0).then(|| if n == 1 { "1 file skipped".to_string() } else { format!("{} files skipped", count(n as u64)) })
    }

    pub fn skipped_lines(&self) -> Vec<String> {
        let mut out: Vec<String> = self.skipped.iter().map(Skipped::line).collect();
        if self.left_out > 0 {
            out.push(format!("{} more files were left out. slf reads up to {} files from one folder.", count(self.left_out as u64), count(MAX_NOTE_FILES as u64)));
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "why", rename_all = "snake_case")]
pub enum Skip {
    TooBig { bytes: u64, limit: u64 },
    NoText,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    pub file: String,
    #[serde(flatten)]
    pub why: Skip,
}

pub fn size(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    let mb = bytes as f64 / MB;
    if mb >= 1024.0 { format!("{:.1} GB", mb / 1024.0) } else if mb >= 10.0 { format!("{mb:.0} MB") } else { format!("{mb:.1} MB") }
}

impl Skipped {
    pub fn name(&self) -> String {
        Path::new(&self.file).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| self.file.clone())
    }

    pub fn line(&self) -> String {
        match &self.why {
            Skip::TooBig { bytes, limit } => {
                let kind = crate::files::type_of(Path::new(&self.file)).map(crate::files::kind_name).unwrap_or("files");
                format!("{} is {}, over the {} limit for {kind}.", self.name(), size(*bytes), size(*limit))
            }
            Skip::NoText => format!("{} has no text slf could read.", self.name()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scan {
    pub files: Vec<PathBuf>,
    pub skipped: Vec<Skipped>,
    pub left_out: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notes {
    pub pieces: Vec<Piece>,
    pub skipped: Vec<Skipped>,
    pub left_out: usize,
    pub stamps: BTreeMap<String, u128>,
}

pub fn stamp(path: &Path) -> Option<u128> {
    let m = std::fs::metadata(path).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    Some(t ^ ((m.len() as u128) << 64))
}

fn stamps_path(data: &Path, id: &str) -> PathBuf {
    dir(data).join(format!("{id}.stamps.json"))
}

pub fn stamps(data: &Path, id: &str) -> BTreeMap<String, u128> {
    std::fs::read(stamps_path(data, id)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn count(n: u64) -> String {
    crate::apple::local_number(n)
}

pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn fingerprint(text: &str) -> String {
    hex(&sha2::Sha256::digest(text.as_bytes()))
}

pub fn source_id(kind: Kind, path: &str) -> String {
    match kind {
        Kind::Notes => format!("notes-{}", &fingerprint(path)[..12]),
        Kind::ChatGpt => "chatgpt".into(),
        Kind::Claude => "claude".into(),
        Kind::Mail if path.is_empty() || path == "mail" => "mail".into(),
        Kind::Mail => format!("mail-{}", &fingerprint(path)[..12]),
        Kind::Messages => "messages".into(),
    }
}

pub fn dir(data: &Path) -> PathBuf {
    data.join("writing")
}

fn list_path(data: &Path) -> PathBuf {
    dir(data).join("sources.json")
}

fn pieces_path(data: &Path, id: &str) -> PathBuf {
    dir(data).join(format!("{id}.json"))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let staging = path.with_extension(format!("{}.new", std::process::id()));
    std::fs::write(&staging, bytes)?;
    std::fs::rename(staging, path)?;
    Ok(())
}

pub fn sources(data: &Path) -> Vec<Source> {
    let mut list: Vec<Source> = std::fs::read(list_path(data)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    list.sort_by(|a, b| (a.kind, &a.name, &a.id).cmp(&(b.kind, &b.name, &b.id)));
    list
}

pub fn pieces(data: &Path, id: &str) -> Vec<Piece> {
    std::fs::read(pieces_path(data, id)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn all_pieces(data: &Path) -> Vec<(Source, Vec<Piece>)> {
    sources(data).into_iter().map(|s| {
        let p = pieces(data, &s.id);
        (s, p)
    }).collect()
}

pub fn pieces_of(data: &Path, kinds: &[Kind]) -> Vec<(Source, Vec<Piece>)> {
    sources(data)
        .into_iter()
        .filter(|s| kinds.contains(&s.kind))
        .map(|s| {
            let p = pieces(data, &s.id);
            (s, p)
        })
        .collect()
}

pub fn save(data: &Path, kind: Kind, name: &str, path: &str, found: Vec<Piece>, at: u64) -> Result<Source> {
    save_notes(data, kind, name, path, Notes { pieces: found, ..Default::default() }, at)
}

pub fn closed(file: &str) -> bool {
    crate::catalog::is_private(Path::new(file), &home().to_string_lossy())
}

fn name_only(file: &str) -> Piece {
    let title = Path::new(file).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    Piece { title, file: Some(file.to_string()), ..Default::default() }
}

fn close_private(found: Vec<Piece>) -> Vec<Piece> {
    let mut named = std::collections::BTreeSet::new();
    found
        .into_iter()
        .filter_map(|p| match p.file.as_deref().filter(|f| closed(f)) {
            Some(f) => named.insert(f.to_string()).then(|| name_only(f)),
            None => Some(p),
        })
        .collect()
}

pub fn close_private_saved(data: &Path) -> Result<bool> {
    let mut changed = false;
    for s in sources(data).into_iter().filter(|s| s.kind == Kind::Notes) {
        let before = pieces(data, &s.id);
        let after = close_private(before.clone());
        if after == before {
            continue;
        }
        write_atomic(&pieces_path(data, &s.id), &serde_json::to_vec(&after)?)?;
        crate::store::locked(&list_path(data), || -> Result<()> {
            let mut list = sources(data);
            if let Some(mine) = list.iter_mut().find(|l| l.id == s.id) {
                mine.count = after.len();
            }
            write_atomic(&list_path(data), &serde_json::to_vec_pretty(&list)?)
        })??;
        changed = true;
    }
    Ok(changed)
}

pub fn note_paths(data: &Path) -> std::collections::BTreeSet<String> {
    pieces_of(data, &[Kind::Notes]).into_iter().flat_map(|(_, p)| p).filter_map(|p| p.file).collect()
}

pub fn save_notes(data: &Path, kind: Kind, name: &str, path: &str, notes: Notes, at: u64) -> Result<Source> {
    let found = if kind == Kind::Notes { close_private(notes.pieces) } else { notes.pieces };
    let source = Source { id: source_id(kind, path), kind, name: name.into(), path: path.into(), count: found.len(), added: at, skipped: notes.skipped, left_out: notes.left_out };
    write_atomic(&pieces_path(data, &source.id), &serde_json::to_vec(&found)?)?;
    if notes.stamps.is_empty() {
        std::fs::remove_file(stamps_path(data, &source.id)).ok();
    } else {
        write_atomic(&stamps_path(data, &source.id), &serde_json::to_vec(&notes.stamps)?)?;
    }
    crate::store::locked(&list_path(data), || -> Result<()> {
        let mut list = sources(data);
        list.retain(|s| s.id != source.id);
        list.push(source.clone());
        write_atomic(&list_path(data), &serde_json::to_vec_pretty(&list)?)
    })??;
    Ok(source)
}

pub fn remove(data: &Path, id: &str) -> Result<Option<Source>> {
    crate::store::locked(&list_path(data), || -> Result<Option<Source>> {
        let mut list = sources(data);
        let gone = list.iter().position(|s| s.id == id).map(|i| list.remove(i));
        std::fs::remove_file(pieces_path(data, id)).ok();
        std::fs::remove_file(stamps_path(data, id)).ok();
        write_atomic(&list_path(data), &serde_json::to_vec_pretty(&list)?)?;
        Ok(gone)
    })?
}

pub fn writing_hash(data: &Path) -> String {
    let mut h = sha2::Sha256::new();
    for s in sources(data) {
        h.update(format!("{} {} {}\n", s.id, s.count, s.added).as_bytes());
    }
    hex(&h.finalize())
}

pub fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn clip(text: &str, max: usize) -> String {
    let f = flat(text);
    if f.chars().count() <= max {
        return f;
    }
    let cut: String = f.chars().take(max).collect();
    let cut = match cut.rfind(' ') {
        Some(i) if i > max / 2 => cut[..i].to_string(),
        _ => cut,
    };
    format!("{}…", cut.trim_end_matches([',', '.', ';', ':', ' ']))
}

#[derive(Deserialize, Default)]
struct Conversation {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    mapping: Option<BTreeMap<String, GptNode>>,
    #[serde(default)]
    current_node: Option<String>,
    #[serde(default)]
    chat_messages: Option<Vec<ClaudeMessage>>,
}

#[derive(Deserialize, Default)]
struct GptNode {
    #[serde(default)]
    message: Option<GptMessage>,
    #[serde(default)]
    parent: Option<String>,
}

#[derive(Deserialize, Default)]
struct GptMessage {
    #[serde(default)]
    author: Option<GptAuthor>,
    #[serde(default)]
    content: Option<GptContent>,
    #[serde(default)]
    create_time: Option<f64>,
}

#[derive(Deserialize, Default)]
struct GptAuthor {
    #[serde(default)]
    role: Option<String>,
}

#[derive(Deserialize, Default)]
struct GptContent {
    #[serde(default)]
    content_type: Option<String>,
    #[serde(default)]
    parts: Option<Vec<serde_json::Value>>,
}

#[derive(Deserialize, Default)]
struct ClaudeMessage {
    #[serde(default)]
    sender: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    content: Option<Vec<ClaudeBlock>>,
}

#[derive(Deserialize, Default)]
struct ClaudeBlock {
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    text: Option<String>,
}

fn gpt_turn(m: &GptMessage) -> Option<(String, String)> {
    let role = m.author.as_ref()?.role.clone()?;
    let content = m.content.as_ref()?;
    let kind = content.content_type.as_deref().unwrap_or("text");
    if kind != "text" && kind != "multimodal_text" {
        return None;
    }
    let text = content.parts.as_ref()?.iter().filter_map(|p| p.as_str()).collect::<Vec<_>>().join("\n");
    let text = text.trim().to_string();
    (!text.is_empty()).then_some((role, text))
}

fn gpt_thread(mapping: &BTreeMap<String, GptNode>, current: Option<&str>) -> Vec<(String, String)> {
    let mut chain = Vec::new();
    if let Some(mut at) = current.filter(|c| mapping.contains_key(*c)).map(str::to_string) {
        let mut guard = 0;
        while let Some(node) = mapping.get(&at) {
            chain.push(node);
            guard += 1;
            match &node.parent {
                Some(p) if guard <= mapping.len() => at = p.clone(),
                _ => break,
            }
        }
        chain.reverse();
    } else {
        let mut nodes: Vec<(&String, &GptNode)> = mapping.iter().collect();
        nodes.sort_by(|a, b| {
            let t = |n: &GptNode| n.message.as_ref().and_then(|m| m.create_time).unwrap_or(0.0);
            t(a.1).total_cmp(&t(b.1)).then(a.0.cmp(b.0))
        });
        chain = nodes.into_iter().map(|(_, n)| n).collect();
    }
    chain.into_iter().filter_map(|n| n.message.as_ref().and_then(gpt_turn)).collect()
}

fn claude_thread(messages: &[ClaudeMessage]) -> Vec<(String, String)> {
    messages
        .iter()
        .filter_map(|m| {
            let role = match m.sender.as_deref()? {
                "human" => "user",
                "assistant" => "assistant",
                _ => return None,
            };
            let mut text = m.text.clone().unwrap_or_default();
            if text.trim().is_empty() {
                text = m.content.iter().flatten().filter(|b| b.kind.as_deref() == Some("text")).filter_map(|b| b.text.clone()).collect::<Vec<_>>().join("\n");
            }
            let text = text.trim().to_string();
            (!text.is_empty()).then(|| (role.to_string(), text))
        })
        .collect()
}

fn own_turns(turns: Vec<(String, String)>, title: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut previous: Option<(String, String)> = None;
    for (role, text) in turns {
        if role == "user" {
            let context = previous.as_ref().filter(|(r, _)| r == "assistant").map(|(_, t)| t.clone());
            out.push(Piece { context, text: text.clone(), title: title.to_string(), ..Default::default() });
        }
        previous = Some((role, text));
    }
    out
}

pub fn read_export(reader: impl std::io::Read) -> Result<(Kind, Vec<Piece>)> {
    let conversations: Vec<Conversation> = serde_json::from_reader(std::io::BufReader::new(reader)).context("This file isn't a ChatGPT or Claude export. Pick the conversations.json file from the export.")?;
    let kind = if conversations.iter().any(|c| c.mapping.is_some()) {
        Kind::ChatGpt
    } else if conversations.iter().any(|c| c.chat_messages.is_some()) {
        Kind::Claude
    } else {
        bail!("This file isn't a ChatGPT or Claude export. Pick the conversations.json file from the export.");
    };
    let mut out = Vec::new();
    for c in &conversations {
        let title = c.title.clone().or_else(|| c.name.clone()).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "Untitled chat".into());
        let turns = match kind {
            Kind::ChatGpt => c.mapping.as_ref().map(|m| gpt_thread(m, c.current_node.as_deref())).unwrap_or_default(),
            _ => c.chat_messages.as_deref().map(claude_thread).unwrap_or_default(),
        };
        out.extend(own_turns(turns, &title));
    }
    Ok((kind, out))
}

pub fn export_file(path: &Path) -> PathBuf {
    if path.is_dir() { path.join("conversations.json") } else { path.to_path_buf() }
}

pub fn read_export_at(path: &Path) -> Result<(Kind, Vec<Piece>)> {
    let file = export_file(path);
    let f = std::fs::File::open(&file).with_context(|| format!("Couldn't open {}. Pick the conversations.json file from the export.", file.display()))?;
    read_export(f)
}

pub fn strip_front_matter(text: &str) -> &str {
    let t = text.trim_start_matches('\u{feff}');
    if let Some(rest) = t.strip_prefix("---\n").or_else(|| t.strip_prefix("---\r\n")) {
        for marker in ["\n---\n", "\n---\r\n"] {
            if let Some(end) = rest.find(marker) {
                return &rest[end + marker.len()..];
            }
        }
        if let Some(end) = rest.strip_suffix("\n---").map(str::len) {
            return &rest[end..];
        }
    }
    t
}

pub fn note(path: &Path, text: &str) -> Option<Piece> {
    let body = strip_front_matter(text).trim();
    if body.is_empty() {
        return None;
    }
    let heading = body.lines().map(str::trim).find(|l| !l.is_empty()).and_then(|l| l.strip_prefix("# ")).map(|h| h.trim().to_string());
    let title = heading.clone().or_else(|| path.file_stem().map(|s| s.to_string_lossy().to_string())).unwrap_or_default();
    let text = match heading {
        Some(_) => body.lines().skip_while(|l| l.trim().is_empty()).skip(1).collect::<Vec<_>>().join("\n").trim().to_string(),
        None => body.to_string(),
    };
    (!text.is_empty()).then(|| Piece { text, title, file: Some(path.to_string_lossy().to_string()), ..Default::default() })
}

pub fn note_files(root: &Path) -> Scan {
    note_files_saying(root, &|_| {})
}

pub fn note_files_saying(root: &Path, say: &dyn Fn(String)) -> Scan {
    let mut scan = Scan::default();
    let mut folders = 0usize;
    let whole = whole_mac(root);
    let mut stack: Vec<(PathBuf, Option<u8>)> = vec![(root.to_path_buf(), None)];
    while let Some((dir, inside_repo)) = stack.pop() {
        let depth = inside_repo.or_else(|| (whole && dir.join(".git").exists() && !dir.join(".obsidian").exists()).then_some(0));
        let repo = depth.is_some();
        if depth.is_some_and(|d| d > 2) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        folders += 1;
        if folders % 50 == 1 {
            say(if scan.files.is_empty() { "Looking through your folders, waiting for macOS to let me in".to_string() } else { format!("Looking through your folders, {} files found", count(scan.files.len() as u64)) });
        }
        let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries.into_iter().rev() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(e.path()) else { continue };
            if meta.is_dir() {
                if !skip_dir(root, &e.path(), &name) {
                    stack.push((e.path(), depth.map(|d| d + 1)));
                }
                continue;
            }
            let Some(kind) = crate::files::type_of(&e.path()).filter(|_| meta.is_file()) else { continue };
            if whole && (kind == crate::files::Type::Image || (repo && matches!(kind, crate::files::Type::Text | crate::files::Type::Web | crate::files::Type::Sheet)) || (repo && e.path().extension().is_some_and(|x| x == "csv"))) {
                continue;
            }
            let limit = crate::files::max_bytes(kind);
            if meta.len() > limit {
                scan.skipped.push(Skipped { file: e.path().to_string_lossy().to_string(), why: Skip::TooBig { bytes: meta.len(), limit } });
            } else {
                scan.files.push(e.path());
            }
        }
    }
    scan.skipped.sort_by(|a, b| a.file.cmp(&b.file));
    scan.left_out = scan.files.len().saturating_sub(MAX_NOTE_FILES);
    if scan.left_out > 0 {
        scan.files.sort_by_cached_key(|f| std::cmp::Reverse(std::fs::metadata(f).and_then(|m| m.modified()).ok()));
        scan.files.truncate(MAX_NOTE_FILES);
    }
    scan.files.sort();
    scan
}

pub fn read_notes(root: &Path, say: &dyn Fn(String)) -> Result<Notes> {
    read_notes_again(root, &[], &BTreeMap::new(), say)
}

pub fn read_notes_again(root: &Path, before: &[Piece], before_stamps: &BTreeMap<String, u128>, say: &dyn Fn(String)) -> Result<Notes> {
    if !root.is_dir() {
        bail!("{} isn't a folder", root.display());
    }
    let scan = note_files_saying(root, say);
    let files = scan.files;
    let mut kept: BTreeMap<String, Vec<Piece>> = BTreeMap::new();
    for p in before {
        if let Some(f) = &p.file {
            kept.entry(f.clone()).or_default().push(p.clone());
        }
    }
    let stamped: Vec<(PathBuf, String, Option<u128>)> = files.iter().map(|f| (f.clone(), f.to_string_lossy().to_string(), stamp(f))).collect();
    let fresh: Vec<&(PathBuf, String, Option<u128>)> = stamped.iter().filter(|(_, key, _)| !closed(key)).filter(|(_, key, st)| st.is_none() || before_stamps.get(key) != st.as_ref()).collect();
    let plan = if fresh.iter().any(|(f, _, _)| matches!(crate::files::type_of(f), Some(crate::files::Type::Image | crate::files::Type::Pdf))) { crate::ocr::plan(&crate::store::data_dir()) } else { Default::default() };
    let total = fresh.len();
    let done = std::sync::atomic::AtomicUsize::new(0);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, crate::setup::share(if whole_mac(root) { 2 } else { 8 })).min(total.max(1));
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let mut read: Vec<(usize, Vec<Piece>, bool)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let tx = tx.clone();
                let (fresh, plan, done, next) = (&fresh, &plan, &done, &next);
                scope.spawn(move || {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((f, _, _)) = fresh.get(i) else { break };
                        let pieces = crate::files::read_file(f, plan);
                        let empty = std::fs::metadata(f).map(|m| m.len() == 0).unwrap_or(true);
                        let no_text = pieces.is_empty() && !empty && crate::files::type_of(f) != Some(crate::files::Type::Text);
                        out.push((i, pieces, no_text));
                        let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                        if n % 200 == 0 {
                            tx.send(format!("Reading files, {} of {}", count(n as u64), count(total as u64))).ok();
                        }
                    }
                    out
                })
            })
            .collect();
        drop(tx);
        say(format!("Reading files, 0 of {}", count(total as u64)));
        for line in rx {
            say(line);
        }
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    read.sort_by_key(|(i, _, _)| *i);
    let mut by_file: BTreeMap<String, (Vec<Piece>, bool)> = read.into_iter().map(|(i, p, no_text)| (fresh[i].1.clone(), (p, no_text))).collect();
    let mut notes = Notes { skipped: scan.skipped, left_out: scan.left_out, ..Default::default() };
    for (_, key, st) in &stamped {
        let pieces = match by_file.remove(key) {
            Some((pieces, no_text)) => {
                if no_text {
                    notes.skipped.push(Skipped { file: key.clone(), why: Skip::NoText });
                }
                pieces
            }
            None if closed(key) => vec![name_only(key)],
            None => kept.remove(key).unwrap_or_default(),
        };
        if let Some(st) = st
            && !pieces.is_empty()
        {
            notes.stamps.insert(key.clone(), *st);
        }
        notes.pieces.extend(pieces);
    }
    notes.skipped.sort_by(|a, b| a.file.cmp(&b.file));
    Ok(notes)
}

pub fn is_handle(word: &str) -> bool {
    let w = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '+' && c != '@');
    if let Some((user, domain)) = w.split_once('@') {
        return !user.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.');
    }
    let digits = w.chars().filter(|c| c.is_ascii_digit()).count();
    digits >= 7 && w.chars().all(|c| c.is_ascii_digit() || "+-().".contains(c))
}

pub fn scrub(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let words: Vec<String> = line.split(' ').map(str::to_string).collect();
        let joined = join_phone_runs(&words);
        let words: Vec<String> = joined.split(' ').map(scrub_word).collect();
        out.push_str(&words.join(" "));
    }
    out
}

fn wide(c: char) -> bool {
    matches!(c as u32, 0x3000..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF)
}

fn in_address(c: char) -> bool {
    (c.is_alphanumeric() && !wide(c)) || "._%+-".contains(c)
}

fn scrub_word(word: &str) -> String {
    if let Some(at) = word.find('@') {
        let start = word[..at].char_indices().rev().take_while(|(_, c)| in_address(*c)).last().map(|(i, _)| i).unwrap_or(at);
        let after = at + 1;
        let end = word[after..].char_indices().take_while(|(_, c)| in_address(*c)).last().map(|(i, c)| after + i + c.len_utf8()).unwrap_or(after);
        let mut end = end;
        while end > after && word[..end].ends_with(['.', '-', '_']) {
            end -= 1;
        }
        let address = &word[start..end];
        if is_handle(address) {
            return format!("{}them{}", &word[..start], scrub_word(&word[end..]));
        }
        return word.to_string();
    }
    if is_handle(word) { replace_core(word) } else { word.to_string() }
}

fn replace_core(word: &str) -> String {
    let start = word.char_indices().find(|(_, c)| c.is_alphanumeric() || *c == '+' || *c == '(').map(|(i, _)| i).unwrap_or(0);
    let end = word.char_indices().rev().find(|(_, c)| c.is_alphanumeric() || *c == ')').map(|(i, c)| i + c.len_utf8()).unwrap_or(word.len());
    format!("{}them{}", &word[..start], &word[end.max(start)..])
}

fn join_phone_runs(words: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let mut j = i;
        let mut digits = 0;
        while j < words.len() && !words[j].is_empty() && words[j].chars().all(|c| c.is_ascii_digit() || "+-().".contains(c)) && words[j].chars().any(|c| c.is_ascii_digit()) {
            digits += words[j].chars().filter(|c| c.is_ascii_digit()).count();
            j += 1;
        }
        if j - i >= 2 && digits >= 7 {
            out.push("them".into());
            i = j;
        } else {
            out.push(words[i].clone());
            i += 1;
        }
    }
    out.join(" ")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Granted,
    Missing,
    Absent,
}

pub fn access_of(result: std::io::Result<()>) -> Access {
    match result {
        Ok(()) => Access::Granted,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Access::Absent,
        Err(_) => Access::Missing,
    }
}

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
}

pub const FULL_DISK_URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    pub fn scratch(name: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("slf-writing-{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const CHATGPT: &str = r#"[
      {"title": "Garden plans", "current_node": "c", "mapping": {
        "root": {"message": null, "parent": null},
        "a": {"message": {"author": {"role": "user"}, "content": {"content_type": "text", "parts": ["What should I plant in a shady corner?"]}, "create_time": 1}, "parent": "root"},
        "b": {"message": {"author": {"role": "assistant"}, "content": {"content_type": "text", "parts": ["Ferns and hostas both like shade."]}, "create_time": 2}, "parent": "a"},
        "x": {"message": {"author": {"role": "user"}, "content": {"content_type": "text", "parts": ["An abandoned branch"]}, "create_time": 3}, "parent": "b"},
        "c": {"message": {"author": {"role": "user"}, "content": {"content_type": "text", "parts": ["Ferns it is, I like how they look in the rain."]}, "create_time": 4}, "parent": "b"},
        "s": {"message": {"author": {"role": "system"}, "content": {"content_type": "text", "parts": ["hidden"]}}, "parent": null}
      }},
      {"title": null, "mapping": {
        "p": {"message": {"author": {"role": "user"}, "content": {"content_type": "code", "parts": ["print(1)"]}, "create_time": 1}},
        "q": {"message": {"author": {"role": "user"}, "content": {"content_type": "text", "parts": ["A message with no thread pointer", {"asset": 1}]}, "create_time": 2}}
      }}
    ]"#;

    const CLAUDE: &str = r#"[
      {"uuid": "1", "name": "Trip notes", "chat_messages": [
        {"sender": "human", "text": "Help me plan a weekend by the lake."},
        {"sender": "assistant", "text": "Start with a morning swim, then a slow lunch."},
        {"sender": "human", "text": "", "content": [{"type": "text", "text": "Love it, but I'd rather hike first."}, {"type": "image"}]},
        {"sender": "human", "text": "   "}
      ]},
      {"uuid": "2", "name": "", "chat_messages": []}
    ]"#;

    #[test]
    fn a_chatgpt_export_gives_the_users_own_messages_with_the_turn_before() {
        let (kind, pieces) = read_export(CHATGPT.as_bytes()).unwrap();
        assert_eq!(kind, Kind::ChatGpt);
        assert_eq!(pieces.len(), 3);
        assert_eq!(pieces[0], Piece { text: "What should I plant in a shady corner?".into(), title: "Garden plans".into(), ..Default::default() });
        assert_eq!(pieces[1].context.as_deref(), Some("Ferns and hostas both like shade."));
        assert_eq!(pieces[1].text, "Ferns it is, I like how they look in the rain.");
        assert!(pieces.iter().all(|p| p.text != "An abandoned branch" && p.text != "hidden" && p.text != "print(1)"));
        assert_eq!((pieces[2].title.as_str(), pieces[2].text.as_str()), ("Untitled chat", "A message with no thread pointer"));
    }

    #[test]
    fn a_claude_export_gives_the_human_turns() {
        let (kind, pieces) = read_export(CLAUDE.as_bytes()).unwrap();
        assert_eq!(kind, Kind::Claude);
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].context, None);
        assert_eq!(pieces[1].context.as_deref(), Some("Start with a morning swim, then a slow lunch."));
        assert_eq!(pieces[1].text, "Love it, but I'd rather hike first.");
        assert_eq!(pieces[1].title, "Trip notes");
    }

    #[test]
    fn other_json_is_refused_and_a_folder_reads_its_conversations_file() {
        assert!(read_export(r#"[{"hello": 1}]"#.as_bytes()).is_err());
        assert!(read_export("not json".as_bytes()).is_err());
        let dir = scratch("export");
        std::fs::write(dir.join("conversations.json"), CLAUDE).unwrap();
        assert_eq!(read_export_at(&dir).unwrap().1.len(), 2);
        assert!(read_export_at(&dir.join("missing")).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn notes_are_read_from_text_and_markdown_files_only() {
        let dir = scratch("notes");
        std::fs::create_dir_all(dir.join("sub/deeper")).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        std::fs::write(dir.join("b.md"), "---\ntags: x\n---\n# Bread\n\nUse less salt than the recipe says.\n").unwrap();
        std::fs::write(dir.join("a.txt"), "Call the plumber about the slow drain.").unwrap();
        std::fs::write(dir.join("sub/deeper/c.MD"), "Second shelf holds the spare bulbs.").unwrap();
        std::fs::write(dir.join("sub/image.png"), "binary").unwrap();
        std::fs::write(dir.join(".hidden/d.md"), "secret").unwrap();
        std::fs::write(dir.join("empty.md"), "  \n").unwrap();
        std::os::unix::fs::symlink(dir.join("a.txt"), dir.join("link.txt")).unwrap();
        let said = std::cell::RefCell::new(Vec::new());
        let notes = read_notes(&dir, &|s| said.borrow_mut().push(s)).unwrap().pieces;
        let titles: Vec<_> = notes.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(titles, vec!["a", "Bread", "c"]);
        assert_eq!(notes[1].text, "Use less salt than the recipe says.");
        assert!(notes[0].file.as_deref().unwrap().ends_with("a.txt"));
        assert_eq!(said.borrow()[0], "Reading notes, 0 of 5");
        let skipped = read_notes(&dir, &|_| {}).unwrap().skipped;
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].line(), "image.png has no text slf could read.");
        assert!(read_notes(&dir.join("a.txt"), &|_| {}).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn big_pdfs_are_read_and_files_over_their_limit_are_reported() {
        let dir = scratch("big");
        let mut pdf = crate::files::tests::tiny_pdf(&["The boiler was serviced in March."]);
        let tail = pdf.split_off(pdf.len() - 6);
        pdf.extend(format!("%{}\n", "x".repeat(3 * 1024 * 1024)).into_bytes());
        pdf.extend(tail);
        assert!(pdf.len() > 3 * 1024 * 1024);
        std::fs::write(dir.join("manual.pdf"), &pdf).unwrap();
        let huge = std::fs::File::create(dir.join("log.txt")).unwrap();
        huge.set_len(crate::files::max_bytes(crate::files::Type::Text) + 1).unwrap();
        let notes = read_notes(&dir, &|_| {}).unwrap();
        assert_eq!(notes.pieces.len(), 1, "{:?}", notes.skipped);
        assert!(notes.pieces[0].text.contains("boiler was serviced"));
        assert_eq!(notes.skipped.len(), 1);
        assert_eq!(notes.skipped[0].line(), "log.txt is 10 MB, over the 10 MB limit for text files.");
        let data = scratch("big-data");
        let source = save_notes(&data, Kind::Notes, "Box", "/x/Box", notes, 1).unwrap();
        assert_eq!(source.skipped_line().as_deref(), Some("1 file skipped"));
        assert_eq!(sources(&data)[0].skipped, source.skipped);
        std::fs::remove_dir_all(dir).ok();
        std::fs::remove_dir_all(data).ok();
    }

    #[test]
    fn sources_are_saved_listed_and_removed() {
        let data = scratch("sources");
        assert!(sources(&data).is_empty());
        let before = writing_hash(&data);
        let p = vec![Piece { text: "Hello there, this is mine.".into(), ..Default::default() }];
        let s = save(&data, Kind::Notes, "Journal", "/x/Journal", p.clone(), 5).unwrap();
        save(&data, Kind::ChatGpt, "ChatGPT export", "/x/conversations.json", p.clone(), 6).unwrap();
        assert_eq!(s.found(), "1 note");
        assert_eq!(sources(&data).iter().map(|s| s.kind).collect::<Vec<_>>(), vec![Kind::ChatGpt, Kind::Notes]);
        assert_eq!(pieces(&data, &s.id), p);
        assert_ne!(writing_hash(&data), before);
        save(&data, Kind::Notes, "Journal", "/x/Journal", vec![], 7).unwrap();
        assert_eq!(sources(&data).len(), 2);
        assert_eq!(remove(&data, &s.id).unwrap().map(|s| s.kind), Some(Kind::Notes));
        assert!(pieces(&data, &s.id).is_empty());
        assert_eq!(sources(&data).len(), 1);
        std::fs::remove_dir_all(data).ok();
    }

    #[test]
    fn found_counts_read_in_plain_words() {
        assert_eq!(Kind::ChatGpt.found(1204), format!("{} messages you wrote", crate::apple::local_number(1204)));
        assert_eq!(Kind::Notes.found(86), "86 notes");
        assert_eq!(Kind::Mail.found(2310), format!("{} emails you sent", crate::apple::local_number(2310)));
        assert_eq!(Kind::Messages.found(1), "1 message you sent");
        assert_eq!(grouped(1234567), "1,234,567");
        assert_eq!(count(1234567), crate::apple::local_number(1234567));
        assert_eq!(clip("one two three four", 9), "one two…");
    }

    #[test]
    fn addresses_inside_other_scripts_are_cut_out_without_panicking() {
        assert_eq!(scrub("連絡はtaro@example.comまでお願いします"), "連絡はthemまでお願いします");
        assert_eq!(scrub("пишите на почта@сайт.рф"), "пишите на them");
        assert_eq!(scrub("mail me: pat@example.com."), "mail me: them.");
        assert_eq!(scrub("@here and a@b"), "@here and a@b");
        assert_eq!(scrub("café@"), "café@");
    }

    #[test]
    fn handles_become_them() {
        assert_eq!(scrub("mail me at sam@example.com, ok"), "mail me at them, ok");
        assert_eq!(scrub("call (555) 123-4567 now"), "call them now");
        assert_eq!(scrub("text +15551234567."), "text them.");
        assert_eq!(scrub("we met at 10 and left at 11"), "we met at 10 and left at 11");
        assert_eq!(scrub("line one\nit's 2024"), "line one\nit's 2024");
        assert!(is_handle("a@b.co") && !is_handle("@home") && !is_handle("2024"));
    }

    #[test]
    fn permission_errors_are_not_nothing_found() {
        assert_eq!(access_of(Ok(())), Access::Granted);
        assert_eq!(access_of(Err(std::io::Error::from(std::io::ErrorKind::NotFound))), Access::Absent);
        assert_eq!(access_of(Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))), Access::Missing);
    }
}
