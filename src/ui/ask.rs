use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{AnyElement, ClickEvent, ClipboardItem, Context, Entity, FontWeight, Window, div, prelude::*, px};

use slf::chat::{self, Action};
use slf::search::{self, Citation, Index};
use slf::writing::{self, Kind};

use super::model::{self, Gen};
use super::parts;
use super::text_input::{InputEvent, TextInput};
use super::theme::p;
use super::{Page, Slf};

pub struct Turn {
    pub question: String,
    pub attachments: Vec<String>,
    pub answer: String,
    pub status: Option<String>,
    pub cites: Vec<Citation>,
    pub busy: bool,
    pub error: Option<String>,
    pub judged: Option<bool>,
    pub rich: Rich,
    pub written: bool,
    pub started: Option<std::time::Instant>,
    pub first_token: Option<std::time::Instant>,
    pub tokens: usize,
    pub tok_per_sec: Option<f32>,
    pub elapsed_secs: Option<f32>,
    pub steps: Vec<Step>,
    pub open: bool,
}

pub struct Step {
    pub label: String,
    pub at: std::time::Instant,
    pub secs: Option<f32>,
}

fn asks_own_name(q: &str) -> bool {
    let low = q.to_lowercase();
    let words: Vec<&str> = low.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).collect();
    let has = |w: &str| words.contains(&w);
    (has("my") && has("name") && (has("what") || has("what's") || has("whats") || has("know") || has("tell")) && words.len() <= 14) || low.trim().trim_end_matches('?') == "who am i"
}

fn plain_error(e: &str) -> String {
    if e.contains("didn't start in time") || e.contains("took too long to start") {
        format!("My model didn't finish loading. That usually means this Mac is short on free memory right now. Close a few heavy apps and press Retry, or pick a smaller model in Settings. ({})", e.trim())
    } else {
        format!("Couldn't write an answer: {e}")
    }
}

pub fn secs_label(secs: f32) -> String {
    if secs < 0.95 { format!("{:.1}s", secs.max(0.1)) } else { format!("{}s", secs.round() as u32) }
}

impl Turn {
    pub fn step(&mut self, label: impl Into<String>) {
        let label = label.into().trim_end_matches('…').trim().to_string();
        if label.is_empty() || self.steps.last().is_some_and(|s| s.label == label) {
            return;
        }
        self.close_step();
        self.steps.push(Step { label, at: std::time::Instant::now(), secs: None });
    }

    fn close_step(&mut self) {
        if let Some(s) = self.steps.last_mut()
            && s.secs.is_none()
        {
            s.secs = Some(s.at.elapsed().as_secs_f32());
        }
    }

    fn note_piece(&mut self) {
        if self.first_token.is_none() {
            self.step(if self.written { "Writing in your voice" } else { "Writing the answer" });
        }
        let now = std::time::Instant::now();
        let first = *self.first_token.get_or_insert(now);
        self.tokens += 1;
        let gen_s = first.elapsed().as_secs_f32().max(0.05);
        self.tok_per_sec = Some(self.tokens as f32 / gen_s);
        if let Some(s) = self.started {
            self.elapsed_secs = Some(s.elapsed().as_secs_f32());
        }
    }

    fn note_done(&mut self) {
        self.close_step();
        if self.tokens == 0 && !self.answer.is_empty() {
            self.tokens = (self.answer.len() / 4).max(1);
        }
        if let Some(first) = self.first_token.or(self.started) {
            let gen_s = first.elapsed().as_secs_f32().max(0.05);
            if self.tokens > 0 {
                self.tok_per_sec = Some(self.tokens as f32 / gen_s);
            }
        }
        if let Some(s) = self.started {
            self.elapsed_secs = Some(s.elapsed().as_secs_f32());
        }
    }

    fn speed_label(&self) -> Option<String> {
        let tps = self.tok_per_sec?;
        let secs = self.elapsed_secs.unwrap_or(0.0);
        Some(format!("{tps:.1} tok/s · {} tok · {secs:.1}s", self.tokens))
    }
}

#[derive(Clone, Debug)]
pub struct Sent {
    pub when: u64,
    pub kind: &'static str,
    pub to: Option<String>,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub enum Rich {
    #[default]
    None,
    Last(Vec<Sent>),
    Range { since: u64, sent: usize, days: usize, people: Vec<(String, usize)>, per_day: Vec<f64>, busiest: Option<(String, usize)> },
}

const NOT_SAVED: &str = "A number not in your contacts";

fn unsaved(kind: &str) -> &'static str {
    if kind == "Mail" { "Someone by email" } else { NOT_SAVED }
}

pub fn tidy(text: &str) -> String {
    text.split_whitespace()
        .map(|w| match w.strip_prefix("https://").or_else(|| w.strip_prefix("http://")) {
            Some(rest) => format!("[link to {}]", rest.split('/').next().unwrap_or(rest).trim_start_matches("www.")),
            None => w.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct SavedTurn {
    question: String,
    #[serde(default)]
    attachments: Vec<String>,
    answer: String,
    #[serde(default)]
    written: bool,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct SavedThread {
    title: String,
    turns: Vec<SavedTurn>,
}

pub struct ChatThread {
    pub title: String,
    pub turns: Vec<Turn>,
}

fn chats_path(data: &std::path::Path) -> std::path::PathBuf {
    data.join("chats.json")
}

fn load_history(data: &std::path::Path) -> Vec<ChatThread> {
    let Ok(bytes) = std::fs::read(chats_path(data)) else {
        return Vec::new();
    };
    let Ok(saved) = serde_json::from_slice::<Vec<SavedThread>>(&bytes) else {
        return Vec::new();
    };
    saved
        .into_iter()
        .filter(|th| !th.turns.is_empty())
        .take(20)
        .map(|th| ChatThread {
            title: th.title,
            turns: th
                .turns
                .into_iter()
                .map(|t| Turn {
                    question: t.question,
                    attachments: t.attachments,
                    answer: t.answer,
                    status: None,
                    cites: Vec::new(),
                    busy: false,
                    error: None,
                    judged: None,
                    rich: Rich::None,
                    written: t.written,
                    started: None,
                    first_token: None,
                    tokens: 0,
                    tok_per_sec: None,
                    elapsed_secs: None,
                    steps: Vec::new(),
                    open: false,
                })
                .collect(),
        })
        .collect()
}

fn save_history(data: &std::path::Path, active: &[Turn], history: &[ChatThread]) {
    let to_saved = |turns: &[Turn]| -> Vec<SavedTurn> {
        turns
            .iter()
            .filter(|t| !t.question.is_empty() && !t.answer.is_empty())
            .map(|t| SavedTurn {
                question: t.question.clone(),
                attachments: t.attachments.clone(),
                answer: t.answer.clone(),
                written: t.written,
            })
            .collect()
    };
    let mut out: Vec<SavedThread> = Vec::new();
    let cur = to_saved(active);
    if let Some(first) = cur.first() {
        out.push(SavedThread { title: writing::clip(&first.question, 38), turns: cur });
    }
    for th in history {
        let ts = to_saved(&th.turns);
        if !ts.is_empty() && !out.iter().any(|x| x.title == th.title && x.turns.len() == ts.len()) {
            out.push(SavedThread { title: th.title.clone(), turns: ts });
        }
        if out.len() >= 20 {
            break;
        }
    }
    if std::fs::create_dir_all(data).is_ok()
        && let Ok(bytes) = serde_json::to_vec(&out)
    {
        std::fs::write(chats_path(data), bytes).ok();
    }
}

fn drop_asked(turns: &mut Vec<Turn>, history: &mut Vec<ChatThread>, keys: &std::collections::BTreeSet<String>) -> bool {
    let before = turns.len() + history.iter().map(|t| t.turns.len()).sum::<usize>();
    turns.retain(|t| !keys.contains(&asked_key(&t.question)));
    for th in history.iter_mut() {
        let first = th.turns.first().map(|t| t.question.clone());
        th.turns.retain(|t| !keys.contains(&asked_key(&t.question)));
        if th.turns.first().map(|t| &t.question) != first.as_ref()
            && let Some(f) = th.turns.first()
        {
            th.title = writing::clip(&f.question, 38);
        }
    }
    history.retain(|th| !th.turns.is_empty());
    before != turns.len() + history.iter().map(|t| t.turns.len()).sum::<usize>()
}

pub fn forget_in_chats(data: &std::path::Path, keys: &std::collections::BTreeSet<String>) {
    let mut history = load_history(data);
    let mut none = Vec::new();
    if drop_asked(&mut none, &mut history, keys) {
        save_history(data, &[], &history);
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Intro {
    #[default]
    Off,
    Hello,
    Mail,
    Access,
    Found,
    Model,
    Own,
}

pub struct Ask {
    pub intro: Intro,
    pub intro_seen: bool,
    pub intro_said: Option<String>,
    pub intro_ack: &'static str,
    pub intro_back: bool,
    pub intro_note: Option<String>,
    pub waking: bool,
    pub input: Entity<TextInput>,
    pub turns: Vec<Turn>,
    pub history: Vec<ChatThread>,
    pub index: Option<Arc<Index>>,
    pub index_of: Vec<(String, usize)>,
    pub scroll: gpui::ScrollHandle,
    pub cancel: Arc<AtomicBool>,
    pub attachments: Vec<std::path::PathBuf>,
    pub recorder: Option<slf::speech::MicRecorder>,
    pub transcribing: bool,
    pub voice_status: Option<String>,
    pub partial_base: String,
    pub heard_target: Option<String>,
    pub last_loud: Option<std::time::Instant>,
    pub peak: f32,
    pub hold_send: bool,
    pub dictation: Option<slf::memos::Dictation>,
    pub speaker: slf::speech::Speaker,
    pub speaking_turn: Option<usize>,
}

impl Ask {
    pub fn new(data: &std::path::Path, cx: &mut Context<Slf>) -> Ask {
        let input = cx.new(|cx| TextInput::new(chat::CHAT_PLACEHOLDER, 4000, cx));
        cx.subscribe(&input, |app: &mut Slf, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Submit) {
                app.ask_now(cx);
            }
            if let InputEvent::Image(ext, bytes) = ev {
                let dir = std::env::temp_dir().join("slf-pasted");
                let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                let path = dir.join(format!("Pasted image {stamp}.{ext}"));
                if std::fs::create_dir_all(&dir).is_ok() && std::fs::write(&path, bytes).is_ok() {
                    app.attach_paths(&[path], cx);
                } else {
                    app.ask.voice_status = Some("I couldn't keep that pasted picture. Try dropping the file here instead.".into());
                    cx.notify();
                }
            }
        })
        .detach();
        Ask {
            intro: Intro::Off,
            intro_seen: false,
            intro_said: None,
            intro_ack: "", intro_back: false, intro_note: None, waking: false,
            input,
            turns: Vec::new(),
            history: load_history(data),
            index: None,
            index_of: Vec::new(),
            scroll: gpui::ScrollHandle::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            attachments: Vec::new(),
            recorder: None,
            transcribing: false,
            voice_status: None,
            partial_base: String::new(),
            heard_target: None,
            last_loud: None,
            peak: 0.0,
            hold_send: false,
            dictation: None,
            speaker: slf::speech::Speaker::default(),
            speaking_turn: None,
        }
    }
}

fn read_attachment(path: &std::path::Path) -> Option<String> {
    if let Some(t) = slf::files::read_text(path).filter(|s| !s.trim().is_empty()) {
        return Some(writing::clip(t.trim(), 8000));
    }
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 2 * 1024 * 1024 {
        return None;
    }
    let raw = std::fs::read(path).ok()?;
    let text = String::from_utf8(raw).ok()?;
    (!text.trim().is_empty()).then(|| writing::clip(text.trim(), 8000))
}

fn gather_external(attachments: &[std::path::PathBuf], urls: &[String], status_tx: Option<&smol::channel::Sender<Option<String>>>) -> (Option<String>, Vec<Citation>) {
    let mut blocks = Vec::new();
    let mut cites = Vec::new();
    for path in attachments {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.display().to_string());
        if let Some(tx) = status_tx {
            tx.try_send(Some(format!("Reading {}…", writing::clip(&name, 42)))).ok();
        }
        if let Some(text) = read_attachment(path) {
            blocks.push(format!("Attached file ({name}):\n{text}"));
            cites.push(Citation { kind: None, title: name, file: Some(path.to_string_lossy().to_string()), page: None, when: None, quote: String::new() });
        } else {
            blocks.push(format!("Attached file ({name}): (could not extract readable text from this file)"));
        }
    }
    if !urls.is_empty() {
        if let Some(tx) = status_tx {
            let label = if urls.len() == 1 {
                format!("Reading {}…", slf::web::host_of(&urls[0]))
            } else {
                format!("Reading {} links…", urls.len())
            };
            tx.try_send(Some(label)).ok();
        }
        let pages = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for u in urls {
                let pages = &pages;
                s.spawn(move || {
                    if let Some(page) = slf::web::fetch(u)
                        && let Ok(mut g) = pages.lock()
                    {
                        g.push(page);
                    }
                });
            }
        });
        for page in pages.into_inner().unwrap_or_default() {
            blocks.push(format!("Web page ({} — {}):\n{}", page.title, page.url, page.text));
            cites.push(Citation { kind: None, title: page.title, file: Some(page.url), page: None, when: None, quote: String::new() });
        }
    }
    if blocks.is_empty() {
        (None, cites)
    } else {
        (Some(blocks.join("\n\n")), cites)
    }
}

fn expand_query(q: &str, prev: Option<&str>) -> String {
    let Some(prev) = prev.map(str::trim).filter(|p| !p.is_empty()) else {
        return q.to_string();
    };
    let low = q.to_lowercase();
    let words: Vec<&str> = low.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let has_ref = words.iter().any(|w| matches!(*w, "it" | "its" | "that" | "those" | "them" | "they" | "this" | "these" | "one" | "ones" | "his" | "her" | "their" | "same" | "else" | "more" | "other" | "another"));
    if words.len() <= 5 || has_ref {
        format!("{prev} {q}")
    } else {
        q.to_string()
    }
}

fn fast_cites(index: &Index, hits: &[search::Hit], q: &str) -> Vec<Citation> {
    let mut out = Vec::new();
    for h in hits {
        let c = &index.chunks[h.chunk];
        if out.iter().any(|o: &Citation| o.file == c.file && o.title == c.title) {
            continue;
        }
        let quote = search::quote(&c.text, q).unwrap_or_default();
        out.push(Citation { kind: c.kind, title: c.title.clone(), file: c.file.clone(), page: c.page, when: c.when, quote });
    }
    out
}

const GENERAL: &str = "[general]";

pub(super) fn clean_answer(s: &str) -> String {
    let t = s.trim();
    if GENERAL.starts_with(t) {
        return String::new();
    }
    let t = t.strip_prefix(GENERAL).unwrap_or(t);
    let kept: Vec<&str> = t.lines().filter(|l| l.trim() != GENERAL).collect();
    let mut out = kept.join("\n").replace(GENERAL, "");
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    out.trim().to_string()
}

fn inline(text: &str) -> gpui::StyledText {
    let mut plain = String::new();
    let mut marks: Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find("**") {
        let after = &rest[open + 2..];
        let Some(close) = after.find("**") else { break };
        plain.push_str(&rest[..open]);
        let from = plain.len();
        plain.push_str(&after[..close]);
        marks.push((from..plain.len(), gpui::HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() }));
        rest = &after[close + 2..];
    }
    plain.push_str(rest);
    let plain = plain.replace('`', "");
    let marks: Vec<_> = marks.into_iter().filter(|(r, _)| r.end <= plain.len() && plain.is_char_boundary(r.start) && plain.is_char_boundary(r.end)).collect();
    gpui::StyledText::new(plain).with_highlights(marks)
}

