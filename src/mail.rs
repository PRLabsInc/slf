use std::path::{Path, PathBuf};

use std::collections::BTreeSet;

use anyhow::{Result, bail};
use mail_parser::{Message, MessageParser};

use crate::messages::contact_id;
use crate::waiting::{Incoming, WINDOW_DAYS, is_noreply};
use crate::writing::{self, Access, Kind, Piece, clip, scrub};

pub const SENT_NAMES: [&str; 5] = ["sent messages", "sent", "sent mail", "sent items", "gesendet"];
pub const MAX_EMAILS: usize = 20_000;
pub const MAX_QUOTE: usize = 1500;

pub fn root() -> PathBuf {
    writing::home().join("Library/Mail")
}

pub fn access_at(root: &Path) -> Access {
    writing::access_of(std::fs::read_dir(root).map(|_| ()))
}

pub fn access() -> Access {
    access_at(&root())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Email {
    pub subject: String,
    pub own: String,
    pub quoted: Option<String>,
    pub contact: Option<String>,
    pub when: Option<u64>,
    pub replies_to: Vec<String>,
}

fn first_address(m: &Message, to: bool) -> Option<String> {
    let a = if to { m.to() } else { m.from() }?;
    a.first()?.address().map(|s| s.trim().to_lowercase())
}

fn when_of(m: &Message) -> Option<u64> {
    m.date().map(|d| d.to_timestamp().max(0) as u64)
}

fn ids(v: &mail_parser::HeaderValue) -> Vec<String> {
    v.as_text_list().map(|l| l.iter().map(|s| s.to_string()).collect()).or_else(|| v.as_text().map(|t| vec![t.to_string()])).unwrap_or_default()
}

fn replies_of(m: &Message) -> Vec<String> {
    let mut out = ids(m.in_reply_to());
    out.extend(ids(m.references()));
    out.sort();
    out.dedup();
    out
}

pub fn is_newsletter(m: &Message) -> bool {
    let precedence = m.header_raw("Precedence").map(|p| p.trim().to_lowercase()).unwrap_or_default();
    m.header_raw("List-Unsubscribe").is_some() || m.header_raw("List-Id").is_some() || precedence == "bulk" || precedence == "list" || precedence == "junk"
}

pub fn emlx_message(bytes: &[u8]) -> &[u8] {
    let Some(nl) = bytes.iter().position(|b| *b == b'\n') else { return bytes };
    match std::str::from_utf8(&bytes[..nl]).ok().and_then(|s| s.trim().parse::<usize>().ok()) {
        Some(n) => {
            let start = nl + 1;
            &bytes[start..start.saturating_add(n).min(bytes.len())]
        }
        None => bytes,
    }
}

fn wrote_line(line: &str) -> bool {
    let l = line.trim();
    (l.starts_with("On ") || l.starts_with("Am ") || l.starts_with("Le ") || l.starts_with("El ")) && (l.ends_with("wrote:") || l.ends_with("schrieb:") || l.ends_with("écrit :") || l.ends_with("escribió:"))
}

fn quote_start(lines: &[&str], i: usize) -> bool {
    let l = lines[i].trim();
    if wrote_line(l) || l == "-----Original Message-----" || l.starts_with("Begin forwarded message") || l.starts_with("---------- Forwarded message") || (l.len() >= 20 && l.chars().all(|c| c == '_')) {
        return true;
    }
    if l.starts_with("On ") && i + 1 < lines.len() && wrote_line(&format!("On {}", lines[i + 1].trim())) {
        return true;
    }
    l.starts_with("From: ") && i > 0 && lines[i - 1].trim().is_empty() && lines[i + 1..].iter().take(4).any(|n| n.trim_start().starts_with("Sent:") || n.trim_start().starts_with("Date:") || n.trim_start().starts_with("Subject:"))
}

fn signature_start(line: &str) -> bool {
    let l = line.trim_end();
    l == "--" || l == "-- " || l.trim().starts_with("Sent from my ") || l.trim().starts_with("Get Outlook for")
}

pub fn split_reply(body: &str) -> (String, Option<String>) {
    let body = body.replace("\r\n", "\n");
    let lines: Vec<&str> = body.lines().collect();
    let mut own = Vec::new();
    let mut quoted = Vec::new();
    let mut cut = lines.len();
    for (i, line) in lines.iter().enumerate() {
        if quote_start(&lines, i) {
            cut = i;
            break;
        }
        if signature_start(line) {
            cut = lines.len();
            for rest in &lines[i..] {
                if rest.trim_start().starts_with('>') {
                    quoted.push(rest.trim_start().trim_start_matches('>').trim());
                }
            }
            break;
        }
        if line.trim_start().starts_with('>') {
            quoted.push(line.trim_start().trim_start_matches('>').trim());
        } else {
            own.push(*line);
        }
    }
    for line in lines.iter().skip(cut + 1) {
        if signature_start(line) && quoted.is_empty() {
            continue;
        }
        if wrote_line(&format!("On {}", line.trim())) {
            continue;
        }
        let t = line.trim_start().trim_start_matches('>').trim_start_matches('>').trim();
        if t.starts_with("From:") || t.starts_with("Sent:") || t.starts_with("To:") || t.starts_with("Cc:") || t.starts_with("Date:") || t.starts_with("Subject:") {
            continue;
        }
        quoted.push(t);
    }
    let own = own.join("\n").trim().to_string();
    let quoted = quoted.join("\n").trim().to_string();
    (own, (!quoted.is_empty()).then_some(quoted))
}

pub fn parse_email(raw: &[u8]) -> Option<Email> {
    let message = MessageParser::default().parse(emlx_message(raw))?;
    message.from()?;
    let subject = message.subject().unwrap_or_default().trim().to_string();
    let body = message.body_text(0)?.to_string();
    let (own, quoted) = split_reply(&body);
    let own = scrub(&own);
    if own.trim().is_empty() {
        return None;
    }
    Some(Email { subject: scrub(&subject), own, quoted: quoted.map(|q| scrub(&q)), contact: first_address(&message, true).map(|a| contact_id(&a)), when: when_of(&message), replies_to: replies_of(&message) })
}

pub fn piece(email: Email, file: Option<String>) -> Piece {
    let mut context = format!("Subject: {}", if email.subject.is_empty() { "(no subject)" } else { &email.subject });
    if let Some(q) = &email.quoted {
        context.push_str("\n\n");
        context.push_str(&clip_lines(q, MAX_QUOTE));
    }
    Piece { context: Some(context), text: email.own, title: if email.subject.is_empty() { "Email".into() } else { email.subject }, file, contact: email.contact, when: email.when, ..Default::default() }
}

fn clip_lines(text: &str, max: usize) -> String {
    if text.chars().count() <= max { text.to_string() } else { clip(text, max) }
}

pub fn in_sent_box(path: &Path) -> bool {
    path.components().any(|c| is_sent_box(&c.as_os_str().to_string_lossy()))
}

fn is_sent_box(name: &str) -> bool {
    let n = name.trim_end_matches(".mbox").trim_end_matches(".imapmbox").to_lowercase();
    SENT_NAMES.contains(&n.as_str())
}

pub fn sent_boxes(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(versions) = std::fs::read_dir(root) else { return out };
    let mut stack: Vec<PathBuf> = versions.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('V'))).collect();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.filter_map(|e| e.ok()) {
            let Ok(meta) = std::fs::symlink_metadata(e.path()) else { continue };
            if !meta.is_dir() {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if is_sent_box(&name) {
                out.push(e.path());
            } else {
                stack.push(e.path());
            }
        }
    }
    out.sort();
    out
}

