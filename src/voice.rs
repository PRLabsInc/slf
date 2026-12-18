use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::apple;
use crate::train::{self, Answer, Base, Example, Launch, Progress, Run, Settings, Status, Stopped, Stopper, Worker};
use crate::writing::{self, Kind, Piece, clip, flat};

pub const TASK: &str = "my-voice";
pub const SYSTEM: &str = "Write as me, in my own voice.";
pub const ABOUT_MESSAGE: &str = "Write a message in my voice about: ";
pub const ABOUT_NOTE: &str = "Write a note in my voice about: ";
pub const OPENER: &str = "Write a short message in my voice to start a conversation.";
pub const REWRITE: &str = "Rewrite this in my voice:\n\n";
pub const MIN_CHARS: usize = 20;
pub const MAX_CHARS: usize = 4000;
pub const MAX_CONTEXT: usize = 1500;
pub const MAX_EXAMPLES: usize = 3000;
pub const BLIND_ROUNDS: u32 = 5;
pub const SIDE_BY_SIDE: u32 = 3;
pub const ABOUT_CHARS: usize = 80;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn dir(data: &Path) -> PathBuf {
    data.join("voice")
}

pub fn normalized(text: &str) -> String {
    apple::lower(&flat(text))
}

pub fn example_id(answer: &str) -> String {
    hex(&sha2::Sha256::digest(normalized(answer).as_bytes()))[..16].to_string()
}

pub fn about(text: &str) -> String {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let first = first.trim_start_matches('#').trim();
    clip(first, ABOUT_CHARS)
}

pub fn system_for(language: Option<&str>, tone: Option<&str>) -> String {
    let mut s = SYSTEM.to_string();
    if let Some(name) = language.and_then(apple::language_name) {
        s.push_str(&format!(" Write in {name}."));
    }
    if let Some(t) = tone {
        s.push(' ');
        s.push_str(t);
    }
    s
}

pub fn prompt_for(kind: Kind, piece: &Piece) -> String {
    if let Some(c) = piece.context.as_deref().filter(|c| !c.trim().is_empty()) {
        return tail(c.trim(), MAX_CONTEXT);
    }
    let topic = about(&piece.text);
    if kind != Kind::Notes && piece.text.trim().chars().count() < topic.chars().count() * 2 {
        return OPENER.to_string();
    }
    match kind {
        Kind::Notes => format!("{ABOUT_NOTE}{}", if piece.title.trim().is_empty() { about(&piece.text) } else { clip(&piece.title, ABOUT_CHARS) }),
        _ => format!("{ABOUT_MESSAGE}{}", about(&piece.text)),
    }
}