fn beat() -> f32 {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() % 1600).unwrap_or(0) as f32;
    ((ms / 1600.0 * std::f32::consts::TAU).sin() + 1.0) / 2.0
}

fn numbered(line: &str) -> Option<(&str, &str)> {
    let dot = line.find(". ")?;
    (dot > 0 && dot <= 3 && line[..dot].chars().all(|c| c.is_ascii_digit())).then(|| (&line[..dot + 1], &line[dot + 2..]))
}

pub(super) fn render_answer(text: &str) -> gpui::Div {
    let p = p();
    let code_bg: gpui::Hsla = if p.dark { gpui::rgb(0x111318).into() } else { gpui::rgb(0xf3f4f7).into() };
    let mut col = div().w_full().min_w_0().flex().flex_col().gap(px(8.));
    let mut code: Option<Vec<String>> = None;
    let mut list: Option<gpui::Div> = None;
    let mut para: Vec<String> = Vec::new();
    let flush_para = |col: gpui::Div, para: &mut Vec<String>| {
        if para.is_empty() {
            return col;
        }
        let text = para.join(" ");
        para.clear();
        col.child(div().w_full().min_w_0().child(inline(&text)))
    };
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with("```") {
            match code.take() {
                Some(lines) => {
                    col = col.child(div().w_full().min_w_0().rounded(px(10.)).border_1().border_color(p.line).bg(code_bg).px(px(14.)).py(px(10.)).font_family("Menlo").text_size(px(13.)).line_height(px(19.)).flex().flex_col().children(lines.into_iter().map(|l| div().child(if l.is_empty() { " ".to_string() } else { l }))));
                }
                None => {
                    col = flush_para(col, &mut para);
                    if let Some(l) = list.take() {
                        col = col.child(l);
                    }
                    code = Some(Vec::new());
                }
            }
            continue;
        }
        if let Some(lines) = code.as_mut() {
            lines.push(raw.to_string());
            continue;
        }
        let bullet = line.strip_prefix("- ").or_else(|| line.strip_prefix("• ")).or_else(|| line.strip_prefix("* ")).map(|rest| ("•", rest)).or_else(|| numbered(line));
        if let Some((mark, rest)) = bullet {
            col = flush_para(col, &mut para);
            let row = div().flex().items_start().gap(px(8.)).pl(px(2.)).child(div().flex_none().min_w(px(14.)).text_color(p.soft).child(mark.to_string())).child(div().flex_1().min_w_0().child(inline(rest)));
            list = Some(list.take().unwrap_or_else(|| div().flex().flex_col().gap(px(5.))).child(row));
            continue;
        }
        if let Some(l) = list.take() {
            col = col.child(l);
        }
        if line.is_empty() {
            col = flush_para(col, &mut para);
            continue;
        }
        if line.starts_with('#') {
            col = flush_para(col, &mut para);
            let depth = line.chars().take_while(|c| *c == '#').count();
            let title = line.trim_start_matches('#').trim().replace("**", "");
            col = col.child(div().pt(px(4.)).text_size(px(if depth <= 1 { 18. } else if depth == 2 { 16. } else { 14.5 })).line_height(px(24.)).font_weight(FontWeight::MEDIUM).child(title));
            continue;
        }
        para.push(line.to_string());
    }
    col = flush_para(col, &mut para);
    if let Some(l) = list.take() {
        col = col.child(l);
    }
    if let Some(lines) = code.take() {
        col = col.child(div().w_full().min_w_0().rounded(px(10.)).border_1().border_color(p.line).bg(code_bg).px(px(14.)).py(px(10.)).font_family("Menlo").text_size(px(13.)).line_height(px(19.)).flex().flex_col().children(lines.into_iter().map(|l| div().child(if l.is_empty() { " ".to_string() } else { l }))));
    }
    col
}