pub fn emlx_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.filter_map(|e| e.ok()) {
            let Ok(meta) = std::fs::symlink_metadata(e.path()) else { continue };
            if meta.is_dir() {
                stack.push(e.path());
            } else if e.path().extension().is_some_and(|x| x == "emlx") {
                out.push(e.path());
            }
        }
    }
    out.sort();
    out
}

fn is_inbox(name: &str) -> bool {
    let n = name.trim_end_matches(".mbox").trim_end_matches(".imapmbox").to_lowercase();
    n == "inbox" || n == "posteingang"
}

pub fn inboxes(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(versions) = std::fs::read_dir(root) else { return out };
    let mut stack: Vec<PathBuf> = versions.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('V'))).collect();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.filter_map(|e| e.ok()) {
            let Ok(meta) = std::fs::symlink_metadata(e.path()) else { continue };
            if !meta.is_dir() {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if is_inbox(&name) {
                out.push(e.path());
            } else if !is_sent_box(&name) {
                stack.push(e.path());
            }
        }
    }
    out.sort();
    out
}

pub fn incoming(raw: &[u8], replied: &BTreeSet<String>, mine: &BTreeSet<String>) -> Option<Incoming> {
    let m = MessageParser::default().parse(emlx_message(raw))?;
    if m.message_id().is_some_and(|id| replied.contains(id)) {
        return None;
    }
    let from = first_address(&m, false)?;
    if mine.contains(&from) {
        return None;
    }
    let name = m.from().and_then(|a| a.first()).and_then(|a| a.name()).map(|n| n.trim().to_string()).filter(|n| !n.is_empty() && !n.contains('@')).or_else(|| Some(from.clone()));
    let body = m.body_text(0).map(|b| split_reply(&b).0).unwrap_or_default();
    let subject = m.subject().unwrap_or_default().trim().to_string();
    let text = scrub(&if body.trim().is_empty() { subject } else { body });
    let people = m.to().map(|a| a.iter().count()).unwrap_or(1) + m.cc().map(|a| a.iter().count()).unwrap_or(0);
    Some(Incoming {
        source: Kind::Mail,
        contact: contact_id(&from),
        name,
        sender_hint: if is_noreply(&from) { "noreply".into() } else { String::new() },
        text,
        when: when_of(&m)?,
        people,
        newsletter: is_newsletter(&m),
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub pieces: Vec<Piece>,
    pub incoming: Vec<Incoming>,
}

pub fn read_mail(root: &Path, now: u64, say: &dyn Fn(String)) -> Result<Found> {
    match access_at(root) {
        Access::Missing => bail!("slf needs Full Disk Access to read your sent mail"),
        Access::Absent => return Ok(Found::default()),
        Access::Granted => {}
    }
    let since = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(now.saturating_sub(WINDOW_DAYS * 86_400));
    let modified = |f: &PathBuf| std::fs::metadata(f).and_then(|m| m.modified()).unwrap_or(std::time::SystemTime::UNIX_EPOCH);
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = sent_boxes(root).iter().flat_map(|b| emlx_files(b)).map(|f| (modified(&f), f)).collect();
    files.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut found = Found::default();
    let mut replied = BTreeSet::new();
    let mut mine: BTreeSet<String> = BTreeSet::new();
    let total = files.len().min(MAX_EMAILS);
    for (i, (time, f)) in files.iter().enumerate() {
        let keep = i < MAX_EMAILS;
        if !keep && *time < since {
            break;
        }
        if keep && i % 200 == 0 {
            say(format!("Reading sent mail, {} of {}", writing::count(i as u64), writing::count(total as u64)));
        }
        let Ok(raw) = std::fs::read(f) else { continue };
        if let Some(m) = MessageParser::default().parse_headers(emlx_message(&raw)) {
            replied.extend(replies_of(&m));
            mine.extend(first_address(&m, false));
        }
        if keep && let Some(email) = parse_email(&raw) {
            found.pieces.push(piece(email, Some(f.to_string_lossy().to_string())));
        }
    }
    found.pieces.sort_by(|a, b| a.when.cmp(&b.when).then(a.file.cmp(&b.file)));
    for b in inboxes(root) {
        for f in emlx_files(&b) {
            let fresh = std::fs::metadata(&f).and_then(|m| m.modified()).is_ok_and(|t| t >= since);
            if fresh
                && let Ok(raw) = std::fs::read(&f)
                && let Some(i) = incoming(&raw, &replied, &mine)
            {
                found.incoming.push(i);
            }
        }
    }
    Ok(found)
}

fn is_mail_file(path: &Path) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase());
    match ext.as_deref() {
        Some("mbox" | "mbx" | "eml") => true,
        Some(_) => false,
        None => {
            use std::io::Read;
            let mut head = [0u8; 5];
            std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == b"From "
        }
    }
}

