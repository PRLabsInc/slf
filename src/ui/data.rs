use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use slf::train::{self, Run, Status};
use slf::voice::{self, Learned};
use slf::waiting::{self, Incoming};
use slf::writing::{self, Kind, Piece, Source};

pub const NOTES_PATH: &str = "apple-notes";
pub const VOICE_MEMOS: &str = "Voice Memos";
pub const SCREENSHOTS: &str = "Screenshots";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    Edits,
    Mail,
    Messages,
    Notes,
    Files,
    Chats,
}

impl Group {
    pub const TABS: [Group; 6] = [Group::Mail, Group::Messages, Group::Notes, Group::Files, Group::Chats, Group::Edits];

    pub fn label(self) -> &'static str {
        match self {
            Group::Edits => "Your edits",
            Group::Mail => "Mail",
            Group::Messages => "Messages",
            Group::Notes => "Notes",
            Group::Files => "Files",
            Group::Chats => "Chats",
        }
    }
}

pub fn group_of(source: &Source) -> Group {
    match source.kind {
        Kind::Mail => Group::Mail,
        Kind::Messages => Group::Messages,
        Kind::ChatGpt | Kind::Claude => Group::Chats,
        Kind::Notes if source.path == NOTES_PATH || source.name == VOICE_MEMOS => Group::Notes,
        Kind::Notes => Group::Files,
    }
}

pub fn is_folder(source: &Source) -> bool {
    source.kind == Kind::Notes && source.path != NOTES_PATH && source.name != SCREENSHOTS && source.name != VOICE_MEMOS
}

#[derive(Clone, Debug)]
pub struct Item {
    pub learned: Learned,
    pub group: Group,
    pub title: String,
    pub when: Option<u64>,
    pub file: Option<String>,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub sources: Vec<Source>,
    pub items: Vec<Item>,
    pub counts: BTreeMap<Group, usize>,
    pub from_line: String,
    pub languages: Option<String>,
    pub days: Vec<(u64, [u32; 3])>,
    pub latest: Option<Run>,
    pub last_attempt: Option<Run>,
    pub verdicts: Vec<slf::verdict::Verdict>,
    pub lengths: Vec<f64>,
    pub top_to: Vec<(String, usize)>,
    pub knows: Option<(usize, usize)>,
    pub waiting: Vec<Incoming>,
    pub new_since: usize,
    pub tones: BTreeMap<String, String>,
    pub last_sent: BTreeMap<String, (String, u64)>,
    pub people: Vec<(String, String)>,
    pub langs: Vec<String>,
    pub insights: slf::insights::Insights,
}

impl Default for Snapshot {
    fn default() -> Self {
        Snapshot {
            sources: Vec::new(),
            items: Vec::new(),
            counts: BTreeMap::new(),
            from_line: String::new(),
            languages: None,
            days: Vec::new(),
            latest: None,
            last_attempt: None,
            verdicts: Vec::new(),
            lengths: Vec::new(),
            top_to: Vec::new(),
            knows: None,
            waiting: Vec::new(),
            new_since: 0,
            tones: BTreeMap::new(),
            last_sent: BTreeMap::new(),
            people: Vec::new(),
            langs: Vec::new(),
            insights: Default::default(),
        }
    }
}

impl Snapshot {
    pub fn read(&self) -> usize {
        self.sources.iter().map(|s| s.count).sum()
    }

    pub fn total(&self) -> usize {
        self.items.len()
    }

    pub fn trained(&self) -> bool {
        self.latest.is_some()
    }
}

pub fn from_line(sources: &[Source]) -> String {
    let mut names: Vec<String> = Vec::new();
    for (pred, name) in [
        (&(|s: &Source| s.kind == Kind::Mail) as &dyn Fn(&Source) -> bool, "Mail"),
        (&|s: &Source| s.kind == Kind::Messages, "Messages"),
        (&|s: &Source| s.kind == Kind::Notes && s.path == NOTES_PATH, "Notes"),
        (&|s: &Source| s.kind == Kind::ChatGpt, "your ChatGPT export"),
        (&|s: &Source| s.kind == Kind::Claude, "your Claude export"),
        (&|s: &Source| s.kind == Kind::Notes && s.name == VOICE_MEMOS, "Voice Memos"),
        (&|s: &Source| s.kind == Kind::Notes && s.name == SCREENSHOTS, "Screenshots"),
    ] {
        if sources.iter().any(pred) {
            names.push(name.to_string());
        }
    }
    let folders = sources.iter().filter(|s| is_folder(s)).count();
    match folders {
        0 => {}
        1 => names.push("1 folder".into()),
        n => names.push(format!("{n} folders")),
    }
    match names.len() {
        0 => String::new(),
        1 => format!("From {}", names[0]),
        n => format!("From {} and {}", names[..n - 1].join(", "), names[n - 1]),
    }
}