pub fn asked_key(question: &str) -> String {
    question.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

pub fn kind_mark(kind: Option<Kind>) -> (&'static str, u32, &'static str) {
    match kind {
        Some(Kind::Mail) => ("M", 0x2f7bf5, "Mail"),
        Some(Kind::Messages) => ("M", 0x34c759, "Messages"),
        Some(Kind::Notes) => ("N", 0xe6b422, "Notes"),
        Some(Kind::ChatGpt) => ("C", 0x3d4148, "ChatGPT"),
        Some(Kind::Claude) => ("C", 0x3d4148, "Claude"),
        None => ("F", 0x5b6472, "Files"),
    }
}

pub fn kind_logo(kind: Option<Kind>) -> super::logos::Logo {
    use super::logos::{self, Logo};
    match kind {
        Some(Kind::Mail) => logos::MAIL,
        Some(Kind::Messages) => logos::MESSAGES,
        Some(Kind::Notes) => logos::NOTES,
        Some(Kind::ChatGpt) => Logo::OpenAi,
        Some(Kind::Claude) => Logo::Claude,
        None => Logo::Folder,
    }
}

pub fn recent_block(data: &std::path::Path, since: u64) -> Option<(String, Rich)> {
    let all = writing::all_pieces(data);
    let mut rows: Vec<(u64, String)> = Vec::new();
    let mut people: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut days: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let today = slf::train::now() / 86_400;
    let first = since / 86_400;
    let mut per_day = vec![0.0; (today.saturating_sub(first) + 1) as usize];
    for (s, pieces) in &all {
        for p in pieces.iter().filter(|p| p.when.is_some_and(|w| w >= since)) {
            let when = p.when.unwrap_or(0);
            let bubbles = if s.kind == Kind::Messages { p.text.lines().filter(|l| !l.trim().is_empty()).count().max(1) } else { 1 };
            if let Some(t) = &p.to {
                *people.entry(t.clone()).or_default() += bubbles;
            }
            *days.entry(slf::apple::local_day(when)).or_default() += bubbles;
            let slot = ((when / 86_400).saturating_sub(first) as usize).min(per_day.len() - 1);
            per_day[slot] += bubbles as f64;
            let mut row = format!("[{} · {}]", slf::apple::local_day(when), s.kind.label());
            if let Some(c) = p.context.as_deref().filter(|c| !c.trim().is_empty()) {
                row.push_str(&format!("\nThey wrote: {}", writing::clip(c.trim(), 300)));
            }
            row.push_str(&format!("\nI wrote{}: {}", p.to.as_deref().map(|t| format!(" to {t}")).unwrap_or_default(), writing::clip(p.text.trim(), 400)));
            rows.push((when, row));
        }
    }
    if rows.is_empty() {
        return None;
    }
    rows.sort_by_key(|(w, _)| std::cmp::Reverse(*w));
    let total = rows.len();
    let sent: usize = days.values().sum();
    let mut ranked: Vec<(String, usize)> = people.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let busiest = days.iter().max_by_key(|(_, n)| **n).map(|(d, n)| (d.clone(), *n));
    let rich = Rich::Range { since, sent, days: days.len(), people: ranked.into_iter().take(5).collect(), per_day, busiest };
    let mut out = format!("Here is everything I wrote since {}, newest first, with what people wrote to me just before. Tell me what I was up to: who I talked with, about what, and anything I promised or planned. Use only this. Keep it short and concrete.\n", slf::apple::local_day(since));
    let mut used = 0;
    for (_, row) in rows {
        if out.len() + row.len() > 7000 {
            break;
        }
        out.push('\n');
        out.push_str(&row);
        out.push('\n');
        used += 1;
    }
    if used < total {
        out.push_str(&format!("\n({} older ones left out.)\n", total - used));
    }
    Some((out, rich))
}

pub fn build_index(data: &std::path::Path) -> Index {
    let all = writing::all_pieces(data);
    let cards = slf::reader::load(data);
    slf::fts::sync_sources(data, &all).ok();
    slf::fts::upsert_cards(data, &cards).ok();
    let notes: Vec<writing::Piece> = cards
        .into_iter()
        .filter(|(_, card)| !card.what.is_empty())
        .map(|(file, card)| writing::Piece { title: std::path::Path::new(&file).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(), text: format!("{}. {}", card.what, card.lines.join(" ")), file: Some(file), when: Some(card.at), ..Default::default() })
        .collect();
    let mut index = Index::from_pieces(all.iter().map(|(s, p)| (s.kind, p.as_slice())).chain(std::iter::once((writing::Kind::Notes, notes.as_slice()))));
    index.mine = slf::profile::owned(&index, slf::profile::owner_name().as_deref());
    index
}

type Tags = std::collections::BTreeMap<String, Vec<&'static str>>;

static READY_INDEX: std::sync::Mutex<Option<Arc<Index>>> = std::sync::Mutex::new(None);
static READY_DOCS: std::sync::Mutex<Option<(Arc<slf::catalog::Catalog>, Arc<Tags>)>> = std::sync::Mutex::new(None);

pub fn share_index(index: &Arc<Index>) {
    if let Ok(mut g) = READY_INDEX.lock() {
        *g = Some(index.clone());
    }
}

pub fn drop_shared() {
    if let Ok(mut g) = READY_INDEX.lock() {
        *g = None;
    }
    if let Ok(mut g) = READY_DOCS.lock() {
        *g = None;
    }
}

pub fn share_docs(catalog: &Arc<slf::catalog::Catalog>, tags: &Arc<Tags>) {
    if let Ok(mut g) = READY_DOCS.lock() {
        *g = Some((catalog.clone(), tags.clone()));
    }
}

pub struct Found {
    pub title: String,
    pub file: String,
    pub what: String,
    pub lines: Vec<String>,
}

pub fn lookup(data: &std::path::Path, q: &str) -> (Option<String>, Vec<Found>) {
    let cached = READY_INDEX.lock().ok().and_then(|g| g.clone());
    let docs = READY_DOCS.lock().ok().and_then(|g| g.clone());
    let cards = slf::reader::load(data);
    let mut files: Vec<(String, String)> = Vec::new();
    if let Some((catalog, tags)) = &docs {
        files.extend(slf::catalog::about(&catalog.docs, tags, q, 6).iter().map(|d| (d.file.clone(), d.title.clone())));
    }
    let linked = files.len();
    let (context, extra_files): (Option<String>, Vec<(String, String)>) = if let Some(index) = cached {
        let hits = index.pick(q, 6, slf::train::now());
        let ef: Vec<(String, String)> = hits.iter().filter_map(|h| index.chunks[h.chunk].file.clone().map(|f| (f, index.chunks[h.chunk].title.clone()))).collect();
        let mut all_files = files.clone();
        all_files.extend(ef.iter().cloned());
        let passages = if linked >= 3 { 2 } else { 4 };
        let ctx = (!hits.is_empty()).then(|| slf::reader::with_facts(&search::context_block(&index, &hits[..hits.len().min(passages)]), &cards, &all_files));
        (ctx, ef)
    } else if let Ok(fts_chunks) = slf::fts::search(data, q, 6)
        && !fts_chunks.is_empty()
    {
        let ef: Vec<(String, String)> = fts_chunks.iter().filter_map(|c| c.file.clone().map(|f| (f, c.title.clone()))).collect();
        let mut all_files = files.clone();
        all_files.extend(ef.iter().cloned());
        let mini = Index::build(fts_chunks);
        let hits: Vec<search::Hit> = (0..mini.chunks.len()).map(|chunk| search::Hit { chunk, score: 1.0 }).collect();
        let passages = if linked >= 3 { 2 } else { 4 };
        let ctx = Some(slf::reader::with_facts(&search::context_block(&mini, &hits[..hits.len().min(passages)]), &cards, &all_files));
        (ctx, ef)
    } else {
        let index = Arc::new(build_index(data));
        share_index(&index);
        let hits = index.pick(q, 6, slf::train::now());
        let ef: Vec<(String, String)> = hits.iter().filter_map(|h| index.chunks[h.chunk].file.clone().map(|f| (f, index.chunks[h.chunk].title.clone()))).collect();
        let mut all_files = files.clone();
        all_files.extend(ef.iter().cloned());
        let passages = if linked >= 3 { 2 } else { 4 };
        let ctx = (!hits.is_empty()).then(|| slf::reader::with_facts(&search::context_block(&index, &hits[..hits.len().min(passages)]), &cards, &all_files));
        (ctx, ef)
    };
    files.extend(extra_files);
    let mut seen = std::collections::BTreeSet::new();
    let found: Vec<Found> = files
        .iter()
        .filter(|(f, _)| seen.insert(f.clone()))
        .take(3)
        .map(|(f, title)| {
            let card = cards.get(f);
            Found { title: title.clone(), file: f.clone(), what: card.map(|c| c.what.clone()).unwrap_or_default(), lines: card.map(|c| c.lines.clone()).unwrap_or_default() }
        })
        .collect();
    (context, found)
}

impl Slf {
    pub fn ensure_index(&mut self, cx: &mut Context<Self>) {
        let read: Vec<(String, usize)> = writing::sources(&self.data).into_iter().map(|s| (s.id, s.count)).collect();
        if self.knows.indexing || self.ask.index_of == read {
            return;
        }
        let fts_ok = slf::fts::is_synced(&self.data, &read);
        let embed_needed = slf::embed::available(&self.data) && slf::embed::vector_count(&self.data) < self.knows.catalog.docs.len().saturating_sub(20);
        if fts_ok && !embed_needed {
            self.ask.index_of = read;
            self.knows.indexed = self.knows.cards.len();
            return;
        }
        self.knows.indexing = true;
        let data = self.data.clone();
        let catalog = self.knows.catalog.clone();
        let had = self.knows.cards.len();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .spawn(async move {
                    let cards = if fts_ok { slf::reader::load(&data) } else { slf::reader::prune(&data).unwrap_or_else(|_| slf::reader::load(&data)) };
                    if !fts_ok {
                        let all = writing::all_pieces(&data);
                        slf::fts::sync_sources(&data, &all).ok();
                        slf::fts::upsert_cards(&data, &cards).ok();
                    }
                    if !catalog.docs.is_empty() {
                        slf::embed::sync_docs(&data, &catalog.docs, &cards).ok();
                    }
                })
                .await;
            this.update(cx, |app, cx| {
                app.ask.index_of = read;
                app.knows.indexed = had;
                app.knows.indexing = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn stop_ask(&mut self, cx: &mut Context<Self>) {
        self.ask.cancel.store(true, Ordering::SeqCst);
        if let Some(t) = self.ask.turns.last_mut()
            && t.busy
        {
            t.busy = false;
            t.status = None;
            t.close_step();
            t.elapsed_secs = None;
            if t.answer.is_empty() {
                t.answer = "Stopped.".into();
            }
        }
        model::Model::asking(false);
        cx.notify();
    }

    pub fn clear_chat(&mut self, cx: &mut Context<Self>) {
        self.ask.cancel.store(true, Ordering::SeqCst);
        let mut prev = std::mem::take(&mut self.ask.turns);
        for t in &mut prev {
            t.busy = false;
            t.status = None;
        }
        if let Some(first) = prev.first() {
            let title = writing::clip(&first.question, 38);
            self.ask.history.insert(0, ChatThread { title, turns: prev });
            self.ask.history.truncate(20);
        }
        save_history(&self.data, &self.ask.turns, &self.ask.history);
        model::Model::asking(false);
        cx.notify();
    }

    pub fn forget_asked(&mut self, keys: &std::collections::BTreeSet<String>, cx: &mut Context<Self>) {
        if self.ask.turns.iter().any(|t| t.busy && keys.contains(&asked_key(&t.question))) {
            self.ask.cancel.store(true, Ordering::SeqCst);
            model::Model::asking(false);
        }
        if drop_asked(&mut self.ask.turns, &mut self.ask.history, keys) {
            save_history(&self.data, &self.ask.turns, &self.ask.history);
            cx.notify();
        }
    }

    pub fn forget_chat(&mut self, which: Option<usize>, cx: &mut Context<Self>) {
        let turns = match which {
            None => {
                self.ask.cancel.store(true, Ordering::SeqCst);
                model::Model::asking(false);
                std::mem::take(&mut self.ask.turns)
            }
            Some(n) if n < self.ask.history.len() => self.ask.history.remove(n).turns,
            Some(_) => return,
        };
        save_history(&self.data, &self.ask.turns, &self.ask.history);
        let keys: std::collections::BTreeSet<String> = turns.iter().map(|t| asked_key(&t.question)).filter(|k| !k.is_empty()).collect();
        super::panel::forget_asked(&keys, cx);
        cx.notify();
    }

    pub fn restore_chat(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.ask.history.len() {
            return;
        }
        self.ask.cancel.store(true, Ordering::SeqCst);
        let chosen = self.ask.history.remove(idx);
        let mut current = std::mem::replace(&mut self.ask.turns, chosen.turns);
        for t in &mut current {
            t.busy = false;
            t.status = None;
        }
        if let Some(first) = current.first() {
            let title = writing::clip(&first.question, 38);
            self.ask.history.insert(0, ChatThread { title, turns: current });
            self.ask.history.truncate(20);
        }
        save_history(&self.data, &self.ask.turns, &self.ask.history);
        model::Model::asking(false);
        self.ask.scroll.scroll_to_bottom();
        cx.notify();
    }

    pub fn retry_last(&mut self, cx: &mut Context<Self>) {
        if self.ask.turns.last().is_some_and(|t| t.busy) {
            return;
        }
        let Some(last) = self.ask.turns.pop() else {
            return;
        };
        self.ask.input.update(cx, |i, cx| i.set_text(&last.question, cx));
        self.ask_now(cx);
    }

    pub fn pick_attachments(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Attach to chat".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update(cx, |app, cx| app.attach_paths(&paths, cx)).ok();
            }
        })
        .detach();
    }

    pub fn attach_paths(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        for p in paths {
            if p.is_file() && !self.ask.attachments.contains(p) && self.ask.attachments.len() < 8 {
                self.ask.attachments.push(p.clone());
            }
        }
        cx.notify();
    }

    pub fn remove_attachment(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.ask.attachments.len() {
            self.ask.attachments.remove(idx);
            cx.notify();
        }
    }

    pub fn type_toward(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(target) = self.ask.heard_target.clone() else { return true };
        let shown = self.ask.input.read(cx).text().to_string();
        if shown == target {
            return true;
        }
        let same = shown.chars().zip(target.chars()).take_while(|(a, b)| a == b).count();
        let keep = if shown.chars().count() > same { same } else { same + 2 };
        let next: String = target.chars().take(keep).collect();
        self.ask.input.update(cx, |i, cx| i.set_text(&next, cx));
        next == target
    }

    pub fn toggle_mic(&mut self, cx: &mut Context<Self>) {
        if self.ask.transcribing {
            return;
        }
        if let Some(rec) = self.ask.recorder.take() {
            let Some(dictation) = self.ask.dictation.take() else {
                cx.notify();
                return;
            };
            self.ask.transcribing = true;
            cx.notify();
            let (tx, rx) = smol::channel::bounded::<String>(1);
            std::thread::spawn(move || {
                let text = dictation.finish();
                drop(rec);
                tx.try_send(text).ok();
            });
            cx.spawn(async move |this, cx| {
                let text = rx.recv().await.unwrap_or_default();
                this.update(cx, |app, cx| {
                    app.ask.transcribing = false;
                    if text.is_empty() {
                        if app.ask.voice_status.is_none() {
                            app.ask.voice_status = Some("Didn't catch any words. Press Speak and try again.".into());
                        }
                    } else {
                        app.ask.heard_target = Some(slf::memos::join_heard(&app.ask.partial_base, &text));
                        cx.spawn(async move |this, cx| {
                            loop {
                                cx.background_executor().timer(std::time::Duration::from_millis(30)).await;
                                if this.update(cx, |app, cx| app.type_toward(cx)).unwrap_or(true) {
                                    break;
                                }
                            }
                            cx.background_executor().timer(std::time::Duration::from_millis(450)).await;
                            this.update(cx, |app, cx| {
                                app.ask.heard_target = None;
                                if app.ask.hold_send {
                                    app.ask.voice_status = Some("I stopped listening. Press Enter to send, or press the orb to add more.".into());
                                } else {
                                    app.ask_now(cx);
                                }
                                cx.notify();
                            })
                            .ok();
                        })
                        .detach();
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
            return;
        }
        self.ask.speaker.stop();
        self.ask.speaking_turn = None;
        let wav = std::env::temp_dir().join(format!("slf-mic-{}.wav", std::process::id()));
        let started = match std::env::var("SLF_SPEAK_FILE") {
            Ok(file) if super::offscreen() => slf::speech::MicRecorder::play(std::path::Path::new(&file), wav),
            _ => slf::speech::MicRecorder::start(wav),
        };
        match started {
            Ok(rec) => {
                let (ptx, prx) = smol::channel::unbounded::<slf::memos::Heard>();
                self.ask.dictation = Some(slf::memos::dictate(&self.data, rec.tap(), move |h| {
                    ptx.try_send(h).ok();
                }));
                self.ask.recorder = Some(rec);
                self.ask.voice_status = None;
                self.ask.heard_target = None;
                self.ask.last_loud = None;
                self.ask.peak = 0.0;
                self.ask.hold_send = false;
                self.ask.partial_base = self.ask.input.read(cx).text().trim().to_string();
                cx.spawn(async move |this, cx| {
                    while let Ok(heard) = prx.recv().await {
                        this.update(cx, |app, cx| {
                            match heard {
                                slf::memos::Heard::Words(text) => {
                                    if app.ask.recorder.is_some() {
                                        app.ask.heard_target = Some(slf::memos::join_heard(&app.ask.partial_base, &text));
                                    }
                                }
                                slf::memos::Heard::Failed(why) => {
                                    app.ask.recorder = None;
                                    app.ask.dictation = None;
                                    app.ask.transcribing = false;
                                    app.ask.voice_status = Some(why);
                                }
                            }
                            cx.notify();
                        })
                        .ok();
                    }
                })
                .detach();
                cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
                        let recording = this
                            .update(cx, |app, cx| {
                                if let Some(level) = app.ask.recorder.as_ref().and_then(|r| r.levels().last().copied()) {
                                    app.ask.peak = app.ask.peak.max(level);
                                    if level > (app.ask.peak * 0.2).max(0.01) {
                                        app.ask.last_loud = Some(std::time::Instant::now());
                                    }
                                }
                                let quiet = app.ask.last_loud.is_some_and(|t| t.elapsed() > std::time::Duration::from_millis(2500));
                                let heard = app.ask.heard_target.as_deref().is_some_and(|t| !t.trim().is_empty() && t.trim() != app.ask.partial_base.trim());
                                let long = app.ask.recorder.as_ref().is_some_and(|r| r.seconds() >= 60);
                                if long || (quiet && heard && !app.intro_asks()) {
                                    app.ask.hold_send = true;
                                }
                                if long || app.ask.recorder.as_ref().is_some_and(|r| r.ended()) || (quiet && heard) {
                                    app.toggle_mic(cx);
                                }
                                let recording = app.ask.recorder.is_some();
                                if recording {
                                    app.type_toward(cx);
                                    cx.notify();
                                }
                                recording
                            })
                            .unwrap_or(false);
                        if !recording {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(e) => {
                self.ask.voice_status = Some(e.to_string());
            }
        }
        cx.notify();
    }

    pub fn toggle_listen(&mut self, turn_idx: usize, text: String, cx: &mut Context<Self>) {
        if self.ask.speaking_turn == Some(turn_idx) {
            self.ask.speaker.stop();
            self.ask.speaking_turn = None;
            cx.notify();
            return;
        }
        self.ask.speaking_turn = Some(turn_idx);
        cx.notify();
        let (tx, rx) = smol::channel::bounded::<()>(1);
        if let Err(e) = self.ask.speaker.speak(&text, move || {
            tx.try_send(()).ok();
        }) {
            self.ask.speaking_turn = None;
            self.ask.voice_status = Some(e.to_string());
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            let _ = rx.recv().await;
            this.update(cx, |app, cx| {
                if app.ask.speaking_turn == Some(turn_idx) {
                    app.ask.speaking_turn = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn stop_listening(&mut self) {
        self.ask.recorder = None;
        self.ask.heard_target = None;
        self.ask.transcribing = false;
        if let Some(d) = self.ask.dictation.take() {
            std::thread::spawn(move || {
                d.finish();
            });
        }
    }

    pub fn ask_now(&mut self, cx: &mut Context<Self>) {
        if self.ask.recorder.is_some() {
            self.stop_listening();
        }
        let raw_q = self.ask.input.read(cx).text().trim().to_string();
        if (raw_q.is_empty() && self.ask.attachments.is_empty()) || self.ask.turns.last().is_some_and(|t| t.busy) {
            return;
        }
        if self.intro_answer(cx) {
            return;
        }
        self.ask.voice_status = None;
        if self.chat_waits() {
            if !self.setup.running && !self.training.running && self.prefs.model_plan == "slf" {
                self.start_setup(cx);
            }
            if self.intro_on() {
                self.ask.voice_status = Some("I'm still waking up. Ask again in a moment.".into());
            }
            cx.notify();
            return;
        }
        let attachments = std::mem::take(&mut self.ask.attachments);
        let attach_names: Vec<String> = attachments.iter().map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string())).collect();
        let q = if raw_q.is_empty() {
            if attachments.len() == 1 {
                "Summarize this attached file and highlight the key details.".to_string()
            } else {
                "Summarize these attached files and highlight the key details.".to_string()
            }
        } else {
            raw_q
        };
        let urls = slf::web::urls_in(&q);
        let prev_q = self.ask.turns.last().map(|t| t.question.clone());
        let mut history: Vec<chat::Turn> = Vec::new();
        for t in self.ask.turns.iter().rev().take(3).rev() {
            if !t.answer.is_empty() && t.error.is_none() {
                history.push(chat::Turn::new("user", &t.question));
                history.push(chat::Turn::new("assistant", &writing::clip(&t.answer, 600)));
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.ask.cancel = cancel.clone();
        self.ask.input.update(cx, |i, cx| i.set_text("", cx));
        self.ask.turns.push(Turn {
            question: q.clone(),
            attachments: attach_names,
            answer: String::new(),
            status: None,
            cites: Vec::new(),
            busy: true,
            error: None,
            judged: None,
            rich: Rich::None,
            written: false,
            started: Some(std::time::Instant::now()),
            first_token: None,
            tokens: 0,
            tok_per_sec: None,
            elapsed_secs: None,
            steps: Vec::new(),
            open: false,
        });
        let at = self.ask.turns.len() - 1;
        let known = self.knows.catalog.docs.len();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
                let busy = this
                    .update(cx, |app, cx| {
                        let busy = app.ask.turns.get(at).is_some_and(|t| t.busy);
                        if busy {
                            cx.notify();
                        }
                        busy
                    })
                    .unwrap_or(false);
                if !busy {
                    break;
                }
            }
        })
        .detach();
        self.ask.scroll.scroll_to_bottom();
        if slf::waiting::asks_what_i_sent_last(&q) {
            let all = writing::pieces_of(&self.data, &[Kind::Mail, Kind::Messages]);
            let mut sent: Vec<Sent> = all.iter().flat_map(|(s, ps)| ps.iter().filter_map(move |p| p.when.map(|w| Sent { when: w, kind: s.kind.label(), to: p.to.clone(), text: p.text.clone() }))).collect();
            sent.sort_by_key(|x| std::cmp::Reverse(x.when));
            sent.truncate(3);
            let answer = match sent.first() {
                None => "slf hasn't read anything you sent yet. Turn on Mail or Messages in Settings.".to_string(),
                Some(first) => format!("You last wrote to {}, {}.", first.to.clone().unwrap_or_else(|| unsaved(first.kind).to_lowercase()), slf::apple::local_moment(first.when).to_lowercase()),
            };
            if let Some(t) = self.ask.turns.get_mut(at) {
                t.rich = Rich::Last(sent);
            }
            if let Some(t) = self.ask.turns.get_mut(at) {
                t.answer = answer;
                t.busy = false;
            }
            cx.notify();
            return;
        }
        if asks_own_name(&q) {
            let answer = match slf::profile::owner_name() {
                Some(name) => format!("Your name is {name}."),
                None => "I don't know your name yet. This Mac's account only has a login name, not a real one.".to_string(),
            };
            if let Some(t) = self.ask.turns.get_mut(at) {
                t.answer = answer;
                t.busy = false;
            }
            cx.notify();
            return;
        }
        if slf::waiting::asks_who_wrote_last(&q) {
            let recent = slf::waiting::latest(&slf::sources::incoming(&self.data), 3);
            let answer = if recent.is_empty() {
                "slf hasn't seen anyone write to you yet. Turn on Mail or Messages in Settings.".to_string()
            } else {
                let lines: Vec<String> = recent.iter().map(|i| format!("{} · {} · {}: \u{201c}{}\u{201d}", slf::waiting::who(i), i.source.label(), slf::apple::local_moment(i.when), slf::waiting::summary(&i.text))).collect();
                format!("{} wrote to you last.\n\n{}", slf::waiting::who(&recent[0]), lines.join("\n"))
            };
            if let Some(t) = self.ask.turns.get_mut(at) {
                t.answer = answer;
                t.busy = false;
            }
            cx.notify();
            return;
        }
        if let Some(action) = chat::writes(&q) {
            if !self.can_answer() {
                if let Some(t) = self.ask.turns.get_mut(at) {
                    t.answer = "slf is still getting its model ready. It finishes by itself.".into();
                    t.busy = false;
                }
                cx.notify();
                return;
            }
            model::Model::asking(true);
            self.model.ensure(self.data.clone(), self.prefs.base.clone());
            if let Some(t) = self.ask.turns.get_mut(at) {
                t.written = true;
                t.step("Reading how you write");
            }
            let data = self.data.clone();
            let lang = self.prefs.language.clone().or_else(|| slf::apple::language(&q));
            let have = self.ask.index.clone();
            let m = self.model.clone();
            let search_q = expand_query(&q, prev_q.as_deref());
            let q_write = q.clone();
            cx.spawn(async move |this, cx| {
                let (turns, cites) = cx
                    .background_executor()
                    .spawn(async move {
                        let pieces: Vec<writing::Piece> = writing::pieces_of(&data, &[Kind::Mail, Kind::Messages]).into_iter().flat_map(|(_, p)| p).collect();
                        let mut system = slf::voice::system_for(lang.as_deref(), None);
                        if let Some(style) = slf::reply::style_block(&pieces) {
                            system.push_str("\n\n");
                            system.push_str(&style);
                        }
                        let (ext_block, mut cites) = gather_external(&attachments, &urls, None);
                        let mut context = ext_block;
                        let local_hits: Option<(Index, Vec<search::Hit>)> = if let Some(index) = have {
                            let h = index.pick(&search_q, 3, slf::train::now());
                            (!h.is_empty()).then(|| ((*index).clone(), h))
                        } else if let Ok(chunks) = slf::fts::search(&data, &search_q, 3)
                            && !chunks.is_empty()
                        {
                            let mini = Index::build(chunks);
                            let h: Vec<search::Hit> = (0..mini.chunks.len()).map(|chunk| search::Hit { chunk, score: 1.0 }).collect();
                            Some((mini, h))
                        } else {
                            None
                        };
                        if let Some((index, hits)) = local_hits {
                            let cards = slf::reader::load(&data);
                            let files: Vec<(String, String)> = hits.iter().filter_map(|h| index.chunks[h.chunk].file.clone().map(|f| (f, index.chunks[h.chunk].title.clone()))).collect();
                            cites.extend(fast_cites(&index, &hits, &search_q));
                            let local_ctx = slf::reader::with_facts(&search::context_block(&index, &hits), &cards, &files);
                            context = Some(match context {
                                Some(ext) => format!("{ext}\n\n{local_ctx}"),
                                None => local_ctx,
                            });
                        }
                        let mut turns = vec![chat::Turn::new("system", &system)];
                        if let Some(ctx) = context {
                            turns[0].content.push_str("\n\nRelevant facts from my files:\n");
                            turns[0].content.push_str(&ctx);
                        }
                        turns.extend(history);
                        turns.push(chat::Turn::new("user", &chat::prompt(action, &q_write)));
                        (turns, cites)
                    })
                    .await;
                if cancel.load(Ordering::SeqCst) {
                    model::Model::asking(false);
                    return;
                }
                this.update(cx, |app, cx| {
                    if let Some(t) = app.ask.turns.get_mut(at) {
                        t.cites = cites;
                    }
                    cx.notify();
                })
                .ok();
                let rx = model::generate_plain(&m, turns, 500);
                while let Ok(g) = rx.recv().await {
                    if cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    let done = matches!(g, Gen::Done(..));
                    this.update(cx, |app, cx| {
                        if let Some(t) = app.ask.turns.get_mut(at) {
                            match g {
                                Gen::Piece(_, s) => {
                                    t.answer = clean_answer(&s);
                                    t.note_piece();
                                }
                                Gen::Done(_, Ok(s)) => {
                                    t.answer = clean_answer(&s);
                                    t.note_done();
                                    t.busy = false;
                                }
                                Gen::Done(_, Err(e)) => {
                                    t.error = Some(e);
                                    t.note_done();
                                    t.busy = false;
                                }
                            }
                        }
                        app.ask.scroll.scroll_to_bottom();
                        cx.notify();
                    })
                    .ok();
                    if done {
                        break;
                    }
                }
                model::Model::asking(false);
            })
            .detach();
            cx.notify();
            return;
        }
        let data = self.data.clone();
        let read: Vec<(String, usize)> = writing::sources(&self.data).into_iter().map(|s| (s.id, s.count)).collect();
        model::Model::asking(true);
        let have = self.ask.index.clone().filter(|_| self.ask.index_of == read);
        let engine = self.can_answer();
        let reads_here = !self.prefs.answer.leaves_mac();
        if engine {
            self.model.ensure(self.data.clone(), self.prefs.base.clone());
        }
        if let Some(t) = self.ask.turns.get_mut(at) {
            t.step(if known > 0 { format!("Searching {} documents, Mail and Messages", writing::count(known as u64)) } else { "Looking through what slf has read".to_string() });
        }
        let m = self.model.clone();
        let m_read = self.model.clone();
        let barred: Vec<String> = self.prefs.wrong_sources.get(&asked_key(&q)).cloned().unwrap_or_default();
        let language = self.prefs.language.clone();
        let (catalog, tags) = (self.knows.catalog.clone(), self.knows.tags.clone());
        let (status_tx, status_rx) = smol::channel::unbounded::<Option<String>>();
        cx.spawn(async move |this, cx| {
            while let Ok(msg) = status_rx.recv().await {
                this.update(cx, |app, cx| {
                    if let Some(t) = app.ask.turns.get_mut(at) {
                        if let Some(m) = msg.as_ref().filter(|m| !m.starts_with("Answering from")) {
                            t.step(m.clone());
                        }
                        t.status = msg;
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        let search_q = expand_query(&q, prev_q.as_deref());
        let prev_ask = prev_q.clone();
        let has_history = !history.is_empty();
        let read_check = read.clone();
        cx.spawn(async move |this, cx| {
            let q2 = search_q.clone();
            let asked = q.clone();
            let (cached_index, cites, context, lead, fresh_cards) = cx
                .background_executor()
                .spawn(async move {
                    let (ext_block, ext_cites) = gather_external(&attachments, &urls, Some(&status_tx));
                    let calendar = if barred.iter().any(|f| f == slf::days::CALENDAR_APP) { None } else { slf::days::for_question(&asked, prev_ask.as_deref()) };
                    let calendar_cite = calendar.as_ref().map(|(_, label)| search::Citation { kind: None, title: "Calendar".into(), file: Some(slf::days::CALENDAR_APP.into()), page: None, when: None, quote: label.clone() });
                    if ext_block.is_none()
                        && let Some(days) = chat::window_days(&asked).or_else(|| chat::window_days(&q2))
                    {
                        let block = recent_block(&data, slf::train::now().saturating_sub(days * 86_400));
                        let (mut context, lead) = match block {
                            Some((c, l)) => (Some(c), l),
                            None => (None, Rich::None),
                        };
                        if let Some((cal, _)) = &calendar {
                            context = Some(match context {
                                Some(c) => format!("{cal}\n{c}"),
                                None => cal.clone(),
                            });
                        }
                        return (have, calendar_cite.into_iter().collect(), context, lead, None);
                    }
                    let (cached_index, search_index, hits): (Option<Arc<Index>>, Index, Vec<search::Hit>) = if let Some(idx) = have {
                        let h = idx.pick(&q2, 6, slf::train::now());
                        let mini_chunks: Vec<search::Chunk> = h.iter().map(|hit| idx.chunks[hit.chunk].clone()).collect();
                        let mini = Index::build(mini_chunks);
                        let mini_hits: Vec<search::Hit> = (0..mini.chunks.len()).map(|chunk| search::Hit { chunk, score: 1.0 }).collect();
                        (Some(idx), mini, mini_hits)
                    } else if slf::fts::is_synced(&data, &read_check) || slf::fts::path(&data).is_file() {
                        let chunks = slf::fts::hybrid_search(&data, &q2, 6).unwrap_or_default();
                        let mini = Index::build(chunks);
                        let h: Vec<search::Hit> = (0..mini.chunks.len()).map(|chunk| search::Hit { chunk, score: 1.0 }).collect();
                        (None, mini, h)
                    } else {
                        let built = Arc::new(build_index(&data));
                        let h = built.pick(&q2, 6, slf::train::now());
                        let mini_chunks: Vec<search::Chunk> = h.iter().map(|hit| built.chunks[hit.chunk].clone()).collect();
                        let mini = Index::build(mini_chunks);
                        let mini_hits: Vec<search::Hit> = (0..mini.chunks.len()).map(|chunk| search::Hit { chunk, score: 1.0 }).collect();
                        (Some(built), mini, mini_hits)
                    };
                    let hits: Vec<search::Hit> = hits.into_iter().filter(|h| !search_index.chunks[h.chunk].file.as_ref().is_some_and(|f| barred.contains(f))).collect();
                    let linked: Vec<&slf::catalog::Doc> = slf::catalog::about(&catalog.docs, &tags, &q2, 6).into_iter().filter(|d| !barred.contains(&d.file)).collect();
                    let mut cites = ext_cites;
                    cites.extend(calendar_cite);
                    cites.extend(fast_cites(&search_index, &hits, &q2));
                    let known: Vec<(Option<String>, String)> = linked.iter().map(|d| (Some(d.file.clone()), d.title.clone())).chain(hits.iter().map(|h| (search_index.chunks[h.chunk].file.clone(), search_index.chunks[h.chunk].title.clone()))).collect();
                    for (file, title) in known {
                        if file.is_some() && !cites.iter().any(|c| c.file == file) {
                            cites.push(search::Citation { kind: None, title, file, page: None, when: None, quote: String::new() });
                        }
                    }
                    let mut cards = slf::reader::load(&data);
                    let files: Vec<(String, String)> = linked.iter().map(|d| (d.file.clone(), d.title.clone())).chain(hits.iter().filter_map(|h| search_index.chunks[h.chunk].file.clone().map(|f| (f, search_index.chunks[h.chunk].title.clone())))).collect();
                    let mut fresh_cards = None;
                    if engine && reads_here {
                        let already_in_context: std::collections::HashSet<&str> = hits
                            .iter()
                            .filter_map(|h| search_index.chunks[h.chunk].file.as_deref())
                            .collect();
                        let mut seen_unread = std::collections::BTreeSet::new();
                        let unread: Vec<&slf::catalog::Doc> = files
                            .iter()
                            .filter(|(f, _)| !cards.contains_key(f) && !already_in_context.contains(f.as_str()) && seen_unread.insert(f.clone()))
                            .filter_map(|(f, _)| catalog.docs.iter().find(|d| d.file == *f && !d.private))
                            .take(2)
                            .collect();
                        if !unread.is_empty() {
                            status_tx.try_send(Some("Starting local model…".into())).ok();
                            if let Ok((e, _)) = m_read.wait(std::time::Duration::from_secs(60)) {
                                let label = if unread.len() == 1 {
                                    format!("Reading {}…", writing::clip(&unread[0].title, 42))
                                } else {
                                    format!("Reading {} and {} more…", writing::clip(&unread[0].title, 34), unread.len() - 1)
                                };
                                status_tx.try_send(Some(label)).ok();
                                let name = slf::train::plain_model(&e.url, &e.model);
                                let ask = |turns: Vec<slf::chat::Turn>, max: u32| slf::chat::complete_batch(&e.url, &name, &turns, max);
                                let batch = std::sync::Mutex::new(slf::reader::Cards::new());
                                std::thread::scope(|s| {
                                    for doc in &unread {
                                        let body = slf::fts::file_text(&data, &doc.file, 6000)
                                            .or_else(|| slf::files::read_text(std::path::Path::new(&doc.file)))
                                            .unwrap_or_default();
                                        let batch = &batch;
                                        let ask = &ask;
                                        s.spawn(move || {
                                            if let Ok(card) = slf::reader::read(doc, &body, slf::train::now(), ask)
                                                && let Ok(mut b) = batch.lock()
                                            {
                                                b.insert(doc.file.clone(), card);
                                            }
                                        });
                                    }
                                });
                                let updates = batch.into_inner().unwrap_or_default();
                                if !updates.is_empty() {
                                    cards = slf::reader::merge_and_save(&data, &updates).unwrap_or_else(|_| {
                                        let mut c = cards;
                                        c.extend(updates);
                                        c
                                    });
                                    fresh_cards = Some(cards.clone());
                                }
                            }
                        }
                        status_tx.try_send(Some("Answering from your files…".into())).ok();
                    }
                    let rollups = slf::rollup::build(&catalog, &cards);
                    let rollup_block = slf::rollup::for_question(&rollups, &q2);
                    let spends = slf::spend::build(&catalog, &cards);
                    let spend_block = slf::spend::for_question(&spends, &q2);
                    let has_facts = files.iter().any(|(f, _)| cards.get(f).is_some_and(|c| !c.lines.is_empty()));
                    let mut context = if !hits.is_empty() {
                        Some(slf::reader::with_facts(&search::context_block(&search_index, &hits[..hits.len().min(if linked.len() >= 3 { 2 } else { 4 })]), &cards, &files))
                    } else if has_facts {
                        Some(slf::reader::with_facts("Relevant facts from your files:\n", &cards, &files))
                    } else {
                        None
                    };
                    if let Some(summary) = rollup_block {
                        context = Some(match context {
                            Some(c) => format!("{summary}\n{c}"),
                            None => summary,
                        });
                    }
                    if let Some(summary) = spend_block {
                        context = Some(match context {
                            Some(c) => format!("{summary}\n{c}"),
                            None => summary,
                        });
                    }
                    if let Some((cal, _)) = calendar {
                        context = Some(match context {
                            Some(c) => format!("{cal}\n{c}"),
                            None => cal,
                        });
                    }
                    if let Some(ext) = ext_block {
                        context = Some(match context {
                            Some(c) => format!("{ext}\n\n{c}"),
                            None => ext,
                        });
                    }
                    (cached_index, cites, context, Rich::None, fresh_cards)
                })
                .await;
            if cancel.load(Ordering::SeqCst) {
                model::Model::asking(false);
                return;
            }
            let none = context.is_none() && !has_history;
            let windowed = chat::window_days(&q).is_some();
            this.update(cx, |app, cx| {
                if let Some(idx) = cached_index {
                    app.ask.index = Some(idx);
                }
                app.ask.index_of = read;
                if let Some(updated) = fresh_cards {
                    app.knows.cards = updated;
                    app.note_cards();
                }
                if let Some(t) = app.ask.turns.get_mut(at) {
                    t.cites = cites.clone();
                    t.rich = lead.clone();
                    let sources = cites.iter().filter_map(|c| c.file.as_ref()).collect::<std::collections::BTreeSet<_>>().len().max(usize::from(!cites.is_empty()));
                    t.step(match sources {
                        0 if none => "Nothing in your files matched".to_string(),
                        0 => "Read what you wrote".to_string(),
                        1 => "Found 1 source".to_string(),
                        n => format!("Found {n} sources"),
                    });
                    if none && (windowed || !engine) {
                        t.answer = if windowed { "slf has nothing you wrote in that stretch.".into() } else { search::NOT_FOUND.into() };
                        t.note_done();
                        t.busy = false;
                    } else if !engine {
                        t.answer = if windowed { "slf adds a summary of what it was all about after your first training.".into() } else if cites.is_empty() { search::NOT_FOUND.into() } else { "Here is what slf found. Full answers start after your first training.".into() };
                        t.busy = false;
                    }
                }
                app.ask.scroll.scroll_to_bottom();
                cx.notify();
            })
            .ok();
            if (none && windowed) || !engine {
                model::Model::asking(false);
                return;
            }
            let context = match (context, slf::profile::owner_name()) {
                (Some(c), Some(name)) => Some(format!("This Mac belongs to {name}. That is the person asking, so \"I\", \"me\" and \"my\" mean {name}.\n\n{c}")),
                (c, _) => c,
            };
            this.update(cx, |app, cx| {
                if let Some(t) = app.ask.turns.get_mut(at) {
                    t.step(if none { "Thinking" } else { "Reading the sources" });
                }
                cx.notify();
            })
            .ok();
            let turns = if none {
                vec![
                    chat::Turn::new("system", "You are slf, a private assistant that runs on this person's Mac. Nothing in their files, mail or messages matched this message, so reply the way a good assistant would in a normal conversation: answer general questions from what you know, react naturally to comments, and keep it short. If they ask about their own documents, money, mail or life, say you couldn't find it in what slf has read so far and that adding the folder in Settings would help. Never invent facts about them. Reply in the language of the message."),
                    chat::Turn::new("user", &q),
                ]
            } else {
                chat::request_with_history(Action::Ask, &history, &q, None, context.as_deref(), language.as_deref())
            };
            let rx = model::generate_plain(&m, turns, if windowed { 600 } else { 450 });
            while let Ok(g) = rx.recv().await {
                if cancel.load(Ordering::SeqCst) {
                    break;
                }
                let done = matches!(g, Gen::Done(..));
                this.update(cx, |app, cx| {
                    if let Some(t) = app.ask.turns.get_mut(at) {
                        match g {
                            Gen::Piece(_, s) => {
                                if s.trim_start().starts_with(GENERAL) {
                                    t.cites.clear();
                                }
                                t.answer = clean_answer(&s);
                                t.note_piece();
                            }
                            Gen::Done(_, Ok(s)) => {
                                if s.trim_start().starts_with(GENERAL) {
                                    t.cites.clear();
                                }
                                let cleaned = clean_answer(&s);
                                if cleaned.is_empty() {
                                    t.error = Some("The local model returned an empty answer. Click Retry or restart slf.".into());
                                } else {
                                    t.answer = cleaned;
                                }
                                t.note_done();
                                t.busy = false;
                            }
                            Gen::Done(_, Err(e)) => {
                                t.error = Some(e);
                                t.note_done();
                                t.busy = false;
                            }
                        }
                    }
                    if done {
                        save_history(&app.data, &app.ask.turns, &app.ask.history);
                    }
                    app.ask.scroll.scroll_to_bottom();
                    cx.notify();
                })
                .ok();
                if done {
                    break;
                }
            }
            model::Model::asking(false);
        })
        .detach();
        cx.notify();
    }

    pub fn drop_source(&mut self, n: usize, file: String, cx: &mut Context<Self>) {
        let Some(t) = self.ask.turns.get_mut(n) else { return };
        t.cites.retain(|c| c.file.as_deref() != Some(file.as_str()));
        let key = asked_key(&t.question);
        let list = self.prefs.wrong_sources.entry(key).or_default();
        if !list.contains(&file) {
            list.push(file);
        }
        self.prefs.save(&self.data);
        cx.notify();
    }

    pub fn judge_answer(&mut self, n: usize, right: bool, cx: &mut Context<Self>) {
        if let Some(t) = self.ask.turns.get_mut(n).filter(|t| t.judged.is_none()) {
            t.judged = Some(right);
            let kind = if t.written { "write" } else { "ask" };
            slf::verdict::record(&self.data, kind, right, slf::train::now()).ok();
            self.snap.verdicts = slf::verdict::load(&self.data);
        }
        cx.notify();
    }

    pub fn active_model_logo(&self) -> super::logos::Logo {
        match &self.prefs.answer {
            super::prefs::Answer::Served { app, model, .. } => super::logos::for_model_name(model, app),
            super::prefs::Answer::Key { model, .. } => super::logos::for_model_name(model, ""),
            super::prefs::Answer::Own => super::logos::for_model_name(&self.active_model_label().0, ""),
        }
    }

    pub fn active_model_label(&self) -> (String, bool) {
        match &self.prefs.answer {
            super::prefs::Answer::Served { app, model, .. } => (format!("{app} · {model}"), true),
            super::prefs::Answer::Key { provider, model, .. } => (format!("{} · {model}", provider.name()), false),
            super::prefs::Answer::Own => {
                if let super::model::State::Ready(e, _) = self.model.get()
                    && slf::models::is_splash(&e.url)
                {
                    return (format!("{} · {}", slf::models::SPLASH, e.model), true);
                }
                let mac = slf::setup::hardware();
                if let Some(b) = self.prefs.answer_model.as_deref().and_then(slf::train::base).filter(|b| slf::train::installed(&self.data) && slf::voice::downloaded(&slf::train::engine_dir(&self.data).join("models"), b)) {
                    return (b.label(), true);
                }
                let prefer_mlx = std::env::var("SLF_ENGINE").is_ok_and(|v| v.eq_ignore_ascii_case("mlx"));
                if !prefer_mlx
                    && slf::llama::binary(&self.data).is_some()
                    && let Some(gguf) = slf::llama::find_local_gguf(&self.data, &mac)
                {
                    let name = gguf.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Local GGUF".into());
                    return (format!("{name} · llama.cpp"), true);
                }
                if let Ok(launch) = slf::train::Launch::installed(&self.data)
                    && let Some(b) = slf::voice::answer_base(&launch.models_dir(), &mac)
                {
                    return (b.label(), true);
                }
                if let Some(r) = &self.snap.latest {
                    let label = slf::train::base(&r.base).map(|b| b.label()).unwrap_or_else(|| r.base.clone());
                    return (label, true);
                }
                if let Some(b) = self.prefs.base.as_deref().and_then(slf::train::base) {
                    return (b.label(), true);
                }
                ("Local model".into(), true)
            }
        }
    }

    fn getting_ready(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let idle = !self.training.running && !self.setup.running && self.setup.error.is_none();
        let running = idle.then(|| slf::models::best(&self.models.served)).flatten();
        let asleep = (idle && running.is_none()).then(|| slf::models::ollama_on_disk().into_iter().next()).flatten();
        let (title, line, share, failed) = if self.training.running {
            let line = match (self.training.paused(), self.training.left_secs()) {
                (false, Some(secs)) => format!("{} · {} left", self.training.step_line(), slf::estimate::label(secs)),
                _ => self.training.step_line(),
            };
            (self.training.headline(), line, Some(self.training.share()), false)
        } else if self.setup.running {
            match self.setup.fetch {
                Some(f) => ("Downloading your model".to_string(), format!("{} · {}%", self.setup.line, (f * 100.0).round() as u32), Some(f), false),
                None => ("Setting up".to_string(), self.setup.line.clone(), None, false),
            }
        } else if let Some(e) = &self.setup.error {
            ("Setup stopped".to_string(), format!("Check that this Mac is online, then try again. {}", e.lines().next().unwrap_or_default().chars().take(140).collect::<String>()), None, true)
        } else {
            let mine = match self.planned_model() {
                Some(b) => format!("{}, {:.1} GB", b.label(), b.download_gb),
                None => "one".to_string(),
            };
            if let Some(s) = &running {
                ("Pick the model slf thinks with".to_string(), format!("Recommended for this Mac: {mine}, a one-time download. I also found {} running in {}.", s.model, s.app), None, true)
            } else if self.ask.waking {
                ("Opening Ollama".to_string(), "I'll start thinking with your model the moment Ollama is up.".to_string(), None, false)
            } else if let Some(m) = &asleep {
                ("Pick the model slf thinks with".to_string(), format!("Recommended for this Mac: {mine}, a one-time download. I also found {m} in Ollama, but Ollama isn't open."), None, true)
            } else {
                ("There's no AI model on this Mac yet".to_string(), format!("Recommended for this Mac: {mine}. It downloads once, then everything runs on this Mac."), None, true)
            }
        };
        let (read, docs) = (self.knows.read(), self.knows.catalog.docs.len());
        let read_pct = if docs > 0 { ((read as f64 / docs as f64) * 100.0).round() as u32 } else { 0 };
        let reading = if self.knows.running.is_some() && docs > 0 {
            Some(format!("Learning your Mac documents · {read_pct}% ({} of {} read)", writing::count(read as u64), writing::count(docs as u64)))
        } else if docs > 0 {
            Some(format!("{read_pct}% learned ({} of {} Mac documents ready)", writing::count(read as u64), writing::count(docs as u64)))
        } else {
            None
        };
        let mut card = parts::card().flex_none().w_full().max_w(px(560.)).mt(px(10.)).p(px(16.)).gap(px(10.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(parts::dot(if failed { p.faint } else { p.accent }, 8.))
                .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(title)),
        );
        if let Some(s) = share {
            card = card.child(parts::meter(s.max(0.02), 6.));
        }
        card = card.child(div().flex().items_start().gap(px(8.)).children((if failed { self.planned_model().map(super::logos::for_base) } else { super::logos::in_text(&line) }).map(|l| super::logos::view(l, 18.))).children(running.as_ref().map(|s| s.app.as_str()).or(asleep.as_ref().map(|_| "Ollama")).filter(|_| !failed).and_then(super::logos::for_app).map(|l| super::logos::view(l, 18.))).child(div().flex_1().min_w_0().text_size(px(13.)).line_height(px(18.)).text_color(p.soft).child(line)));
        if let Some(r) = reading {
            card = card.child(parts::faint(r));
        }
        if failed {
            
            let download = if self.setup.error.is_some() { "Try again" } else { "Recommended for you" };
            let marked = |b: gpui::Stateful<gpui::Div>, logo: super::logos::Logo, text: String| b.child(div().mr(px(7.)).child(super::logos::view(logo, 15.))).child(text);
            let mut row = div().flex().flex_wrap().items_center().gap(px(8.)).child(parts::primary("setup-again", download).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                app.prefs.model_plan = "slf".into();
                app.prefs.save(&app.data);
                app.start_setup(cx);
            })));
            if let Some(s) = running.clone() {
                row = row.child(marked(parts::ghost("setup-use", ""), super::logos::for_model_name(&s.model, &s.app), s.model.clone()).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.use_served(s.clone(), cx))));
            } else if asleep.is_some() {
                row = row.child(marked(parts::ghost("setup-wake", ""), super::logos::Logo::Ollama, "Open Ollama".to_string()).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.open_ollama(cx))));
            }
            card = card.child(
                row
                    .child(parts::ghost("setup-own", "Pick my own").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                        app.prefs.model_plan = "own".into();
                        app.prefs.save(&app.data);
                        app.models.answer_open = true;
                        app.go(Page::Settings, cx);
                        let rows = crate::ui::Spot::ALL.into_iter().filter(|s| s.on(&app.snap.sources)).count().max(1);
                        super::page_scroll_to(614. + 62. * rows as f32);
                    }))),
            );
        }
        card.into_any_element()
    }

    pub fn ask_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let surface: gpui::Hsla = if p.dark { gpui::rgb(0x131519).into() } else { gpui::rgb(0xf7f8fa).into() };
        let user_bg: gpui::Hsla = if p.dark { gpui::rgb(0x1c1f26).into() } else { gpui::rgb(0xf0f2f6).into() };
        let _ = surface;
        let pill_bg: gpui::Hsla = if p.dark { gpui::rgb(0x181b21).into() } else { gpui::rgb(0xf3f4f7).into() };
        self.ask.input.update(cx, |i, _| i.styled(px(16.), p.text, p.faint, p.accent, p.tint_strong));
        let mut talk = div().flex().flex_col().gap(px(46.)).pb(px(20.));
        let turns_len = self.ask.turns.len();
        let empty = self.ask.turns.is_empty();
        let waits = self.chat_waits();
        let ready_card = waits.then(|| self.getting_ready(cx));
        self.intro_begin(cx);
        self.intro_tick(cx);
        let intro = self.intro_on();
        let asks = self.intro_asks();
        self.ask.input.update(cx, |i, _| i.set_placeholder(if asks { "Type it, or press the orb and say it" } else { chat::CHAT_PLACEHOLDER }));
        if intro {
            talk = talk.child(self.intro_view(cx));
        } else if empty {
            let prompt_card = |id: &'static str, title: &'static str, sub: &'static str, q: &'static str, cx: &mut Context<Self>| {
                div()
                    .id(id)
                    .flex_1()
                    .min_w(px(240.))
                    .p(px(14.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(p.line)
                    .bg(surface)
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .cursor_pointer()
                    .hover(move |s| s.border_color(p.field).bg(p.hover))
                    .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(title))
                    .child(div().text_size(px(12.)).text_color(p.soft).child(sub))
                    .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.ask_example(q, cx)))
            };
            let asking = !self.training.running && !self.setup.running && self.setup.error.is_none() && !self.ask.waking;
            let first = slf::profile::owner_name().and_then(|n| n.split_whitespace().next().map(str::to_string));
            let headline = match first {
                _ if waits && asking => "One thing before we start".to_string(),
                _ if waits => "slf is getting ready".to_string(),
                Some(name) => format!("What can I help with, {name}?"),
                None => "What can I help with?".to_string(),
            };
            let docs = self.knows.catalog.docs.len();
            let has_data = docs > 0 || self.snap.read() > 0;
            let subline = if waits && asking {
                "slf needs an AI model on this Mac to think with. Choose one below and Chat opens by itself.".to_string()
            } else if waits {
                "slf runs its own AI on this Mac, so the first setup takes a few minutes. Chat opens by itself when it is done.".to_string()
            } else if !has_data {
                "Pick a folder to get started, or drop any file below to ask about it right away.".to_string()
            } else if docs > 0 {
                format!("Private on-device search across {} documents, Mail & Messages — plus any file you drop or link you paste.", writing::count(docs as u64))
            } else {
                "Private on-device search across your Mail, Messages & files — plus any file you drop or link you paste.".to_string()
            };
            let action_card = |id: &'static str, title: &'static str, sub: &'static str| {
                div()
                    .id(id)
                    .flex_1()
                    .flex_basis(px(0.))
                    .min_w_0()
                    .p(px(14.))
                    .rounded(px(14.))
                    .bg(surface)
                    .border_1()
                    .border_color(p.line)
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .cursor_pointer()
                    .hover(move |s| s.border_color(p.accent).bg(p.hover))
                    .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(title))
                    .child(div().text_size(px(12.)).text_color(p.soft).child(sub))
            };
            let cards_grid = if !has_data {
                div()
                    .w_full()
                    .pt(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .gap(px(10.))
                            .child(action_card("onboard-folder", "Add a folder", "Pick any folder of PDFs, docs, or notes").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                                app.turn_on(super::reading::Spot::Folders, cx);
                            })))
                            .child(action_card("onboard-mac", "Read my whole Mac", "Scan documents across your home folder").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                                app.queue_read(super::reading::Spot::Folders, slf::sources::Pick::Folder(slf::writing::home()), cx);
                            }))),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(10.))
                            .child(action_card("onboard-mail", "Connect Mail & Messages", "Search emails and texts privately").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                                app.go(Page::Settings, cx);
                            })))
                            .child(action_card("onboard-attach", "Ask about a file now", "Attach a PDF, doc, or image to this chat").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                                app.pick_attachments(cx);
                            }))),
                    )
            } else if waits {
                div()
            } else {
                div()
                    .w_full()
                    .pt(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .gap(px(10.))
                            .child(prompt_card("c-ins", "Car insurance expiry", "Check renewal dates across policies", "When does my car insurance end?", cx))
                            .child(prompt_card("c-pass", "Find my passport", "Pull details from identity docs", "Find my passport", cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(10.))
                            .child(prompt_card("c-last", "Who wrote to me last?", "Latest across Mail & Messages", "Who wrote to me last?", cx))
                            .child(prompt_card("c-write", "Draft a quick note", "Written in your own voice", "Write a note saying I'm running ten minutes late", cx)),
                    )
            };
            talk = talk
                .items_center()
                .pt(px(88.))
                .gap(px(14.))
                .child(div().text_size(px(24.)).line_height(px(30.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(headline))
                .child(div().max_w(px(520.)).text_center().text_size(px(14.)).line_height(px(20.)).text_color(p.soft).child(subline))
                .children(ready_card)
                .child(cards_grid)
                .children((!self.ask.history.is_empty()).then(|| {
                    div()
                        .id("earlier-chats")
                        .pt(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(13.))
                        .text_color(p.faint)
                        .child("Your earlier chats are saved on this Mac.")
                        .child(div().id("open-recent").text_color(p.accent).cursor_pointer().child("Open Recent").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                            app.recent_open = true;
                            cx.notify();
                        })))
                }));
        }
        let late_card = (waits && !empty).then(|| self.getting_ready(cx));
        for (n, t) in self.ask.turns.iter().enumerate() {
            let mut user_col = div().w_full().flex().flex_col().items_start().gap(px(6.));
            if !t.attachments.is_empty() {
                let mut chips = div().flex().flex_wrap().gap(px(6.));
                for name in &t.attachments {
                    chips = chips.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(p.line)
                            .bg(pill_bg)
                            .text_size(px(12.))
                            .text_color(p.soft)
                            .child(writing::clip(name, 32)),
                    );
                }
                user_col = user_col.child(chips);
            }
            user_col = user_col.child(div().text_size(px(15.)).line_height(px(22.)).text_color(p.soft).child(t.question.clone()));
            let asked = div().flex().child(user_col);
            let mut doing: Option<gpui::Div> = None;
            let mut worked: Option<gpui::Div> = None;
            let mut a = div().w_full().min_w_0().flex().flex_col().gap(px(12.)).text_size(px(16.)).line_height(px(24.)).text_color(p.text);
            if !t.steps.is_empty() {
                let step_row = |s: &Step, live: bool| {
                    let took = match s.secs {
                        Some(secs) => secs_label(secs),
                        None => secs_label(s.at.elapsed().as_secs_f32()),
                    };
                    div()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .child(if live { parts::dot(p.accent.opacity(0.4 + 0.6 * beat()), 7.).into_any_element() } else { parts::icon("check", 11., p.faint).into_any_element() })
                        .child(div().text_color(if live { p.text } else { p.soft }).child(s.label.clone()))
                        .child(div().text_size(px(12.)).text_color(p.faint).child(took))
                };
                if t.busy {
                    let last = t.steps.len() - 1;
                    let mut trace = div().flex().flex_col().gap(px(3.));
                    for (i, s) in t.steps.iter().enumerate() {
                        if i == last || t.answer.is_empty() {
                            trace = trace.child(step_row(s, i == last));
                        }
                    }
                    doing = Some(trace);
                } else {
                    let total = t.elapsed_secs.unwrap_or_else(|| t.steps.iter().filter_map(|s| s.secs).sum());
                    let mut trace = div().flex().flex_col().gap(px(3.)).child(
                        div()
                            .id(("worked", n))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(13.))
                            .line_height(px(20.))
                            .text_color(p.soft)
                            .cursor_pointer()
                            .hover(move |s| s.text_color(p.text))
                            .child(format!("Worked for {}", secs_label(total)))
                            .child(div().text_color(p.faint).child(if t.open { "⌄" } else { "›" }))
                            .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                                if let Some(t) = app.ask.turns.get_mut(n) {
                                    t.open = !t.open;
                                }
                                cx.notify();
                            })),
                    );
                    if t.open {
                        for s in &t.steps {
                            trace = trace.child(step_row(s, false));
                        }
                        if let Some(speed) = t.speed_label() {
                            trace = trace.child(div().pl(px(20.)).text_size(px(12.)).text_color(p.faint).child(speed));
                        }
                    }
                    worked = Some(trace);
                }
            }
            match &t.rich {
                Rich::None => {}
                Rich::Last(sent) => {
                    a = a.child(div().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::MEDIUM).child(t.answer.clone()));
                    let mut list = parts::card().overflow_hidden();
                    for (i, m) in sent.iter().enumerate() {
                        let who = m.to.clone().unwrap_or_else(|| unsaved(m.kind).to_string());
                        list = list.child(
                            div()
                                .flex()
                                .items_start()
                                .gap(px(12.))
                                .px(px(16.))
                                .py(px(12.))
                                .when(i + 1 < sent.len(), |d| d.border_b_1().border_color(p.row))
                                .child(parts::avatar(&if m.to.is_some() { parts::initials(&who) } else { "#".to_string() }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .child(div().flex().items_center().gap(px(8.)).child(div().font_weight(FontWeight::MEDIUM).child(who)).child(parts::faint(format!("{} · {}", m.kind, slf::apple::local_moment(m.when)))))
                                        .child(div().flex().child(div().max_w(px(540.)).bg(user_bg).rounded(px(12.)).px(px(12.)).py(px(7.)).child(writing::clip(&tidy(&m.text), 220)))),
                                ),
                        );
                    }
                    a = a.child(list);
                }
                Rich::Range { since, sent, days, people, per_day, busiest } => {
                    let tile = |big: String, label: String| parts::card().flex_1().min_w(px(130.)).p(px(14.)).gap(px(2.)).child(div().text_size(px(24.)).line_height(px(28.)).font_weight(FontWeight::MEDIUM).child(big)).child(parts::small(label));
                    let mut tiles = div().flex().gap(px(10.)).child(tile(writing::count(*sent as u64), "messages and emails you sent".into())).child(tile(writing::count(*days as u64), "days you wrote on".into()));
                    if let Some((day, n)) = busiest {
                        tiles = tiles.child(tile(day.clone(), format!("your busiest day, with {n}")));
                    }
                    a = a.child(div().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::MEDIUM).child(format!("Since {}", slf::apple::local_day(*since)))).child(tiles);
                    if per_day.len() > 1 {
                        a = a.child(
                            parts::card()
                                .p(px(14.))
                                .gap(px(8.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("What you sent, day by day"))
                                .child(super::chart::chart(vec![super::chart::Line { color: p.good, points: per_day.clone(), fill: true }], 90., true, &p))
                                .child(div().flex().justify_between().child(parts::faint(slf::apple::local_day(*since))).child(parts::faint("Today"))),
                        );
                    }
                    if !people.is_empty() {
                        let mut row = div().flex().flex_wrap().gap(px(8.));
                        for (name, n) in people {
                            row = row.child(div().flex().items_center().gap(px(8.)).pl(px(6.)).pr(px(12.)).py(px(5.)).rounded(px(20.)).border_1().border_color(p.line).child(parts::avatar(&parts::initials(name))).child(div().font_weight(FontWeight::MEDIUM).child(name.clone())).child(parts::faint(format!("{n} sent"))));
                        }
                        a = a.child(div().flex().flex_col().gap(px(8.)).child(parts::small("Who you wrote to")).child(row));
                    }
                }
            }
            if matches!(t.rich, Rich::Last(_)) {
            } else if !t.answer.is_empty() {
                if matches!(t.rich, Rich::Range { .. }) {
                    a = a.child(parts::small("What it was about"));
                }
                let plain = !t.answer.contains("```") && !t.answer.lines().any(|l| {
                    let l = l.trim_start();
                    l.starts_with("- ") || l.starts_with("* ") || l.starts_with('#') || numbered(l).is_some()
                });
                let big = n + 1 == turns_len && matches!(t.rich, Rich::None) && t.answer.len() <= 340 && plain;
                a = a.child(if big {
                    let mut paras = div().flex().flex_col().gap(px(12.)).text_size(px(19.)).line_height(px(29.));
                    for para in t.answer.split("\n").map(str::trim).filter(|l| !l.is_empty()) {
                        paras = paras.child(div().child(inline(para)));
                    }
                    paras
                } else {
                    render_answer(&t.answer)
                });
            }
            if let Some(e) = &t.error {
                a = a.child(div().px(px(12.)).py(px(8.)).rounded(px(10.)).bg(p.bad_tint).text_size(px(13.)).text_color(p.bad).child(plain_error(e)));
            }
            let mut seen: Vec<(Option<String>, String)> = Vec::new();
            let mut from = div().flex().flex_wrap().gap(px(10.)).pt(px(6.));
            for c in &t.cites {
                let (_, _, source) = kind_mark(c.kind);
                let title = if c.title.trim().is_empty() { source.to_string() } else { c.title.clone() };
                let key = (c.file.clone(), title.clone());
                if seen.contains(&key) || seen.len() >= 4 {
                    continue;
                }
                seen.push(key);
                let file = c.file.clone();
                let quote = writing::clip(&tidy(&c.quote), 96);
                let quote = if quote.is_empty() {
                    let folder = c.file.as_deref().and_then(|f| std::path::Path::new(f).parent()).and_then(|d| d.file_name()).map(|n| n.to_string_lossy().to_string());
                    match (folder, c.page) {
                        (Some(f), Some(page)) => format!("Page {page}, in your {f} folder"),
                        (Some(f), None) => format!("In your {f} folder"),
                        (None, Some(page)) => format!("Page {page}"),
                        _ => String::new(),
                    }
                } else {
                    quote
                };
                from = from.child(
                    div()
                        .id(("cite", n * 10 + seen.len()))
                        .w(px(184.))
                        .min_h(px(92.))
                        .p(px(12.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(p.line)
                        .bg(surface)
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .when(file.is_some(), |d| d.cursor_pointer().hover(move |s| s.border_color(p.accent)))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(super::logos::view(if file.as_deref() == Some(slf::days::CALENDAR_APP) { super::logos::CALENDAR } else if file.is_some() && c.kind == Some(Kind::Notes) { super::logos::Logo::Folder } else { kind_logo(c.kind) }, 13.))
                                .child(div().flex_1().min_w_0().line_clamp(3).text_size(px(13.)).line_height(px(17.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(title))
                                .children(c.file.clone().map(|f| {
                                    div()
                                        .id(("cite-x", n * 10 + seen.len()))
                                        .flex_none()
                                        .size(px(18.))
                                        .rounded(px(9.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(13.))
                                        .text_color(p.faint)
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(p.hover).text_color(p.text))
                                        .child("×")
                                        .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                                            cx.stop_propagation();
                                            app.drop_source(n, f.clone(), cx);
                                        }))
                                })),
                        )
                        .when(!quote.is_empty(), |d| d.child(div().text_size(px(12.)).line_height(px(16.)).text_color(p.soft).child(quote)))
                        .on_click(move |_: &ClickEvent, _, _| {
                            if let Some(f) = &file {
                                std::process::Command::new("/usr/bin/open").arg(f).spawn().ok();
                            }
                        }),
                );
            }
            if !seen.is_empty() {
                a = a.child(from);
            }
            a = a.children(doing);
            if !t.busy && t.error.is_none() && !t.answer.is_empty() {
                let text = t.answer.clone();
                let is_last = n + 1 == self.ask.turns.len();
                let micro = |id: (&'static str, usize), label: &'static str| {
                    div()
                        .id(id)
                        .size(px(28.))
                        .rounded(px(7.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.hover))
                        .relative()
                        .group(gpui::SharedString::from(format!("act-{}-{}", id.0, id.1)))
                        .child(div().absolute().top(px(-26.)).left(px(0.)).px(px(7.)).py(px(3.)).rounded(px(6.)).bg(p.text).text_color(p.back).text_size(px(11.)).whitespace_nowrap().invisible().group_hover(gpui::SharedString::from(format!("act-{}-{}", id.0, id.1)), |s| s.visible()).child(label))
                        .child(parts::icon(
                            match label {
                                "Copy" => "copy",
                                "Listen" => "listen",
                                "Stop" => "stop",
                                "Retry" => "retry",
                                "Helpful" => "thumbs-up",
                                _ => "thumbs-down",
                            },
                            15.,
                            p.soft,
                        ))
                };
                let speaking_this = self.ask.speaking_turn == Some(n);
                let listen_text = text.clone();
                let listen_btn = micro(("listen", n), if speaking_this { "Stop" } else { "Listen" })
                    .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.toggle_listen(n, listen_text.clone(), cx)));
                a = a.child(match t.judged {
                    Some(right) => div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(micro(("copy", n), "Copy").on_click(cx.listener(move |_, _: &ClickEvent, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone())))))
                        .child(listen_btn)
                        .child(parts::icon("check", 12., p.good))
                        .child(parts::faint(if right { "Marked helpful" } else { "Marked unhelpful" })),
                    None => div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(micro(("copy", n), "Copy").on_click(cx.listener(move |_, _: &ClickEvent, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone())))))
                        .child(listen_btn)
                        .when(is_last, |d| d.child(micro(("retry", n), "Retry").on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.retry_last(cx)))))
                        .child(div().w(px(1.)).h(px(14.)).mx(px(5.)).bg(p.line))
                        .child(micro(("right", n), "Helpful").on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.judge_answer(n, true, cx))))
                        .child(micro(("wrong", n), "Wrong").on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.judge_answer(n, false, cx)))),
                });
            }
            a = a.children(worked);
            talk = talk.child(div().w_full().min_w_0().flex().flex_col().gap(px(12.)).child(asked).child(a));
        }
        talk = talk.children(late_card.map(|c| div().flex().justify_center().child(c)));
        let is_busy = self.ask.turns.last().is_some_and(|t| t.busy);
        let has_turns = !self.ask.turns.is_empty();
        let (model_name, is_local) = self.active_model_label();
        let model_status = match self.model.get() {
            super::model::State::Ready(..) => p.good,
            super::model::State::Starting => p.accent,
            super::model::State::Failed(_) => p.bad,
            super::model::State::Off => p.faint,
        };
        let model_pick = div()
            .id("chat-model-pill")
            .flex()
            .items_center()
            .gap(px(7.))
            .pr(px(9.))
            .h(px(30.))
            .rounded(px(15.))
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover))
            .child(parts::dot(model_status, 6.))
            .child(super::logos::view(self.active_model_logo(), 15.))
            .child(div().text_size(px(13.)).text_color(p.soft).child(model_name.clone()))
            .child(div().text_size(px(12.)).text_color(p.faint).child(if is_local { "on this Mac" } else { "API" }))
            .child(div().text_size(px(12.)).text_color(p.faint).child("· Voice"))
            .child(super::logos::view(super::logos::Logo::Cohere, 15.))
            .child(div().text_size(px(12.)).text_color(p.faint).child("Cohere Transcribe 2"))
            .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Settings, cx)));
        let top_bar = div().w_full().h(px(30.)).flex().justify_center().child(
            div().w_full().max_w(px(780.)).flex().items_center().justify_between().child(model_pick).when(has_turns, |d| {
                d.child(
                    div()
                        .id("new-chat")
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(8.))
                        .text_size(px(13.))
                        .text_color(p.soft)
                        .cursor_pointer()
                        .hover(move |s| s.text_color(p.text).bg(p.hover))
                        .child("New chat")
                        .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.clear_chat(cx))),
                )
            }),
        );
        let action_btn = if is_busy {
            div()
                .id("ask-stop")
                .h(px(32.))
                .px(px(14.))
                .rounded(px(16.))
                .bg(pill_bg)
                .border_1()
                .border_color(p.field)
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text)
                .cursor_pointer()
                .hover(move |s| s.bg(p.hover))
                .child("■ Stop")
                .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.stop_ask(cx)))
        } else {
            div()
                .id("ask-go")
                .size(px(32.))
                .rounded(px(16.))
                .bg(p.primary)
                .text_color(p.on_primary)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(16.))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .hover(move |s| s.bg(p.primary_hover))
                .child("↑")
                .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.ask_now(cx)))
        };
        let attach_chips = (!self.ask.attachments.is_empty()).then(|| {
            let mut row = div().flex().flex_wrap().gap(px(6.)).pb(px(10.));
            for (idx, path) in self.ask.attachments.iter().enumerate() {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.display().to_string());
                row = row.child(
                    div()
                        .id(("att", idx))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(p.line)
                        .bg(pill_bg)
                        .text_size(px(12.))
                        .text_color(p.text)
                        .child(writing::clip(&name, 30))
                        .child(
                            div()
                                .id(("att-x", idx))
                                .text_color(p.faint)
                                .cursor_pointer()
                                .hover(move |s| s.text_color(p.text))
                                .child("×")
                                .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.remove_attachment(idx, cx))),
                        ),
                );
            }
            row
        });
        let top_bar = if intro { div().w_full().h(px(30.)) } else { top_bar };
        let is_recording = self.ask.recorder.is_some();
        let is_transcribing = self.ask.transcribing;
        let has_text = !self.ask.input.read(cx).text().trim().is_empty() || !self.ask.attachments.is_empty();
        let attach_btn = div()
            .id("ask-attach")
            .flex_none()
            .size(px(34.))
            .rounded(px(17.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(20.))
            .text_color(p.soft)
            .cursor_pointer()
            .hover(move |s| s.text_color(p.text).bg(p.hover))
            .child("+")
            .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.pick_attachments(cx)));
        let loud = self.ask.recorder.as_ref().and_then(|r| r.levels().last().copied()).map(|l| (l * 9.0).sqrt().min(1.0)).unwrap_or(0.0);
        let wave_el = self.ask.recorder.as_ref().map(|rec| {
            const BARS: usize = 28;
            let levels = rec.levels();
            let from = levels.len().saturating_sub(BARS);
            let mut wave = div().flex().items_center().gap(px(2.5)).h(px(32.));
            for i in 0..BARS {
                let level = levels.get(from + i).copied().unwrap_or(0.0);
                let tall = 3.0 + (level * 9.0).sqrt().min(1.0) * 27.0;
                wave = wave.child(div().flex_none().w(px(2.5)).h(px(tall)).rounded(px(1.25)).bg(p.accent));
            }
            let secs = rec.seconds();
            div().flex_none().flex().items_center().gap(px(10.)).child(wave).child(div().text_size(px(12.)).text_color(p.soft).child(format!("{}:{:02}", secs / 60, secs % 60)))
        });
        let orb_light = gpui::Hsla { l: (p.accent.l + 0.2).min(0.9), ..p.accent };
        let orb_deep = gpui::Hsla { l: p.accent.l * 0.5, ..p.accent };
        let waking = waits && self.setup.running;
        let orb = div().id("ask-mic").flex_none().size(px(42.)).rounded(px(21.)).cursor_pointer().when(is_transcribing, |d| d.opacity(0.5)).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.toggle_mic(cx)));
        let orb = if waking {
            let share = self.setup.fetch.unwrap_or(0.08).clamp(0.08, 1.0);
            orb.border_1().border_color(p.accent.opacity(if is_recording { 0.9 } else { 0.55 })).bg(gpui::linear_gradient(0., gpui::linear_color_stop(p.accent, share), gpui::linear_color_stop(p.track, (share + 0.02).min(1.0))))
        } else {
            orb.bg(gpui::linear_gradient(145., gpui::linear_color_stop(orb_light, 0.), gpui::linear_color_stop(orb_deep, 1.))).shadow(vec![gpui::BoxShadow {
                color: p.accent.opacity(if is_recording { 0.5 + 0.4 * loud } else { 0.3 }),
                offset: gpui::point(px(0.), px(0.)),
                blur_radius: px(if is_recording { 16. + 20. * loud } else { 14. }),
                spread_radius: px(if is_recording { 1. + 6. * loud } else { 0. }),
            }])
        };
        let failed = waits && !self.setup.running && self.setup.error.is_some();
        let hint = self.ask.voice_status.clone().unwrap_or_else(|| {
            if is_recording {
                "Listening. I send it when you stop talking.".into()
            } else if is_transcribing {
                "Finishing what you said".into()
            } else if waking {
                let tail = if asks { " You can answer now." } else { "" };
                match self.setup.fetch {
                    Some(f) => format!("I'm still waking up, {}% there.{tail}", (f * 100.0).round() as u32),
                    None => format!("I'm still waking up.{tail}"),
                }
            } else if failed && intro {
                "I couldn't finish waking up. Check that this Mac is online, then send anything to try again.".into()
            } else if asks {
                "Click an underlined answer, type it, or say it".into()
            } else {
                "Press the orb to talk, or just type".into()
            }
        });
        let progress = self.progress_row();
        let bar = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .pt(px(4.))
            .children(progress)
            .child(
                div()
                    .id("ask-box")
                    .w_full()
                    .max_w(px(780.))
                    .flex()
                    .flex_col()
                    .border_1()
                    .border_color(if is_recording { p.accent.opacity(0.6) } else { p.line })
                    .rounded(px(30.))
                    .pl(px(12.))
                    .pr(px(9.))
                    .py(px(8.))
                    .bg(surface)
                    .children(attach_chips.map(|c| c.px(px(8.)).pt(px(4.))))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .min_h(px(44.))
                            .child(attach_btn)
                            .child(div().flex_1().min_w_0().child(self.ask.input.clone()))
                            .children(wave_el)
                            .children((is_busy || has_text).then_some(action_btn))
                            .child(orb),
                    ),
            )
            .child(div().h(px(16.)).text_size(px(12.)).text_color(p.faint).child(hint));
        let glow = gpui::linear_gradient(180., gpui::linear_color_stop(p.accent.opacity(0.), 0.55), gpui::linear_color_stop(p.accent.opacity(if p.dark { 0.09 } else { 0.05 }), 1.));
        let _ = window;
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .px(px(32.))
            .pt(px(16.))
            .pb(px(18.))
            .gap(px(12.))
            .bg(glow)
            .on_drop(cx.listener(|app, paths: &gpui::ExternalPaths, _, cx| app.attach_paths(paths.paths(), cx)))
            .child(top_bar)
            .child(div().w_full().flex_1().min_h_0().flex().flex_col().when(has_turns || intro, |d| d.justify_end()).child(div().id("talk").w_full().min_h_0().max_h_full().flex().flex_col().items_center().overflow_y_scroll().track_scroll(&self.ask.scroll).child(talk.flex_none().w(px(780.)).max_w_full())))
            .child(bar)
            .into_any_element()
    }
}

#[cfg(test)]
mod forget_tests {
    use super::*;

    #[test]
    fn clearing_the_pop_up_takes_its_questions_out_of_recent_chats() {
        let dir = std::env::temp_dir().join(format!("slf-forget-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let saved = serde_json::json!([
            { "title": "When is the dentist?", "turns": [
                { "question": "When is the dentist?", "answer": "Thursday at 9:30." },
                { "question": "Where is it?", "answer": "Main Street." }
            ]},
            { "title": "What did I promise to send?", "turns": [
                { "question": "What did I promise to send?", "answer": "The deck." }
            ]}
        ]);
        std::fs::write(chats_path(&dir), serde_json::to_vec(&saved).unwrap()).unwrap();
        let keys = ["when is the DENTIST", "What did I promise to send"].iter().map(|q| asked_key(q)).collect();
        forget_in_chats(&dir, &keys);
        let left = load_history(&dir);
        assert_eq!(left.len(), 1, "a chat left with no questions is gone");
        assert_eq!(left[0].turns.len(), 1);
        assert_eq!(left[0].title, "Where is it?", "the chat is renamed after its new first question");
        std::fs::remove_dir_all(&dir).ok();
    }
}