pub fn thunderbird() -> Option<PathBuf> {
    let dir = writing::home().join("Library/Thunderbird/Profiles");
    dir.is_dir().then_some(dir)
}

pub const SPARK: &str = "spark";

pub fn spark_app() -> Option<PathBuf> {
    let entries = std::fs::read_dir("/Applications").ok()?;
    entries.flatten().map(|e| e.path()).find(|p| {
        p.extension().is_some_and(|x| x == "app")
            && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("Spark"))
            && std::fs::read(p.join("Contents/Info.plist")).is_ok_and(|b| String::from_utf8_lossy(&b).contains("com.readdle."))
    })
}

pub fn spark_tool() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("SLF_SPARK") {
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    let home = writing::home();
    [PathBuf::from("/usr/local/bin/spark"), PathBuf::from("/opt/homebrew/bin/spark"), home.join(".local/bin/spark"), home.join("bin/spark")].into_iter().find(|p| p.is_file())
}

const SPARK_SETUP: &str = "Spark hasn't let slf in yet. In Spark, open Settings, then AI Agents, choose Setup CLI and set your account to Read. Keep Spark open, then choose Spark here again.";

fn spark_ask(tool: &Path, args: &[&str]) -> Result<serde_json::Value> {
    let out = std::process::Command::new(tool).args(args).arg("--json").stdin(std::process::Stdio::null()).output().map_err(|_| anyhow::anyhow!(SPARK_SETUP))?;
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| anyhow::anyhow!(SPARK_SETUP))?;
    if let Some(m) = value["error"]["message"].as_str() {
        bail!("Spark said: {m} Open Spark and check Settings, then AI Agents, and set your account to Read.");
    }
    if !out.status.success() {
        bail!(SPARK_SETUP);
    }
    Ok(value)
}