pub fn label(items: &[Item]) -> BTreeMap<Group, usize> {
    let mut out = BTreeMap::new();
    for i in items {
        *out.entry(i.group).or_insert(0) += 1;
    }
    out
}

pub fn items(all: &[(Source, Vec<Piece>)], edits: &[voice::Edit], forgotten: &BTreeSet<String>) -> Vec<Item> {
    let mut out = unsorted(all, edits, forgotten);
    out.sort_by(|a, b| b.when.cmp(&a.when));
    out
}

fn unsorted(all: &[(Source, Vec<Piece>)], edits: &[voice::Edit], forgotten: &BTreeSet<String>) -> Vec<Item> {
    let pairs: Vec<(Kind, Vec<Piece>)> = all.iter().map(|(s, p)| (s.kind, p.clone())).collect();
    let learned = voice::learned(&pairs, edits, forgotten);
    let mut owner: BTreeMap<String, (Group, String, String, Option<u64>)> = BTreeMap::new();
    for (s, pieces) in all {
        for p in pieces {
            let t = p.text.trim();
            if t.is_empty() {
                continue;
            }
            let id = voice::example_id(t);
            owner.entry(id).or_insert_with(|| (group_of(s), p.file.clone().unwrap_or_default(), p.title.clone(), p.when));
        }
    }
    let edit_when: BTreeMap<String, u64> = edits.iter().map(|e| (voice::example_id(e.text.trim()), e.at)).collect();
    learned
        .into_iter()
        .map(|l| {
            if l.kind.is_none() {
                let when = edit_when.get(&l.id).copied();
                return Item { learned: l, group: Group::Edits, title: String::new(), when, file: None };
            }
            match owner.get(&l.id) {
                Some((g, f, t, w)) => Item { group: *g, title: t.clone(), when: *w, file: (*g == Group::Files && f.starts_with('/')).then(|| f.clone()), learned: l },
                None => Item { group: Group::Files, title: String::new(), when: None, file: None, learned: l },
            }
        })
        .collect::<Vec<_>>()
        
}

pub fn days(all: &[(Source, Vec<Piece>)]) -> Vec<(u64, [u32; 3])> {
    let mut out: BTreeMap<u64, [u32; 3]> = BTreeMap::new();
    for (s, pieces) in all {
        let lane = match s.kind {
            Kind::Mail => 0,
            Kind::Messages => 1,
            _ => 2,
        };
        for w in pieces.iter().filter_map(|p| p.when) {
            out.entry(w / 86_400).or_insert([0; 3])[lane] += 1;
        }
    }
    out.into_iter().collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Month,
    Year,
    All,
}

pub fn series(days: &[(u64, [u32; 3])], range: Range, today: u64) -> Vec<[f64; 3]> {
    if days.is_empty() {
        return Vec::new();
    }
    let (from, bucket, count) = match range {
        Range::Month => (today.saturating_sub(29), 1, 30),
        Range::Year => (today.saturating_sub(364), 365 / 12, 12),
        Range::All => {
            let first = days[0].0.min(today);
            let span = today - first + 1;
            let buckets = span.div_ceil(30).clamp(2, 48);
            (first, span.div_ceil(buckets).max(1), buckets)
        }
    };
    let mut out = vec![[0.0; 3]; count as usize];
    for (d, lanes) in days {
        if *d < from || *d > today {
            continue;
        }
        let i = (((d - from) / bucket) as usize).min(out.len() - 1);
        for (k, v) in lanes.iter().enumerate() {
            out[i][k] += *v as f64;
        }
    }
    out
}