pub fn tail(text: &str, max: usize) -> String {
    let n = text.chars().count();
    if n <= max {
        return text.to_string();
    }
    let cut: String = text.chars().skip(n - max).collect();
    match cut.find(char::is_whitespace) {
        Some(i) if i < max / 4 => format!("…{}", cut[i..].trim_start()),
        _ => format!("…{cut}"),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    pub prompt: String,
    pub text: String,
    pub at: u64,
    #[serde(default)]
    pub language: Option<String>,
}

fn edits_path(data: &Path) -> PathBuf {
    dir(data).join("edits.jsonl")
}

pub fn edits(data: &Path) -> Vec<Edit> {
    std::fs::read_to_string(edits_path(data)).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

pub fn worth_keeping(original: &str, edited: &str) -> bool {
    let e = edited.trim();
    e.chars().count() >= MIN_CHARS && e.chars().count() <= MAX_CHARS && normalized(original) != normalized(e)
}

pub fn record_edit(data: &Path, prompt: &str, original: &str, edited: &str, at: u64) -> Result<bool> {
    if !worth_keeping(original, edited) || prompt.trim().is_empty() {
        return Ok(false);
    }
    use std::io::Write;
    std::fs::create_dir_all(dir(data))?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(edits_path(data))?;
    let e = Edit { prompt: prompt.trim().into(), text: edited.trim().into(), at, language: apple::language(edited) };
    writeln!(f, "{}", serde_json::to_string(&e)?)?;
    Ok(true)
}

pub fn new_since(edits: &[Edit], at: u64) -> usize {
    edits.iter().filter(|e| e.at > at).count()
}

fn forgotten_path(data: &Path) -> PathBuf {
    dir(data).join("forgotten.json")
}

pub fn forgotten(data: &Path) -> BTreeSet<String> {
    std::fs::read(forgotten_path(data)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn forget(data: &Path, id: &str) -> Result<()> {
    let mut all = forgotten(data);
    all.insert(id.to_string());
    std::fs::create_dir_all(dir(data))?;
    std::fs::write(forgotten_path(data), serde_json::to_vec_pretty(&all)?)?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Learned {
    pub id: String,
    pub kind: Option<Kind>,
    pub prompt: String,
    pub text: String,
    pub language: Option<String>,
    pub contact: Option<String>,
}

pub fn is_bare_link(text: &str) -> bool {
    let t = text.trim();
    (t.starts_with("http://") || t.starts_with("https://")) && !t.contains(char::is_whitespace)
}

pub fn learned(sources: &[(Kind, Vec<Piece>)], edits: &[Edit], forgotten: &BTreeSet<String>) -> Vec<Learned> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut take = |kind: Option<Kind>, prompt: String, text: &str, language: Option<String>, contact: Option<String>| {
        let t = text.trim();
        let n = t.chars().count();
        if !(MIN_CHARS..=MAX_CHARS).contains(&n) || is_bare_link(t) {
            return;
        }
        let id = example_id(t);
        if forgotten.contains(&id) || !seen.insert(id.clone()) {
            return;
        }
        out.push(Learned { id, kind, prompt, text: t.to_string(), language, contact });
    };
    for e in edits {
        take(None, e.prompt.clone(), &e.text, e.language.clone(), None);
    }
    for (kind, pieces) in sources {
        for p in pieces {
            take(Some(*kind), prompt_for(*kind, p), &p.text, p.language.clone(), p.contact.clone());
        }
    }
    out
}

pub fn filter_learned<'a>(items: &'a [Learned], query: &str) -> Vec<&'a Learned> {
    let q = apple::strip_marks(query.trim());
    if q.is_empty() {
        return items.iter().collect();
    }
    items.iter().filter(|l| apple::strip_marks(&l.text).contains(&q) || apple::strip_marks(&l.prompt).contains(&q)).collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tone {
    pub messages: usize,
    pub avg_words: f32,
    pub greetings: f32,
    pub emoji: f32,
    pub sign_offs: f32,
    pub exclaims: f32,
}

const GREETINGS: [&str; 14] = ["hi", "hey", "hello", "dear", "hallo", "hej", "hei", "bonjour", "hola", "ciao", "moin", "servus", "ahoj", "cześć"];
const SIGN_OFFS: [&str; 10] = ["best", "regards", "cheers", "thanks", "sincerely", "kind regards", "best wishes", "mvh", "lg", "grüße"];

fn is_emoji(c: char) -> bool {
    matches!(c as u32, 0x1F300..=0x1FAFF | 0x2600..=0x27BF)
}

pub fn tone_of(texts: &[&str]) -> Tone {
    let n = texts.len();
    if n == 0 {
        return Tone::default();
    }
    let mut t = Tone { messages: n, ..Default::default() };
    for text in texts {
        let lower = apple::lower(text);
        let words: Vec<&str> = lower.split_whitespace().collect();
        t.avg_words += words.len() as f32;
        if words.first().is_some_and(|w| GREETINGS.contains(&w.trim_matches(|c: char| !c.is_alphanumeric()))) {
            t.greetings += 1.0;
        }
        if text.chars().any(is_emoji) {
            t.emoji += 1.0;
        }
        let last = lower.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().trim_end_matches([',', '.', '!']);
        if SIGN_OFFS.iter().any(|s| last.starts_with(s)) {
            t.sign_offs += 1.0;
        }
        if text.contains('!') {
            t.exclaims += 1.0;
        }
    }
    let f = n as f32;
    t.avg_words /= f;
    t.greetings /= f;
    t.emoji /= f;
    t.sign_offs /= f;
    t.exclaims /= f;
    t
}

impl Tone {
    pub fn casual(&self) -> bool {
        let formal = (self.sign_offs >= 0.4) as i32 + (self.greetings >= 0.5) as i32 + (self.avg_words >= 40.0) as i32;
        let casual = (self.emoji >= 0.2) as i32 + (self.avg_words < 15.0) as i32 + (self.exclaims >= 0.3) as i32;
        casual >= formal
    }

    pub fn hint(&self) -> Option<String> {
        if self.messages < 3 {
            return None;
        }
        let mut parts = vec![if self.casual() { "short and casual".to_string() } else { "a bit more formal".to_string() }];
        parts.push(format!("about {} words", (self.avg_words.round() as u32).max(1)));
        if self.greetings >= 0.5 {
            parts.push("opening with a greeting".into());
        }
        if self.emoji >= 0.2 {
            parts.push("with an emoji now and then".into());
        }
        if self.sign_offs >= 0.4 {
            parts.push("with a sign-off".into());
        }
        Some(format!("Write to them the way I usually do: {}.", parts.join(", ")))
    }
}

pub fn tones(sources: &[(Kind, Vec<Piece>)]) -> BTreeMap<String, Tone> {
    let mut by: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (kind, pieces) in sources {
        if !matches!(kind, Kind::Mail | Kind::Messages) {
            continue;
        }
        for p in pieces {
            if let Some(c) = &p.contact {
                by.entry(c.clone()).or_default().push(p.text.as_str());
            }
        }
    }
    by.into_iter().map(|(c, t)| (c, tone_of(&t))).collect()
}

pub fn examples(sources: &[(Kind, Vec<Piece>)], edits: &[Edit], forgotten: &BTreeSet<String>) -> Vec<Example> {
    let tones = tones(sources);
    let mut rows: Vec<(String, Example)> = learned(sources, edits, forgotten)
        .into_iter()
        .map(|l| {
            let lang = l.language.clone().or_else(|| apple::language(&l.text));
            let tone = l.contact.as_ref().and_then(|c| tones.get(c)).and_then(|t| t.hint());
            let sys = system_for(lang.as_deref(), tone.as_deref());
            (l.id.clone(), Example::new(&format!("w-{}", l.id), Some(&sys), &l.prompt, &l.text))
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows.truncate(MAX_EXAMPLES);
    rows.into_iter().map(|(_, e)| e).collect()
}

pub fn languages_line(sources: &[(Kind, Vec<Piece>)]) -> Option<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut total = 0;
    for (_, pieces) in sources {
        for p in pieces {
            if let Some(l) = &p.language {
                *counts.entry(l.clone()).or_insert(0) += 1;
                total += 1;
            }
        }
    }
    let mut langs: Vec<(String, usize)> = counts.into_iter().filter(|(_, n)| *n * 20 >= total && *n >= 3).collect();
    langs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let names: Vec<&str> = langs.iter().filter_map(|(c, _)| apple::language_name(c)).take(4).collect();
    match names.len() {
        0 => None,
        1 => Some(format!("You write in {}", names[0])),
        n => Some(format!("You write in {} and {}", names[..n - 1].join(", "), names[n - 1])),
    }
}

pub fn hub_dir(models: &Path, base: &Base) -> PathBuf {
    models.join("hub").join(format!("models--{}", base.id.replace('/', "--"))).join("snapshots").join(base.revision)
}

pub fn complete(dir: &Path) -> bool {
    if !dir.join("config.json").is_file() || !["tokenizer.json", "tokenizer_config.json", "tokenizer.model"].iter().any(|t| dir.join(t).is_file()) {
        return false;
    }
    if let Ok(raw) = std::fs::read(dir.join("model.safetensors.index.json"))
        && let Ok(index) = serde_json::from_slice::<serde_json::Value>(&raw)
        && let Some(map) = index["weight_map"].as_object()
    {
        let files: std::collections::BTreeSet<&str> = map.values().filter_map(|v| v.as_str()).collect();
        return !files.is_empty() && files.iter().all(|f| dir.join(f).is_file());
    }
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| x == "safetensors") && e.path().is_file() && !e.file_name().to_string_lossy().contains("mtp"))
}

pub fn downloaded(models: &Path, base: &Base) -> bool {
    if complete(&hub_dir(models, base)) {
        return true;
    }
    let repo = models.join("hub").join(format!("models--{}", base.id.replace('/', "--")));
    if std::fs::read_to_string(repo.join("refs").join(base.revision)).is_ok_and(|sha| complete(&repo.join("snapshots").join(sha.trim()))) {
        return true;
    }
    if base.revision.len() == 40 {
        return false;
    }
    let done: Vec<String> = std::fs::read_dir(repo.join("snapshots")).into_iter().flatten().flatten().filter(|e| complete(&e.path())).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    match done.as_slice() {
        [sha] => std::fs::create_dir_all(repo.join("refs")).and_then(|_| std::fs::write(repo.join("refs").join(base.revision), sha)).is_ok(),
        _ => false,
    }
}

pub fn pick_base(mac: &crate::setup::Mac) -> Option<&'static Base> {
    if mac.memory_gb <= 8.0 {
        train::choices(mac).into_iter().min_by(|a, b| a.download_gb.total_cmp(&b.download_gb))
    } else {
        train::recommended(mac)
    }
}

pub fn answer_base(models: &Path, mac: &crate::setup::Mac) -> Option<&'static Base> {
    if let Some(a) = train::answer_default(mac).filter(|a| downloaded(models, a)) {
        return Some(a);
    }
    train::BASES.iter().filter(|b| b.download_gb <= mac.memory_gb * 0.45 && downloaded(models, b)).max_by(|a, b| a.download_gb.total_cmp(&b.download_gb))
}