fn spark_walk(v: &serde_json::Value, each: &mut dyn FnMut(&serde_json::Map<String, serde_json::Value>)) {
    match v {
        serde_json::Value::Object(m) => {
            each(m);
            m.values().for_each(|c| spark_walk(c, each));
        }
        serde_json::Value::Array(a) => a.iter().for_each(|c| spark_walk(c, each)),
        _ => {}
    }
}

fn spark_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Array(a) => a.iter().map(spark_text).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "),
        serde_json::Value::Object(m) => ["email", "address", "addr", "name"].iter().find_map(|k| m.get(*k).map(spark_text).filter(|s| !s.is_empty())).unwrap_or_default(),
        _ => String::new(),
    }
}

fn spark_field(m: &serde_json::Map<String, serde_json::Value>, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| m.get(*k).map(spark_text).filter(|s| !s.trim().is_empty()))
}

fn spark_addresses(v: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    fn strings(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::String(s) => out.push(s.clone()),
            serde_json::Value::Array(a) => a.iter().for_each(|c| strings(c, out)),
            serde_json::Value::Object(m) => m.values().for_each(|c| strings(c, out)),
            _ => {}
        }
    }
    let mut all = Vec::new();
    strings(v, &mut all);
    for s in all {
        let s = s.trim().to_lowercase();
        if s.contains('@') && !s.contains(char::is_whitespace) && !s.contains(':') && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

const SPARK_BODY: &[&str] = &["body", "body_text", "plain_text", "plain_body", "text", "content"];

pub fn spark_messages(thread: &serde_json::Value, mine: &[String]) -> Vec<(String, Email)> {
    let mut out = Vec::new();
    spark_walk(thread, &mut |m| {
        let Some(body) = spark_field(m, SPARK_BODY) else { return };
        let Some(from) = spark_field(m, &["from", "sender", "from_address", "author"]) else { return };
        let from = from.to_lowercase();
        if !mine.iter().any(|a| from.contains(a.as_str())) {
            return;
        }
        let subject = spark_field(m, &["subject", "title"]).unwrap_or_default();
        let to = spark_field(m, &["to", "recipients", "to_addresses"]).unwrap_or_default();
        let sender = mine.iter().find(|a| from.contains(a.as_str())).cloned().unwrap_or_default();
        let raw = format!("From: {sender}\r\nTo: {}\r\nSubject: {}\r\n\r\n{body}", to.replace(['\r', '\n'], " "), subject.replace(['\r', '\n'], " "));
        let Some(mut email) = parse_email(raw.as_bytes()) else { return };
        email.when = spark_field(m, &["date", "sent_at", "received_at", "created_at", "timestamp"]).and_then(|d| mail_parser::DateTime::parse_rfc3339(&d)).map(|d| d.to_timestamp().max(0) as u64);
        let id = spark_field(m, &["id", "message_id", "pk"]).unwrap_or_else(|| format!("{}{}", email.when.unwrap_or(0), email.subject));
        out.push((id, email));
    });
    out
}

pub fn read_spark(tool: &Path, say: &dyn Fn(String)) -> Result<Vec<Piece>> {
    say("Asking Spark for your mail".into());
    let mine = spark_addresses(&spark_ask(tool, &["accounts"])?);
    if mine.is_empty() {
        bail!(SPARK_SETUP);
    }
    let mut threads: Vec<String> = Vec::new();
    for address in &mine {
        let filter = format!("from:{address}");
        for page in 1..=(MAX_EMAILS / 50) {
            let page = page.to_string();
            let Ok(list) = spark_ask(tool, &["search", "--filter", &filter, "--page", &page, "--page-size", "50"]) else { break };
            let mut found = 0usize;
            spark_walk(&list, &mut |m| {
                if (m.contains_key("subject") || m.contains_key("from"))
                    && let Some(id) = spark_field(m, &["id"])
                {
                    found += 1;
                    if !threads.contains(&id) {
                        threads.push(id);
                    }
                }
            });
            say(format!("Finding the mail you sent in Spark, {} so far", writing::count(threads.len() as u64)));
            if found < 50 || threads.len() >= MAX_EMAILS {
                break;
            }
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut pieces = Vec::new();
    for (i, id) in threads.iter().enumerate() {
        if i % 25 == 0 {
            say(format!("Reading your Spark mail, {} of {}", writing::count(i as u64), writing::count(threads.len() as u64)));
        }
        let Ok(thread) = spark_ask(tool, &["thread", id]) else { continue };
        for (mid, email) in spark_messages(&thread, &mine) {
            if seen.insert(mid) {
                pieces.push(piece(email, None));
            }
        }
    }
    pieces.sort_by(|a, b| a.when.cmp(&b.when).then(a.text.cmp(&b.text)));
    pieces.dedup_by(|a, b| a.when == b.when && a.text == b.text);
    if pieces.len() > MAX_EMAILS {
        pieces.drain(..pieces.len() - MAX_EMAILS);
    }
    if pieces.is_empty() {
        bail!("Spark answered, but slf found no mail you sent. In Spark's Settings, under AI Agents, make sure your account is set to Read.");
    }
    Ok(pieces)
}

pub fn mail_files(path: &Path) -> Vec<PathBuf> {
    if path.is_file() {
        return vec![path.to_path_buf()];
    }
    let mut out = Vec::new();
    let mut stack = vec![(path.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth < 6 {
                    stack.push((p, depth + 1));
                }
            } else if is_mail_file(&p) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn each_message(files: &[PathBuf], seen: &mut dyn FnMut(&Path, &[u8])) {
    for f in files {
        if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("eml")) {
            if let Ok(raw) = std::fs::read(f) {
                seen(f, &raw);
            }
            continue;
        }
        let Ok(file) = std::fs::File::open(f) else { continue };
        for m in mail_parser::mailbox::mbox::MessageIterator::new(std::io::BufReader::new(file)).flatten() {
            seen(f, m.contents());
        }
    }
}

fn gmail_labels(m: &Message) -> Option<String> {
    m.header_raw("X-Gmail-Labels").map(|l| l.to_lowercase())
}

pub fn read_other(path: &Path, say: &dyn Fn(String)) -> Result<Vec<Piece>> {
    let files = mail_files(path);
    if files.is_empty() {
        bail!("slf found no mail there. Choose an .mbox or .eml export from your mail app.");
    }
    say("Looking through that mail".into());
    let mut labelled = false;
    let mut senders: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    each_message(&files, &mut |_, raw| {
        if let Some(m) = MessageParser::default().parse_headers(raw) {
            labelled |= gmail_labels(&m).is_some();
            if !is_newsletter(&m)
                && let Some(a) = first_address(&m, false).filter(|a| !is_noreply(a))
            {
                *senders.entry(a).or_insert(0) += 1;
            }
        }
    });
    let sent_named = |f: &Path| f.file_stem().is_some_and(|s| is_sent_box(&s.to_string_lossy())) || in_sent_box(f);
    let any_named = files.iter().any(|f| sent_named(f));
    let me = senders.iter().max_by_key(|(_, n)| **n).map(|(a, _)| a.clone());
    let mut pieces = Vec::new();
    let mut n = 0usize;
    each_message(&files, &mut |file, raw| {
        n += 1;
        if n % 500 == 0 {
            say(format!("Reading that mail, {} so far", writing::count(n as u64)));
        }
        let Some(m) = MessageParser::default().parse_headers(raw) else { return };
        let mine = match gmail_labels(&m) {
            Some(l) => l.split(',').any(|x| x.trim() == "sent"),
            None => sent_named(file) || (!any_named && !labelled && me.is_some() && first_address(&m, false) == me),
        };
        if mine && let Some(email) = parse_email(raw) {
            pieces.push(piece(email, Some(file.to_string_lossy().to_string())));
        }
    });
    pieces.sort_by(|a, b| a.when.cmp(&b.when).then(a.text.cmp(&b.text)));
    pieces.dedup_by(|a, b| a.when == b.when && a.text == b.text);
    if pieces.len() > MAX_EMAILS {
        pieces.drain(..pieces.len() - MAX_EMAILS);
    }
    Ok(pieces)
}

pub fn read_sent(root: &Path, say: &dyn Fn(String)) -> Result<Vec<Piece>> {
    Ok(read_mail(root, 0, say)?.pieces)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emlx(message: &str) -> Vec<u8> {
        let mut out = format!("{}\n", message.len()).into_bytes();
        out.extend_from_slice(message.as_bytes());
        out.extend_from_slice(b"<?xml version=\"1.0\"?><plist><dict></dict></plist>");
        out
    }

    #[test]
    fn an_export_from_another_mail_app_keeps_only_what_i_sent() {
        let dir = std::env::temp_dir().join(format!("slf-mbox-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let takeout = "From 1@xxx Mon Jan 05 10:00:00 +0000 2026\r\nX-Gmail-Labels: Sent,Important\r\nFrom: Maya <maya@example.com>\r\nTo: Pat <pat@example.com>\r\nSubject: Lunch\r\nDate: Mon, 05 Jan 2026 10:00:00 +0000\r\n\r\nLet's do noon at the usual place.\r\n\r\nFrom 2@xxx Mon Jan 05 11:00:00 +0000 2026\r\nX-Gmail-Labels: Inbox\r\nFrom: Pat <pat@example.com>\r\nTo: Maya <maya@example.com>\r\nSubject: Re: Lunch\r\nDate: Mon, 05 Jan 2026 11:00:00 +0000\r\n\r\nWorks for me.\r\n";
        let all = dir.join("All mail.mbox");
        std::fs::write(&all, takeout).unwrap();
        let got = read_other(&all, &|_| {}).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].text, "Let's do noon at the usual place.");
        let plain = "From - Mon Jan 05 10:00:00 2026\r\nFrom: Maya <maya@example.com>\r\nTo: Pat <pat@example.com>\r\nSubject: Keys\r\n\r\nI left the keys with the neighbor.\r\n";
        let folder = dir.join("Thunder");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("Sent"), plain).unwrap();
        std::fs::write(folder.join("Sent.msf"), "index").unwrap();
        let got = read_other(&folder, &|_| {}).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].text, "I left the keys with the neighbor.");
        std::fs::remove_dir_all(&dir).ok();
    }

    const REPLY: &str = "From: Me <me@example.com>\r\nTo: Pat <pat@example.com>\r\nSubject: Re: Saturday\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nSounds good, I'll bring the folding chairs.\r\nSee you at noon.\r\n\r\n--\r\nSam\r\nCall 555 123 4567\r\n\r\nOn Fri, Mar 3, 2026 at 9:00 AM Pat <pat@example.com> wrote:\r\n> Are you still up for the picnic on Saturday?\r\n> Bring chairs if you can.\r\n";

    #[test]
    fn a_reply_keeps_my_text_and_pairs_it_with_the_quote() {
        let e = parse_email(&emlx(REPLY)).unwrap();
        assert_eq!(e.subject, "Re: Saturday");
        assert_eq!(e.own, "Sounds good, I'll bring the folding chairs.\nSee you at noon.");
        assert_eq!(e.quoted.as_deref(), Some("Are you still up for the picnic on Saturday?\nBring chairs if you can."));
        let p = piece(e, None);
        assert_eq!(p.context.as_deref(), Some("Subject: Re: Saturday\n\nAre you still up for the picnic on Saturday?\nBring chairs if you can."));
    }

    #[test]
    fn sent_mail_and_messages_can_be_cited_and_checked() {
        let dir = std::env::temp_dir().join(format!("slf-mail-cite-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("12.emlx");
        std::fs::write(&file, emlx(REPLY)).unwrap();
        let mail = vec![piece(parse_email(&std::fs::read(&file).unwrap()).unwrap(), Some(file.to_string_lossy().to_string()))];
        let texts = vec![Piece { text: "The spare bike lock code is 2290.".into(), contact: Some("c-1".into()), when: Some(9), ..Default::default() }];
        let index = crate::search::Index::from_pieces([(crate::writing::Kind::Mail, mail.as_slice()), (crate::writing::Kind::Messages, texts.as_slice())]);
        let q = "who brings the folding chairs";
        let cited = crate::search::cite(&index, &index.search(q, 3), q, &crate::search::source_text);
        assert_eq!(cited.len(), 1, "{cited:?}");
        assert_eq!(cited[0].quote, "Sounds good, I'll bring the folding chairs.");
        assert_eq!(cited[0].kind, Some(crate::writing::Kind::Mail));
        let q = "bike lock code";
        let cited = crate::search::cite(&index, &index.search(q, 3), q, &crate::search::source_text);
        assert_eq!(cited.iter().map(|c| (c.kind, c.when)).collect::<Vec<_>>(), vec![(Some(crate::writing::Kind::Messages), Some(9))]);
        std::fs::write(&file, emlx(&REPLY.replace("folding chairs", "camp stools"))).unwrap();
        let q = "who brings the folding chairs";
        assert!(crate::search::cite(&index, &index.search(q, 3), q, &crate::search::source_text).is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn signatures_and_sent_from_lines_are_dropped() {
        assert_eq!(split_reply("Thanks!\n\nSent from my iPhone"), ("Thanks!".to_string(), None));
        assert_eq!(split_reply("Running late.\n-- \nSam Lee\nsam@example.com"), ("Running late.".to_string(), None));
    }

    #[test]
    fn outlook_and_wrapped_quote_headers_are_cut() {
        let outlook = "Works for me.\n\nFrom: Pat\nSent: Monday\nTo: Me\nSubject: Lunch\n\nLunch on Monday?";
        assert_eq!(split_reply(outlook), ("Works for me.".to_string(), Some("Lunch on Monday?".to_string())));
        let wrapped = "Yes please.\n\nOn Mon, Mar 2, 2026 at 10:00 AM Pat Example\n<pat@example.com> wrote:\n> Want the spare key?";
        assert_eq!(split_reply(wrapped), ("Yes please.".to_string(), Some("Want the spare key?".to_string())));
        let original = "Approved.\n-----Original Message-----\nFrom: Pat\nCan you approve this?";
        assert_eq!(split_reply(original), ("Approved.".to_string(), Some("Can you approve this?".to_string())));
    }

    #[test]
    fn an_html_only_email_becomes_plain_text() {
        let html = "From: me@example.com\r\nSubject: Plans\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html><body><p>Let's meet at the <b>library</b> at five.</p></body></html>\r\n";
        let e = parse_email(&emlx(html)).unwrap();
        assert_eq!(e.subject, "Plans");
        assert!(e.own.contains("Let's meet at the library at five."), "{}", e.own);
        assert_eq!(e.quoted, None);
    }

    #[test]
    fn mail_with_no_own_text_is_dropped() {
        let fwd = "From: me@example.com\r\nSubject: Fwd: Receipt\r\n\r\n> Your receipt is attached.\r\n";
        assert_eq!(parse_email(&emlx("Subject: no sender\r\n\r\nThis has no From header at all.\r\n")), None);
        assert_eq!(parse_email(&emlx(fwd)), None);
        assert_eq!(parse_email(b"garbage without headers"), None);
    }

    #[test]
    fn only_sent_mailboxes_are_read() {
        let root = std::env::temp_dir().join(format!("slf-mail-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let sent = root.join("V10/ACCOUNT/Sent Messages.mbox/ID/Data/1/Messages");
        let inbox = root.join("V10/ACCOUNT/INBOX.mbox/ID/Data/Messages");
        let gmail = root.join("V10/OTHER/[Gmail].mbox/Sent Mail.mbox/Messages");
        for d in [&sent, &inbox, &gmail] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(sent.join("1.emlx"), emlx(REPLY)).unwrap();
        std::fs::write(gmail.join("2.emlx"), emlx("From: me@example.com\r\nSubject: Hi\r\n\r\nHappy birthday, have a great one!\r\n")).unwrap();
        std::fs::write(inbox.join("3.emlx"), emlx("From: Someone <someone@example.com>\r\nSubject: Not mine\r\n\r\nSomeone else wrote this.\r\n")).unwrap();
        std::fs::write(sent.join("4.partial.emlx"), b"").unwrap();
        assert_eq!(sent_boxes(&root).len(), 2);
        let pieces = read_sent(&root, &|_| {}).unwrap();
        let texts: Vec<_> = pieces.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, vec!["Sounds good, I'll bring the folding chairs.\nSee you at noon.", "Happy birthday, have a great one!"]);
        assert!(pieces.iter().all(|p| p.file.is_some()));
        assert!(read_sent(&root.join("missing"), &|_| {}).unwrap().is_empty());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn unanswered_mail_in_the_inbox_is_found_and_answered_mail_is_not() {
        let root = std::env::temp_dir().join(format!("slf-mail-in-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let sent = root.join("V10/A/Sent Messages.mbox/Messages");
        let inbox = root.join("V10/A/INBOX.mbox/Messages");
        std::fs::create_dir_all(&sent).unwrap();
        std::fs::create_dir_all(&inbox).unwrap();
        let reply = "From: me@example.com\r\nTo: Pat <pat@example.com>\r\nIn-Reply-To: <q1@example.com>\r\nDate: Tue, 1 Dec 2026 10:00:00 +0000\r\nSubject: Re: Keys\r\n\r\nYes, I have the spare keys with me.\r\n";
        std::fs::write(sent.join("1.emlx"), emlx(reply)).unwrap();
        let answered = "From: Pat <pat@example.com>\r\nTo: me@example.com\r\nMessage-ID: <q1@example.com>\r\nDate: Mon, 30 Nov 2026 10:00:00 +0000\r\nSubject: Keys\r\n\r\nDo you have the spare keys?\r\n";
        let open = "From: Robin Example <robin@example.com>\r\nTo: me@example.com\r\nMessage-ID: <q2@example.com>\r\nDate: Wed, 2 Dec 2026 10:00:00 +0000\r\nSubject: Trip\r\n\r\nCan you send the hotel details?\r\n";
        let news = "From: News <news@shop.example>\r\nTo: me@example.com\r\nList-Unsubscribe: <mailto:u@shop.example>\r\nDate: Wed, 2 Dec 2026 10:00:00 +0000\r\nSubject: Deals\r\n\r\nBig sale this week only.\r\n";
        for (n, m) in [answered, open, news].iter().enumerate() {
            std::fs::write(inbox.join(format!("{n}.emlx")), emlx(m)).unwrap();
        }
        let found = read_mail(&root, 1_796_300_000, &|_| {}).unwrap();
        assert_eq!(found.pieces.len(), 1);
        assert_eq!(found.pieces[0].contact.as_deref(), Some(contact_id("pat@example.com").as_str()));
        assert_eq!(found.pieces[0].when, Some(1_796_119_200));
        let open_items: Vec<_> = found.incoming.iter().map(|i| (i.name.clone(), i.text.clone(), i.newsletter)).collect();
        assert!(open_items.contains(&(Some("Robin Example".into()), "Can you send the hotel details?".into(), false)));
        assert!(open_items.iter().any(|(_, t, n)| t == "Big sale this week only." && *n));
        assert!(!open_items.iter().any(|(_, t, _)| t.contains("spare keys")));
        assert!(!format!("{:?}", found.incoming).contains("robin@example.com"));
        std::fs::remove_dir_all(root).ok();
    }
}