pub fn load(data: &Path, now: u64) -> Snapshot {
    let all = writing::all_pieces(data);
    let edits = voice::edits(data);
    let forgotten = voice::forgotten(data);
    let items = items(&all, &edits, &forgotten);
    let counts = label(&items);
    let pairs: Vec<(Kind, Vec<Piece>)> = all.iter().map(|(s, p)| (s.kind, p.clone())).collect();
    let languages = voice::languages_line(&pairs);
    let root = train::training_root(data);
    let latest = voice::latest(&root);
    let last_attempt = voice::runs(&root).into_iter().next();
    let check = voice::load_check(data);
    let knows = latest.as_ref().filter(|r| check.run == r.id).and_then(|_| check.knows);
    let sent: Vec<&str> = all.iter().filter(|(s, _)| matches!(s.kind, Kind::Mail | Kind::Messages)).flat_map(|(_, p)| p.iter().filter_map(|p| p.contact.as_deref())).collect();
    let sent_counts = waiting::sent_counts(sent);
    let waiting = slf::sources::waiting_on_you(data, now);
    let wanted: BTreeSet<&str> = waiting.iter().map(|w| w.contact.as_str()).collect();
    let all_tones: BTreeMap<String, String> = voice::tones(&pairs).into_iter().filter_map(|(c, t)| t.hint().map(|h| (c, h))).collect();
    let tones: BTreeMap<String, String> = all_tones.iter().filter(|(c, _)| wanted.contains(c.as_str())).map(|(c, h)| (c.clone(), h.clone())).collect();
    let mut ranked: Vec<(&String, &String)> = all_tones.iter().collect();
    ranked.sort_by_key(|(c, _)| std::cmp::Reverse(sent_counts.get(c.as_str()).copied().unwrap_or(0)));
    let people: Vec<(String, String)> = ranked.into_iter().take(12).map(|(c, h)| (c.clone(), h.clone())).collect();
    let mut lang_counts: BTreeMap<String, usize> = BTreeMap::new();
    for (_, pieces) in &pairs {
        for p in pieces {
            if let Some(l) = p.language.as_deref().filter(|l| slf::apple::language_name(l).is_some()) {
                *lang_counts.entry(l.to_string()).or_insert(0) += 1;
            }
        }
    }
    let spoken: usize = lang_counts.values().sum();
    let mut langs: Vec<(String, usize)> = lang_counts.into_iter().filter(|(_, n)| *n >= 3 && *n * 20 >= spoken).collect();
    langs.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let langs: Vec<String> = langs.into_iter().map(|(l, _)| l).take(8).collect();
    let mut last_sent: BTreeMap<String, (String, u64)> = BTreeMap::new();
    for (s, pieces) in &all {
        if !matches!(s.kind, Kind::Mail | Kind::Messages) {
            continue;
        }
        for p in pieces {
            if let (Some(c), Some(w)) = (p.contact.as_deref(), p.when)
                && wanted.contains(c)
                && last_sent.get(c).is_none_or(|(_, old)| w > *old)
            {
                last_sent.insert(c.to_string(), (p.text.clone(), w));
            }
        }
    }
    let mut to_counts: BTreeMap<String, usize> = BTreeMap::new();
    for (_, pieces) in &all {
        for p in pieces {
            if let Some(t) = &p.to {
                *to_counts.entry(t.clone()).or_insert(0) += p.text.lines().filter(|l| !l.trim().is_empty()).count().max(1);
            }
        }
    }
    let mut top_to: Vec<(String, usize)> = to_counts.into_iter().collect();
    top_to.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    top_to.truncate(5);
    let since = latest.as_ref().map(|r| r.started).unwrap_or(0);
    let new_since = if latest.is_some() { items.iter().filter(|i| i.when.is_some_and(|w| w > since)).count() } else { 0 };
    let samples: Vec<slf::insights::Sample> = items
        .iter()
        .flat_map(|i| {
            let bubbles: Vec<&str> = if i.group == Group::Messages { i.learned.text.lines().filter(|l| !l.trim().is_empty()).collect() } else { vec![i.learned.text.as_str()] };
            bubbles.into_iter().map(move |text| slf::insights::Sample { text, when: i.when, to_person: matches!(i.group, Group::Mail | Group::Messages), mail: i.group == Group::Mail, english: i.learned.language.as_deref().is_none_or(|l| l == "en") })
        })
        .collect();
    let mut lengths = vec![0.0; 21];
    for s in samples.iter().filter(|s| s.to_person && !s.mail) {
        let n = s.text.split_whitespace().count();
        if n > 0 {
            lengths[n.min(21) - 1] += 1.0;
        }
    }
    let insights = slf::insights::of(&samples, &slf::insights::local_hour_and_weekday);
    drop(samples);
    Snapshot {
        insights,
        from_line: from_line(&all.iter().map(|(s, _)| s.clone()).collect::<Vec<_>>()),
        days: days(&all),
        sources: all.into_iter().map(|(s, _)| s).collect(),
        items,
        counts,
        languages,
        latest,
        last_attempt: last_attempt.filter(|r| matches!(r.status, Status::Failed)),
        verdicts: slf::verdict::load(data),
        lengths,
        top_to,
        knows,
        waiting,
        new_since,
        tones,
        last_sent,
        people,
        langs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(kind: Kind, name: &str, path: &str) -> Source {
        Source { id: format!("{name}-{path}"), kind, name: name.into(), path: path.into(), count: 1, added: 0, skipped: Vec::new(), left_out: 0 }
    }

    fn piece(text: &str, when: u64) -> Piece {
        Piece { text: text.into(), when: Some(when), ..Default::default() }
    }

    #[test]
    fn the_from_line_names_each_kind_of_writing_once() {
        let s = vec![src(Kind::Mail, "Mail", "mail"), src(Kind::Notes, "Notes", NOTES_PATH), src(Kind::Notes, "Work", "/w"), src(Kind::Notes, "Home", "/h")];
        assert_eq!(from_line(&s), "From Mail, Notes and 2 folders");
        assert_eq!(from_line(&s[..1]), "From Mail");
        assert_eq!(from_line(&[]), "");
    }

    #[test]
    fn every_learned_item_lands_in_exactly_one_group() {
        let a = (src(Kind::Mail, "Mail", "mail"), vec![piece("Thanks, that works. I will bring the signed copy on Thursday.", 86_400 * 3)]);
        let b = (src(Kind::Notes, "Work", "/w"), vec![piece("Thanks, that works. I will bring the signed copy on Thursday.", 86_400 * 4), piece("The lease notice period is two months from the first.", 86_400 * 5)]);
        let all = vec![a, b];
        let it = items(&all, &[], &BTreeSet::new());
        assert_eq!(it.len(), 2);
        let c = label(&it);
        assert_eq!(c.get(&Group::Mail), Some(&1));
        assert_eq!(c.get(&Group::Files), Some(&1));
        assert_eq!(c.values().sum::<usize>(), it.len());
    }

    #[test]
    fn the_chart_buckets_only_real_days() {
        let d = vec![(9, [1, 0, 0]), (39, [0, 2, 1])];
        let m = series(&d, Range::Month, 39);
        assert_eq!(m.len(), 30);
        assert_eq!(m[29], [0.0, 2.0, 1.0]);
        assert_eq!(m.iter().map(|v| v[0]).sum::<f64>(), 0.0);
        let all = series(&d, Range::All, 39);
        assert_eq!(all.iter().map(|v| v[0] + v[1] + v[2]).sum::<f64>(), 4.0);
        assert!(series(&[], Range::Year, 39).is_empty());
    }
}
#[cfg(test)]
mod fixture {
    use slf::train::{self, Answer, Message, Status};
    use slf::waiting::Incoming;
    use slf::writing::{self, Kind, Piece};

    fn piece(text: &str, contact: Option<&str>, when: u64, context: Option<&str>) -> Piece {
        Piece { text: text.into(), contact: contact.map(str::to_string), when: Some(when), context: context.map(str::to_string), language: Some("en".into()), ..Default::default() }
    }

    #[test]
    #[ignore]
    fn make_fixture() {
        let dir = std::path::PathBuf::from(std::env::var("SLF_FIXTURE").expect("SLF_FIXTURE"));
        let trained = std::env::var("SLF_FIXTURE_TRAINED").is_ok();
        std::fs::remove_dir_all(&dir).ok();
        let now = train::now();
        let day = 86_400;
        let lines = [
            "Thanks, that works. I will bring the signed copy on Thursday.",
            "Quick heads up: the brochure draft is running late, you will have it Monday.",
            "Sounds good to me, let's go with the second layout and keep the photos.",
            "I can do a call at ten tomorrow if that still suits you.",
            "Sorry for the slow reply, the numbers look right, please go ahead.",
            "Happy to help. I'll send the notes over after lunch today.",
        ];
        let texts = ["yes!! the one with the dog is the best", "running 10 min late, start without me", "haha no way, see you saturday then", "can you grab bread on the way? the good one", "made it home, thanks for tonight", "ok deal, 7 at mine"];
        let mail: Vec<Piece> = (0..180).map(|i| piece(lines[i % lines.len()], Some(["robin@example.com", "studio@example.com"][i % 2]), now - (i as u64 * 2 + 1) * day, None)).collect();
        let msgs: Vec<Piece> = (0..260).map(|i| piece(&format!("{} {}", texts[i % texts.len()], i), Some(["+1 555 0100", "+1 555 0101"][i % 2]), now - (i as u64 + 1) * day, None)).collect();
        let notes: Vec<Piece> = (0..24).map(|i| Piece { title: format!("Note {i}"), ..piece(&format!("Dentist moved to the 11th at 9:30, bring the insurance card. Reminder {i}."), None, now - (i as u64 * 9 + 1) * day, None) }).collect();
        writing::save(&dir, Kind::Mail, "Mail", "mail", mail, now).unwrap();
        writing::save(&dir, Kind::Messages, "Messages", "messages", msgs, now).unwrap();
        writing::save(&dir, Kind::Notes, "Notes", super::NOTES_PATH, notes, now).unwrap();
        writing::save(&dir, Kind::Notes, "Work", "/tmp/slf-fixture-work", vec![piece("Lease renewal terms: the notice period is two months from the first of the month.", None, now - 30 * day, None)], now).unwrap();
        let inc = |source, contact: &str, name: &str, text: &str, ago: u64| Incoming { source, contact: contact.into(), name: Some(name.into()), sender_hint: contact.into(), text: text.into(), when: now - ago * day, people: 1, newsletter: false };
        let wd = writing::dir(&dir);
        std::fs::write(wd.join("incoming-messages.json"), serde_json::to_vec(&vec![inc(Kind::Messages, "+1 555 0100", "Avery", "Are we still on for Saturday? I can bring the salad if you do the bread.", 2), inc(Kind::Messages, "+1 555 0101", "Sam", "Did you get a chance to look at the listing I sent?", 3)]).unwrap()).unwrap();
        std::fs::write(wd.join("incoming-mail.json"), serde_json::to_vec(&vec![inc(Kind::Mail, "robin@example.com", "Robin Example", "Could you confirm the new billing address for the October invoice?", 4)]).unwrap()).unwrap();
        if trained {
            let root = train::training_root(&dir);
            let base = &train::BASES[0];
            let mut run = train::new_run(&root, slf::voice::TASK, base, "fixture", train::Settings::default(), now - day);
            run.status = Status::Done;
            run.finished = Some(now - day + 600);
            std::fs::create_dir_all(&run.adapter).unwrap();
            std::fs::write(run.adapter.join("adapters.safetensors"), b"x").unwrap();
            let a = |q: &str, real: &str, model: &str| Answer { messages: vec![Message::new("user", q)], expected: real.into(), answer: model.into() };
            let answers = vec![
                a("Are we still on for Saturday? I can bring the salad.", "yes!! saturday works. bread is on me, come by around 7?", "yes saturday is good! I'll grab bread on the way. 7ish at mine?"),
                a("Can you send the draft?", "Sure, sending it over after lunch.", "Of course, you'll have it this afternoon."),
            ];
            let body: String = answers.iter().map(|x| serde_json::to_string(x).unwrap() + "\n").collect();
            std::fs::write(run.adapter.parent().unwrap().join("answers.jsonl"), body).unwrap();
            train::record(&root, &run).unwrap();
        }
    }
}