pub fn runs(root: &Path) -> Vec<Run> {
    let mut all: Vec<Run> = train::load_runs(root).into_iter().filter(|r| r.task == TASK).collect();
    all.sort_by_key(|r| std::cmp::Reverse((r.started, r.id.clone())));
    all
}

pub fn latest(root: &Path) -> Option<Run> {
    runs(root).into_iter().find(|r| r.status == Status::Done && r.adapter.join("adapters.safetensors").is_file())
}

pub fn resume_from(root: &Path, parent: &str, child: &Run) -> Option<PathBuf> {
    let p = runs(root).into_iter().find(|r| r.id == parent)?;
    let file = p.adapter.join("adapters.safetensors");
    (p.status == Status::Done && p.base == child.base && p.revision == child.revision && p.settings.rank == child.settings.rank && file.is_file()).then_some(file)
}

pub fn plain_run(root: &Path, base: &Base) -> Run {
    let mut r = train::new_run(root, TASK, base, "", Settings::default(), 0);
    r.adapter = PathBuf::new();
    r
}

pub fn eval_tokens<'a>(answers: impl Iterator<Item = &'a str>) -> u32 {
    let longest = answers.map(|a| a.chars().count()).max().unwrap_or(0) as u32;
    (longest / 3 + 16).clamp(32, 512)
}

pub fn learning_line(p: &Progress) -> String {
    let pct = (p.share() * 100.0).round() as u32;
    format!("Learning your style — {pct}% (step {} of {})", p.step, p.steps)
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub examples: Vec<Example>,
    pub base: &'static Base,
    pub settings: Settings,
    pub parent: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Say(String),
    Fetch(f32),
    Dataset { total: usize, train: u64, valid: u64, test: u64 },
    Train(Progress),
    Check { done: u64, total: u64 },
    Finished(Box<Outcome>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub run: Option<Run>,
    pub error: Option<String>,
}

pub type Free = Box<dyn Fn(&dyn Fn(String)) + Send>;

pub struct Pipeline {
    pub events: smol::channel::Receiver<Step>,
    stopper: Arc<Mutex<Option<Stopper>>>,
    asked: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Pipeline {
    pub fn stop(&self) {
        self.asked.store(true, Ordering::SeqCst);
        if let Ok(guard) = self.stopper.lock()
            && let Some(s) = guard.as_ref()
        {
            s.stop();
        }
    }

    pub fn wait(mut self) {
        if let Some(t) = self.thread.take() {
            t.join().ok();
        }
    }
}

fn parents_path(root: &Path) -> PathBuf {
    root.join("voice-lineage.json")
}

pub fn parents(root: &Path) -> BTreeMap<String, String> {
    std::fs::read(parents_path(root)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn set_parent(root: &Path, child: &str, parent: &str) -> Result<()> {
    let mut all = parents(root);
    all.insert(child.into(), parent.into());
    std::fs::create_dir_all(root)?;
    std::fs::write(parents_path(root), serde_json::to_vec_pretty(&all)?)?;
    Ok(())
}

pub fn start(launch: Launch, root: PathBuf, plan: Plan, free: Free) -> Pipeline {
    let (tx, events) = smol::channel::unbounded();
    let stopper: Arc<Mutex<Option<Stopper>>> = Arc::new(Mutex::new(None));
    let asked = Arc::new(AtomicBool::new(false));
    let (slot, flag) = (stopper.clone(), asked.clone());
    let thread = std::thread::spawn(move || {
        let say = |s: String| {
            tx.try_send(Step::Say(s)).ok();
        };
        let mut run: Option<Run> = None;
        let outcome = (|| -> Result<()> {
            let check = || if flag.load(Ordering::SeqCst) { Err(anyhow::Error::from(Stopped)) } else { Ok(()) };
            if plan.examples.len() < 10 {
                bail!("slf needs at least 10 pieces of your writing to learn from");
            }
            say("Freeing memory for training".into());
            free(&say);
            say("Getting ready".into());
            let mut worker = Worker::start(&launch)?;
            if let Ok(mut g) = slot.lock() {
                *g = Some(worker.stopper());
            }
            check()?;
            if launch.downloads {
                say(format!("Downloading {}", plan.base.label()));
                worker.fetch(plan.base, &mut |p| {
                    tx.try_send(Step::Fetch(p)).ok();
                })?;
            }
            check()?;
            say(format!("Preparing {} pieces of your writing", writing::count(plan.examples.len() as u64)));
            let snap = worker.prepare(&train::snapshots_dir(&root, TASK), &plan.examples, train::SPLIT_SEED)?;
            tx.try_send(Step::Dataset { total: plan.examples.len(), train: snap.train, valid: snap.valid, test: snap.test }).ok();
            let mut r = train::new_run(&root, TASK, plan.base, &snap.hash, plan.settings, train::now());
            if let Some(p) = &plan.parent {
                set_parent(&root, &r.id, p)?;
            }
            r.resume = None;
            train::record(&root, &r)?;
            run = Some(r.clone());
            check()?;
            let trained = worker.train(&mut r, &snap.dir, &mut |p| {
                tx.try_send(Step::Train(p)).ok();
            });
            run = Some(r.clone());
            train::record(&root, &r)?;
            trained?;
            check()?;
            let tokens = eval_tokens(plan.examples.iter().filter_map(|e| e.messages.last()).map(|m| m.content.as_str()));
            say("Getting ready to check it sounds like you".into());
            worker.evaluate_some(&r, &snap.dir, true, tokens, Some(BLIND_ROUNDS), &mut |done, total| {
                tx.try_send(Step::Check { done, total }).ok();
            })?;
            check()?;
            worker.evaluate_some(&r, &snap.dir, false, tokens, Some(SIDE_BY_SIDE), &mut |_, _| {})?;
            Ok(())
        })();
        let error = match outcome {
            Ok(()) => None,
            Err(e) => {
                let stopped = e.is::<Stopped>();
                if let Some(r) = run.as_mut()
                    && matches!(r.status, Status::Waiting | Status::Running)
                {
                    r.finished = Some(train::now().max(r.started));
                    if stopped {
                        r.status = Status::Stopped;
                    } else {
                        r.status = Status::Failed;
                        r.error = Some(e.to_string());
                    }
                    train::record(&root, r).ok();
                }
                Some(if stopped { "Training was stopped".to_string() } else { e.to_string() })
            }
        };
        tx.try_send(Step::Finished(Box::new(Outcome { run, error }))).ok();
    });
    Pipeline { events, stopper, asked, thread: Some(thread) }
}

pub fn answers(run: &Run, trained: bool) -> Vec<Answer> {
    let Some(dir) = run.adapter.parent() else { return Vec::new() };
    train::read_answers(&dir.join(if trained { "answers.jsonl" } else { "base-answers.jsonl" })).unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Round {
    pub prompt: String,
    pub real: String,
    pub model: String,
    pub real_first: bool,
}

impl Round {
    pub fn sides(&self) -> [&str; 2] {
        if self.real_first { [&self.real, &self.model] } else { [&self.model, &self.real] }
    }

    pub fn fooled(&self, picked: usize) -> bool {
        (picked == 0) != self.real_first
    }
}

pub fn question_of(a: &Answer) -> String {
    a.messages.iter().rev().find(|m| m.role == "user").map(|m| m.content.clone()).unwrap_or_default()
}

pub fn rounds(answers: &[Answer], seed: &str) -> Vec<Round> {
    answers
        .iter()
        .filter(|a| !a.answer.trim().is_empty() && normalized(&a.answer) != normalized(&a.expected))
        .take(BLIND_ROUNDS as usize)
        .map(|a| {
            let prompt = question_of(a);
            let h = sha2::Sha256::digest(format!("{seed}\n{prompt}\n{}", a.expected).as_bytes());
            Round { prompt, real: a.expected.trim().to_string(), model: a.answer.trim().to_string(), real_first: h[0] & 1 == 0 }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Score {
    pub fooled: usize,
    pub total: usize,
}

pub fn score(rounds: &[Round], picks: &[usize]) -> Score {
    Score { fooled: rounds.iter().zip(picks).filter(|(r, p)| r.fooled(**p)).count(), total: rounds.len().min(picks.len()) }
}

impl Score {
    pub fn line(&self) -> String {
        format!("slf fooled you {} of {} times", self.fooled, self.total)
    }

    pub fn verdict(&self) -> &'static str {
        if self.total == 0 {
            ""
        } else if self.fooled * 10 >= self.total * 4 {
            "That's as good as a coin toss. It sounds like you."
        } else if self.fooled * 10 >= self.total * 2 {
            "Close. More of your writing will help."
        } else {
            "You can still tell. Add more of your writing and train again."
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub run: String,
    pub picks: Vec<usize>,
    #[serde(default)]
    pub knows: Option<(usize, usize)>,
}

fn check_path(data: &Path) -> PathBuf {
    dir(data).join("check.json")
}

pub fn clear_check(data: &Path) {
    std::fs::remove_file(check_path(data)).ok();
}

pub fn load_check(data: &Path) -> Check {
    std::fs::read(check_path(data)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_check(data: &Path, check: &Check) -> Result<()> {
    std::fs::create_dir_all(dir(data))?;
    std::fs::write(check_path(data), serde_json::to_vec_pretty(check)?)?;
    Ok(())
}

pub fn side_by_side(run: &Run) -> Vec<(String, String, String)> {
    let before = answers(run, false);
    let after = answers(run, true);
    before.iter().zip(after.iter()).take(SIDE_BY_SIDE as usize).map(|(b, a)| (question_of(a), b.answer.trim().to_string(), a.answer.trim().to_string())).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub ask: String,
    pub word: String,
    pub file: Option<String>,
    pub title: String,
    pub sentence: String,
}

const QUESTION_STOP: [&str; 24] = ["about", "after", "again", "because", "before", "could", "there", "their", "these", "those", "which", "while", "would", "should", "where", "other", "every", "never", "always", "really", "things", "something", "nothing", "anything"];

pub fn questions(pieces: &[Piece], n: usize) -> Vec<Question> {
    let mut candidates: Vec<(String, Question)> = Vec::new();
    for p in pieces {
        for s in crate::search::sentences(&p.text) {
            let chars = s.chars().count();
            if !(40..=220).contains(&chars) || s.ends_with('?') {
                continue;
            }
            let words: Vec<&str> = s.split_whitespace().collect();
            if words.len() < 6 {
                continue;
            }
            let half = words.len() / 2;
            let pick = words[half..]
                .iter()
                .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
                .filter(|w| w.chars().count() >= 4 && !QUESTION_STOP.contains(&apple::lower(w).as_str()))
                .max_by(|a, b| a.chars().count().cmp(&b.chars().count()).then(b.cmp(a)));
            let Some(word) = pick else { continue };
            let blanked = s.replacen(word, "____", 1);
            let key = hex(&sha2::Sha256::digest(format!("{}\n{s}", p.file.as_deref().unwrap_or("")).as_bytes()));
            candidates.push((key, Question { ask: format!("Fill in the blank from my notes: \"{blanked}\""), word: word.to_string(), file: p.file.clone(), title: p.title.clone(), sentence: s.to_string() }));
        }
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out: Vec<Question> = Vec::new();
    let mut used_files = BTreeSet::new();
    for (_, q) in candidates.iter() {
        if out.len() >= n {
            break;
        }
        if used_files.insert(q.file.clone()) {
            out.push(q.clone());
        }
    }
    for (_, q) in candidates {
        if out.len() >= n {
            break;
        }
        if !out.contains(&q) {
            out.push(q);
        }
    }
    out
}

pub fn answered(q: &Question, answer: &str, cited_files: &[Option<String>]) -> bool {
    let found = apple::strip_marks(answer).contains(&apple::strip_marks(&q.word));
    found && cited_files.iter().any(|f| f == &q.file)
}

pub fn knows_line(right: usize, total: usize) -> String {
    format!("Answered {right} of {total} questions about your notes, with the right file cited")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(context: Option<&str>, text: &str) -> Piece {
        Piece { context: context.map(str::to_string), text: text.into(), title: "T".into(), language: Some("en".into()), ..Default::default() }
    }

    #[test]
    fn chat_pieces_pair_with_the_turn_before_or_a_neutral_ask() {
        let src = vec![(Kind::ChatGpt, vec![p(Some("Ferns like shade."), "Ferns it is, they look great in the rain."), p(None, "Plan a weekend by the lake\nwith friends")])];
        let ex = examples(&src, &[], &BTreeSet::new());
        assert_eq!(ex.len(), 2);
        let pairs: BTreeSet<(String, String)> = ex.iter().map(|e| (e.messages[1].content.clone(), e.messages[2].content.clone())).collect();
        assert!(pairs.contains(&("Ferns like shade.".into(), "Ferns it is, they look great in the rain.".into())));
        assert!(pairs.contains(&("Write a message in my voice about: Plan a weekend by the lake".into(), "Plan a weekend by the lake\nwith friends".into())));
        assert!(ex.iter().all(|e| e.messages[0].content == "Write as me, in my own voice. Write in English."));
    }

    #[test]
    fn notes_ask_for_a_note_about_their_title() {
        let mut n = p(None, "Use less salt than the recipe says, and bake longer.");
        n.title = "Bread".into();
        assert_eq!(prompt_for(Kind::Notes, &n), "Write a note in my voice about: Bread");
        n.title = String::new();
        assert_eq!(prompt_for(Kind::Notes, &n), "Write a note in my voice about: Use less salt than the recipe says, and bake longer.");
    }

    #[test]
    fn examples_are_deduped_capped_and_in_a_fixed_order() {
        let long = "word ".repeat(1000);
        let src = vec![
            (Kind::Claude, vec![p(None, "Too short"), p(None, &long), p(None, "This one is long enough to keep."), p(None, "this one is   long enough to KEEP.")]),
            (Kind::Notes, vec![p(None, "This one is long enough to keep."), p(None, "A second distinct note to learn from.")]),
        ];
        let a = examples(&src, &[], &BTreeSet::new());
        let mut flipped = src.clone();
        flipped.reverse();
        let b = examples(&flipped, &[], &BTreeSet::new());
        assert_eq!(a.len(), 2);
        let ids = |v: &[Example]| v.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&a), ids(&b));
        let mut sorted = ids(&a);
        sorted.sort();
        assert_eq!(ids(&a), sorted);
        let many: Vec<Piece> = (0..MAX_EXAMPLES + 50).map(|i| p(None, &format!("Distinct message number {i} that is long enough."))).collect();
        assert_eq!(examples(&[(Kind::Claude, many)], &[], &BTreeSet::new()).len(), MAX_EXAMPLES);
    }

    #[test]
    fn long_context_keeps_its_end() {
        let ctx = format!("{} the last words", "x ".repeat(2000));
        let t = tail(&ctx, 100);
        assert!(t.starts_with('…') && t.ends_with("the last words") && t.chars().count() <= 102);
        assert_eq!(tail("short", 100), "short");
    }

    #[test]
    fn edits_become_examples_and_forgotten_items_never_return() {
        let data = std::env::temp_dir().join(format!("slf-voice-edits-{}", std::process::id()));
        std::fs::remove_dir_all(&data).ok();
        assert!(!record_edit(&data, "Write about lunch", "Lunch at noon works for me.", "lunch at noon  works for me.", 5).unwrap());
        assert!(!record_edit(&data, "Write about lunch", "Lunch at noon works for me.", "ok", 5).unwrap());
        assert!(record_edit(&data, "Write about lunch", "Lunch at noon works for me.", "Noon's perfect, see you at the usual spot.", 10).unwrap());
        assert!(record_edit(&data, "Write about dinner", "Dinner sounds good to me.", "Dinner works, I'll bring dessert this time.", 20).unwrap());
        let e = edits(&data);
        assert_eq!(e.len(), 2);
        assert_eq!(new_since(&e, 10), 1);
        let ex = examples(&[], &e, &BTreeSet::new());
        assert_eq!(ex.len(), 2);
        let items = learned(&[], &e, &forgotten(&data));
        let gone = items.iter().find(|l| l.text.starts_with("Noon's")).unwrap().id.clone();
        forget(&data, &gone).unwrap();
        let after = learned(&[], &e, &forgotten(&data));
        assert_eq!(after.len(), 1);
        assert_eq!(examples(&[], &e, &forgotten(&data)).len(), 1);
        assert_eq!(filter_learned(&items, "DESSERT").len(), 1);
        assert_eq!(filter_learned(&items, "").len(), 2);
        std::fs::remove_dir_all(data).ok();
    }

    #[test]
    fn tone_is_measured_per_person_and_never_keeps_the_handle() {
        let casual = ["lol yes!! 😂", "omw", "haha ok see u soon!", "bring snacks 🍕"];
        let formal = ["Dear team,\n\nPlease find the updated schedule attached. Let me know if anything needs to change before Friday, and I will update it right away for everyone involved in the planning.\n\nBest regards", "Hello,\n\nThank you for the quick reply. I have reviewed the proposal in detail and I think we can move forward with the second option as discussed during our call last week.\n\nKind regards", "Hi all,\n\nA short reminder that the office will be closed on Monday for maintenance work, so please plan your week accordingly and save your files beforehand.\n\nBest"];
        assert!(tone_of(&casual).casual());
        assert!(!tone_of(&formal).casual());
        let hint = tone_of(&formal).hint().unwrap();
        assert!(hint.starts_with("Write to them the way I usually do: a bit more formal"), "{hint}");
        assert!(tone_of(&casual[..2]).hint().is_none());
        let pieces: Vec<Piece> = casual.iter().map(|t| Piece { text: t.to_string(), contact: Some("c-abc".into()), ..Default::default() }).collect();
        let t = tones(&[(Kind::Messages, pieces), (Kind::Notes, vec![Piece { text: "x".into(), contact: Some("c-n".into()), ..Default::default() }])]);
        assert_eq!(t.keys().collect::<Vec<_>>(), vec!["c-abc"]);
    }

    #[test]
    fn the_language_line_names_what_you_write_in() {
        let mk = |l: &str, n: usize| (0..n).map(|_| Piece { language: Some(l.into()), ..Default::default() }).collect::<Vec<_>>();
        let mut both = mk("en", 50);
        both.extend(mk("de", 10));
        both.extend(mk("fr", 1));
        assert_eq!(languages_line(&[(Kind::Notes, both)]).as_deref(), Some("You write in English and German"));
        assert_eq!(languages_line(&[(Kind::Notes, mk("sv", 5))]).as_deref(), Some("You write in Swedish"));
        assert_eq!(languages_line(&[]), None);
        assert_eq!(system_for(Some("fi"), Some("Be brief.")), "Write as me, in my own voice. Write in Finnish. Be brief.");
    }

    fn ans(prompt: &str, real: &str, model: &str) -> Answer {
        Answer { messages: vec![train::Message::new("system", SYSTEM), train::Message::new("user", prompt)], expected: real.into(), answer: model.into() }
    }

    #[test]
    fn the_blind_test_shuffles_sides_and_scores_who_was_fooled() {
        let a: Vec<Answer> = (0..12).map(|i| ans(&format!("prompt {i}"), &format!("real {i}"), &format!("model {i}"))).collect();
        let r = rounds(&a, "run-1");
        assert_eq!(r.len(), 10);
        assert_eq!(r, rounds(&a, "run-1"));
        assert!(r.iter().any(|x| x.real_first) && r.iter().any(|x| !x.real_first));
        let pick_model: Vec<usize> = r.iter().map(|x| if x.real_first { 1 } else { 0 }).collect();
        let pick_real: Vec<usize> = r.iter().map(|x| if x.real_first { 0 } else { 1 }).collect();
        assert_eq!(score(&r, &pick_model), Score { fooled: 10, total: 10 });
        assert_eq!(score(&r, &pick_real), Score { fooled: 0, total: 10 });
        let mut half = pick_real.clone();
        half[..4].copy_from_slice(&pick_model[..4]);
        let s = score(&r, &half);
        assert_eq!(s.line(), "slf fooled you 4 of 10 times");
        assert_eq!(s.verdict(), "That's as good as a coin toss. It sounds like you.");
        assert_eq!(score(&r, &pick_real[..3]).total, 3);
        assert_eq!(r[0].sides()[if r[0].real_first { 0 } else { 1 }], r[0].real);
        let skip = rounds(&[ans("p", "same text", "Same  text"), ans("q", "real", "  ")], "x");
        assert!(skip.is_empty());
    }

    #[test]
    fn knowledge_questions_come_from_note_sentences() {
        let notes = vec![
            Piece { text: "The garden gate code is 4471 and the shed key hangs by the door.".into(), title: "Home".into(), file: Some("/n/home.md".into()), ..Default::default() },
            Piece { text: "Short one. Our dentist is on Maple Street near the old library building.".into(), title: "Health".into(), file: Some("/n/health.md".into()), ..Default::default() },
            Piece { text: "Is this a question that should be skipped by the generator?".into(), file: Some("/n/q.md".into()), ..Default::default() },
        ];
        let qs = questions(&notes, 5);
        assert_eq!(qs.len(), 2);
        assert_eq!(qs, questions(&notes, 5));
        let home = qs.iter().find(|q| q.title == "Home").unwrap();
        assert_eq!(home.word, "hangs");
        assert!(home.ask.contains("____") && !home.ask.contains("hangs"));
        let health = qs.iter().find(|q| q.title == "Health").unwrap();
        assert_eq!(health.word, "building");
        assert!(answered(home, "It hangs by the door.", &[Some("/n/home.md".into())]));
        assert!(!answered(home, "It hangs by the door.", &[Some("/n/health.md".into())]));
        assert!(!answered(home, "No idea.", &[Some("/n/home.md".into())]));
        assert_eq!(knows_line(4, 5), "Answered 4 of 5 questions about your notes, with the right file cited");
    }

    #[test]
    fn small_macs_start_from_the_smallest_model() {
        let m = |gb: f32| crate::setup::Mac { chip: "Apple M1".into(), memory_gb: gb, ..Default::default() };
        let small = pick_base(&m(8.0)).unwrap();
        assert!(train::choices(&m(8.0)).iter().all(|b| b.download_gb >= small.download_gb));
        assert_eq!(pick_base(&m(32.0)), train::recommended(&m(32.0)));
        let models = std::env::temp_dir().join(format!("slf-hub-{}", std::process::id()));
        assert!(!downloaded(&models, small));
        std::fs::create_dir_all(hub_dir(&models, small)).unwrap();
        assert!(downloaded(&models, small));
        std::fs::remove_dir_all(models).ok();
        assert_eq!(learning_line(&Progress { step: 120, steps: 600, loss: None, valid_loss: None }), "Learning your style — step 120 of 600");
    }

    fn fake(home: &Path) -> Launch {
        let python = std::env::var("SLF_TEST_PYTHON").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/usr/bin/python3"));
        Launch { python, script: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake_train_server.py"), home: home.to_path_buf(), downloads: false, env: Vec::new(), gentle: false }
    }

    #[test]
    fn the_pipeline_frees_memory_trains_and_saves_the_blind_test_answers() {
        let home = std::env::temp_dir().join(format!("slf-voice-pipe-{}", std::process::id()));
        std::fs::remove_dir_all(&home).ok();
        let root = home.join("training");
        let pieces: Vec<Piece> = (0..60).map(|i| p(Some(&format!("Question number {i}?")), &format!("Here is my own answer number {i}, written my way."))).collect();
        let ex = examples(&[(Kind::ChatGpt, pieces)], &[], &BTreeSet::new());
        let freed = Arc::new(AtomicBool::new(false));
        let f2 = freed.clone();
        let plan = Plan { examples: ex, base: &train::BASES[0], settings: Settings { steps: 20, ..Settings::default() }, parent: None };
        let pipe = start(fake(&home), root.clone(), plan, Box::new(move |say| {
            f2.store(true, Ordering::SeqCst);
            say("Freed memory from test".into());
        }));
        let mut steps = Vec::new();
        while let Ok(s) = smol::block_on(pipe.events.recv()) {
            let done = matches!(s, Step::Finished(_));
            steps.push(s);
            if done {
                break;
            }
        }
        pipe.wait();
        assert!(freed.load(Ordering::SeqCst));
        let Some(Step::Finished(out)) = steps.last() else { panic!("no finish") };
        assert_eq!(out.error, None);
        let run = out.run.clone().unwrap();
        assert_eq!(run.status, Status::Done);
        assert!(steps.iter().any(|s| matches!(s, Step::Train(_))));
        assert!(steps.iter().any(|s| matches!(s, Step::Check { .. })));
        assert_eq!(latest(&root).map(|r| r.id), Some(run.id.clone()));
        let trained = answers(&run, true);
        assert!(!trained.is_empty() && trained.len() <= BLIND_ROUNDS as usize);
        assert!(answers(&run, false).len() <= SIDE_BY_SIDE as usize);
        assert_eq!(side_by_side(&run).len(), answers(&run, false).len());
        assert!(!rounds(&trained, &run.id).is_empty());
        let first_config = std::fs::read_to_string(run.adapter.join("adapter_config.json")).unwrap();
        assert!(first_config.contains("\"resume_adapter_file\": null"), "{first_config}");
        let more: Vec<Piece> = (0..70).map(|i| p(Some(&format!("Question number {i}?")), &format!("Here is my own answer number {i}, written my way."))).collect();
        let again = Plan { examples: examples(&[(Kind::ChatGpt, more)], &[], &BTreeSet::new()), base: &train::BASES[0], settings: Settings { steps: 20, ..Settings::default() }, parent: Some(run.id.clone()) };
        let pipe = start(fake(&home), root.clone(), again, Box::new(|_| {}));
        let last = std::iter::from_fn(|| smol::block_on(pipe.events.recv()).ok()).last();
        pipe.wait();
        let Some(Step::Finished(out)) = last else { panic!() };
        let second = out.run.clone().unwrap();
        assert_eq!(out.error, None);
        assert_eq!(second.resume.as_deref(), Some(run.adapter.join("adapters.safetensors").as_path()));
        let config = std::fs::read_to_string(second.adapter.join("adapter_config.json")).unwrap();
        assert!(config.contains(&run.adapter.join("adapters.safetensors").to_string_lossy().to_string()), "{config}");
        let few = Plan { examples: vec![], base: &train::BASES[0], settings: Settings::default(), parent: None };
        let pipe = start(fake(&home), root, few, Box::new(|_| {}));
        let last = std::iter::from_fn(|| smol::block_on(pipe.events.recv()).ok()).last();
        pipe.wait();
        let Some(Step::Finished(out)) = last else { panic!() };
        assert!(out.error.unwrap().contains("at least 10"));
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn checks_are_saved_per_run() {
        let data = std::env::temp_dir().join(format!("slf-voice-check-{}", std::process::id()));
        std::fs::remove_dir_all(&data).ok();
        assert_eq!(load_check(&data), Check::default());
        let c = Check { run: "r1".into(), picks: vec![0, 1, 1], knows: Some((4, 5)) };
        save_check(&data, &c).unwrap();
        assert_eq!(load_check(&data), c);
        std::fs::remove_dir_all(data).ok();
    }

    #[test]
    fn the_untrained_model_is_served_and_answers_before_any_training() {
        let home = std::env::temp_dir().join(format!("slf-voice-serve-{}", std::process::id()));
        std::fs::remove_dir_all(&home).ok();
        let run = plain_run(&home.join("training"), &train::BASES[0]);
        assert!(run.adapter.as_os_str().is_empty());
        let mut worker = Worker::start(&fake(&home)).unwrap();
        let end = worker.serve(&run, train::free_port().unwrap()).unwrap();
        let turns = crate::chat::request(crate::chat::Action::WriteLikeMe, "thanks for dinner", None, None);
        let text = crate::chat::stream(&end.url, &end.model, &turns, 0, 64, &mut |_| {}).unwrap();
        assert_eq!(text, "Fake answer: Write a message in my voice about: thanks for dinner");
        worker.stop().unwrap();
        drop(worker);
        std::fs::remove_dir_all(home).ok();
    }
}
