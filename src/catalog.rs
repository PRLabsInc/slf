use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::writing::{Kind, Piece, Source};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dated {
    Name,
    Folder,
    Added,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Doc {
    pub file: String,
    pub title: String,
    pub top: String,
    pub trail: Vec<String>,
    pub year: i32,
    pub month: Option<u32>,
    pub day: Option<u32>,
    pub period: Option<String>,
    pub dated: Dated,
    pub area: String,
    pub party: Option<String>,
    pub what: Option<String>,
    pub pieces: usize,
    pub private: bool,
    #[serde(default)]
    pub series: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub docs: Vec<Doc>,
    pub code: usize,
    pub exports: usize,
}

#[derive(Serialize, Deserialize)]
struct CachedCatalog {
    sig: String,
    catalog: Catalog,
}

pub fn load_cached(data: &Path, sig: &str) -> Option<Catalog> {
    let raw = std::fs::read(data.join("profile").join("catalog.json")).ok()?;
    let cached: CachedCatalog = serde_json::from_slice(&raw).ok()?;
    (cached.sig == sig).then_some(cached.catalog)
}

pub fn save_cached(data: &Path, sig: &str, catalog: &Catalog) {
    let p = data.join("profile").join("catalog.json");
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    if let Ok(bytes) = serde_json::to_vec(&CachedCatalog { sig: sig.to_string(), catalog: catalog.clone() }) {
        let tmp = p.with_extension(format!("tmp.{}", std::process::id()));
        if std::fs::write(&tmp, bytes).is_ok() {
            std::fs::rename(tmp, p).ok();
        }
    }
}

pub const AREAS: [(&str, &str); 12] = [
    ("money", "Money and taxes"),
    ("contracts", "Contracts and clients"),
    ("company", "Companies"),
    ("insurance", "Insurance and vehicles"),
    ("identity", "Identity and legal"),
    ("family", "Family"),
    ("health", "Health"),
    ("home", "Home"),
    ("travel", "Travel"),
    ("education", "Education and career"),
    ("projects", "Projects and plans"),
    ("other", "Everything else"),
];

const RULES: [(&str, &[&str]); 11] = [
    ("insurance", &["insurance", "mediclaim", "policy", "policies", "rto", "car", "vehicle"]),
    ("contracts", &["contract", "contracts", "agreement", "nda", "offer", "consultancy", "sow", "engagement"]),
    ("company", &["roc", "incorporation", "resolution", "moa", "aoa", "director", "directors", "iec", "formation", "shareholder", "shareholders", "bylaws", "ein", "inc", "aoc", "opc", "board", "stakeholders", "members", "ownership"]),
    ("family", &["birth", "kundli", "marriage", "wedding", "family"]),
    ("health", &["health", "medical", "vaccination", "prescription", "hospital", "lab"]),
    ("home", &["rent", "electricity", "interiors", "maintenance", "wifi", "broadband", "possession", "airtel"]),
    ("travel", &["travel", "ticket", "tickets", "boarding", "itinerary", "hotel", "flight", "flights"]),
    ("education", &["marksheet", "degree", "resume", "cv", "course", "transcript", "university", "school", "reference"]),
    ("money", &["gst", "tds", "itr", "tax", "taxes", "bank", "statement", "statements", "invoice", "invoices", "firc", "challan", "challans", "balance", "books", "receipt", "receipts", "salary", "payslip", "form 16", "bill", "bills", "timesheet", "advance", "finance", "interest", "loan", "payment", "expense", "accounting"]),
    ("identity", &["passport", "visa", "aadhaar", "aadhar", "pan", "certificate", "license", "licence", "voter", "verification"]),
    ("projects", &["pitch", "deck", "roadmap", "proposal", "plan", "prd", "spec", "summary", "sync", "notes"]),
];

fn area_of(text: &str) -> Option<&'static str> {
    let hay = format!(" {} ", crate::search::name_words(text).join(" "));
    RULES.iter().find(|(_, words)| words.iter().any(|w| hay.contains(&format!(" {w} ")))).map(|(a, _)| *a)
}

const PRIVATE: [&str; 6] = ["credentials", "passphrase", "password", "secrets", "private key", "recovery"];
pub fn is_private(path: &Path, home: &str) -> bool {
    let file = path.to_string_lossy();
    let low = file.strip_prefix(home).unwrap_or(&file).to_lowercase();
    PRIVATE.iter().any(|w| low.contains(w))
}

const CODE_FOLDERS: [&str; 5] = ["code", "developer", "repos", "github", "src"];
const EXPORT_FOLDERS: [&str; 2] = ["exports", "takeout"];
const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

pub fn area_title(id: &str) -> &'static str {
    AREAS.iter().find(|(a, _)| *a == id).map(|(_, t)| *t).unwrap_or("Everything else")
}

fn runs(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        match (c.is_ascii_digit(), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                out.push((s, &text[s..i]));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s, &text[s..]));
    }
    out
}

fn year(text: &str) -> Option<i32> {
    text.parse::<i32>().ok().filter(|y| text.len() == 4 && (1990..=2035).contains(y))
}

fn full_date(name: &str) -> Option<(i32, u32, u32)> {
    let r = runs(name);
    for w in r.windows(3) {
        if let (Some(y), Ok(m), Ok(d)) = (year(w[0].1), w[1].1.parse::<u32>(), w[2].1.parse::<u32>()) {
            let tight = w[1].0 == w[0].0 + 5 && w[2].0 == w[1].0 + w[1].1.len() + 1;
            if tight && (1..=12).contains(&m) && (1..=31).contains(&d) {
                return Some((y, m, d));
            }
        }
    }
    None
}

fn month_in(text: &str) -> Option<u32> {
    let low = text.to_lowercase();
    low.split(|c: char| !c.is_alphabetic()).filter(|w| w.len() >= 3).find_map(|w| MONTHS.iter().position(|m| w.starts_with(m) && (w.len() == 3 || "january february march april may june july august september october november december".split(' ').any(|full| full == w))).map(|n| n as u32 + 1))
}

fn fiscal(part: &str) -> Option<(i32, String)> {
    let low = part.to_lowercase().replace(' ', "");
    for tag in ["fy", "ay"] {
        if let Some(at) = low.find(tag) {
            let rest = &low[at + 2..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Some(y) = year(&digits) {
                let start = if tag == "ay" { y - 1 } else { y };
                return Some((start, format!("FY{}-{:02}", start, (start + 1) % 100)));
            }
        }
    }
    None
}

fn loose_year(text: &str) -> Option<i32> {
    runs(text).into_iter().find_map(|(_, r)| year(r).filter(|y| (2000..=2035).contains(y)))
}

fn local(unix: u64) -> (i32, u32) {
    let t = unix as libc::time_t;
    let mut out: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut out) };
    (out.tm_year + 1900, out.tm_mon as u32 + 1)
}

fn code(path: &Path, seen: &mut BTreeMap<String, bool>) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if matches!(ext.as_str(), "html" | "htm" | "css" | "js" | "ts" | "json" | "yml" | "yaml" | "toml" | "rs" | "go" | "py" | "sh" | "lua" | "xml") {
        return true;
    }
    let Some(dir) = path.parent() else { return false };
    let key = dir.to_string_lossy().to_string();
    if let Some(known) = seen.get(&key) {
        return *known;
    }
    let mut at = Some(dir);
    let mut found = false;
    while let Some(d) = at {
        if d.join(".git").exists() || d.join("package.json").exists() || d.join("Cargo.toml").exists() || d.join("go.mod").exists() {
            found = true;
            break;
        }
        at = d.parent();
    }
    seen.insert(key, found);
    found
}

fn place<'a>(rel: &'a str) -> Option<Vec<&'a str>> {
    let parts: Vec<&str> = rel.split('/').collect();
    let dirs = &parts[..parts.len().saturating_sub(1)];
    let first = dirs.first().copied()?;
    if matches!(first, "Documents" | "Downloads" | "Desktop") {
        return Some(dirs.to_vec());
    }
    if first == "Library" {
        if dirs.len() >= 3 && matches!(dirs[1], "Mobile Documents" | "CloudStorage") {
            return Some(std::iter::once("Documents").chain(dirs[3..].iter().copied()).collect());
        }
        return None;
    }
    if first.starts_with('.') || matches!(first, "Applications" | "Music" | "Movies" | "Pictures" | "Public") {
        return None;
    }
    Some(std::iter::once("Documents").chain(dirs.iter().copied()).collect())
}

pub fn is_personal_file(path: &Path, home: &str) -> bool {
    let file = path.to_string_lossy();
    let rel = file.strip_prefix(home).unwrap_or(&file).trim_start_matches('/');
    let Some(dirs) = place(rel) else { return false };
    let top = match dirs.len() {
        0 => return false,
        1 => dirs[0],
        _ => dirs[1],
    };
    let low_top = top.to_lowercase();
    if CODE_FOLDERS.contains(&low_top.as_str()) || EXPORT_FOLDERS.contains(&low_top.as_str()) {
        return false;
    }
    let mut seen = BTreeMap::new();
    !code(path, &mut seen)
}

pub fn build(all: &[(Source, Vec<Piece>)], home: &str) -> Catalog {
    let mut by_file: BTreeMap<&str, (usize, Option<u64>, &str)> = BTreeMap::new();
    for (s, pieces) in all {
        if s.kind != Kind::Notes {
            continue;
        }
        for p in pieces {
            if let Some(f) = p.file.as_deref() {
                let e = by_file.entry(f).or_insert((0, p.when, p.title.as_str()));
                e.0 += 1;
            }
        }
    }
    let mut out = Catalog::default();
    let mut seen = BTreeMap::new();
    for (file, (pieces, when, _)) in by_file {
        let path = Path::new(file);
        let rel = file.strip_prefix(home).unwrap_or(file).trim_start_matches('/');
        let placed = place(rel);
        let outside = placed.is_none();
        let dirs = placed.unwrap_or_default();
        let top = match dirs.len() {
            0 => "Home folder".to_string(),
            1 => dirs[0].to_string(),
            _ if matches!(dirs[0], "Documents" | "Downloads" | "Desktop") => dirs[1].to_string(),
            _ => dirs[0].to_string(),
        };
        let low_top = top.to_lowercase();
        if outside || code(path, &mut seen) || CODE_FOLDERS.contains(&low_top.as_str()) {
            out.code += 1;
            continue;
        }
        if EXPORT_FOLDERS.contains(&low_top.as_str()) {
            out.exports += 1;
            continue;
        }
        let trail: Vec<String> = dirs.iter().skip(if dirs.len() > 1 && matches!(dirs[0], "Documents" | "Downloads" | "Desktop") { 2 } else { 1 }).map(|d| d.to_string()).collect();
        let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let private = is_private(path, home);
        let fy = trail.iter().rev().find_map(|d| fiscal(d)).or_else(|| fiscal(&name));
        let folder_year = trail.iter().rev().find_map(|d| loose_year(d));
        let folder_month = trail.iter().rev().find_map(|d| month_in(d).filter(|_| d.chars().count() <= 14));
        let stamp = when.or_else(|| std::fs::metadata(path).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()));
        let (year, month, day, dated) = if let Some((y, m, d)) = full_date(&name) {
            (y, Some(m), Some(d), Dated::Name)
        } else if let Some(y) = loose_year(&name) {
            (y, month_in(&name), None, Dated::Name)
        } else if let Some((y, _)) = &fy {
            (*y, None, None, Dated::Folder)
        } else if let Some(y) = folder_year {
            (y, folder_month, None, Dated::Folder)
        } else {
            let (y, m) = stamp.map(local).unwrap_or((0, 1));
            (y, Some(m), None, Dated::Added)
        };
        let (this_year, _) = local(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0));
        let (year, month, day, dated) = if year > this_year || year == 0 {
            let (y, m) = stamp.map(local).unwrap_or((this_year, 1));
            (y, Some(m), None, Dated::Added)
        } else {
            (year, month, day, dated)
        };
        let area = area_of(&name).or_else(|| trail.iter().rev().find_map(|d| area_of(d))).or_else(|| area_of(&top)).unwrap_or("other");
        let bits: Vec<&str> = name.split(" - ").map(str::trim).collect();
        let (party, what) = if bits.len() >= 3 && full_date(bits[0]).is_some() { (Some(bits[1].to_string()), Some(bits[2..].join(", "))) } else { (None, None) };
        out.docs.push(Doc { file: file.to_string(), title: name, top, trail, year, month, day, period: fy.map(|(_, label)| label), dated, area: area.to_string(), party, what, pieces, private, series: None });
    }
    out.docs.sort_by(|a, b| (b.year, b.month, b.day).cmp(&(a.year, a.month, a.day)).then(a.title.cmp(&b.title)));
    link_series(&mut out.docs);
    out
}

pub fn years(catalog: &Catalog) -> Vec<i32> {
    let mut out: Vec<i32> = catalog.docs.iter().map(|d| d.year).filter(|y| *y > 0).collect();
    out.sort_unstable();
    out.dedup();
    out.reverse();
    out
}

pub const TAGS: [(&str, &[&str]); 26] = [
    ("Car insurance", &["car insurance", "motor insurance", "vehicle insurance", "private car policy", "private car package", "motor policy", "car policy"]),
    ("Health insurance", &["health insurance", "mediclaim", "medical insurance"]),
    ("Life insurance", &["life insurance", "term insurance"]),
    ("Vehicle service", &["car service", "vehicle service", "first service", "service invoice", "service history"]),
    ("Electricity bill", &["electricity bill", "electricity"]),
    ("Phone and internet", &["airtel", "broadband", "mobile bill", "postpaid", "wifi"]),
    ("Tax return", &["itr", "income tax return", "tax return", "computation of income"]),
    ("GST", &["gst", "gstr"]),
    ("TDS", &["tds", "form 16", "form16", "26as"]),
    ("Bank statement", &["bank statement", "transaction history", "account statement", "statement of account"]),
    ("FIRC", &["firc", "inward remittance", "remittance"]),
    ("Timesheet", &["timesheet"]),
    ("Invoice", &["invoice"]),
    ("Payslip", &["payslip", "salary slip"]),
    ("Contract", &["agreement", "contract", "sow", "statement of work", "nda", "offer letter"]),
    ("Company filing", &["moa", "aoa", "incorporation", "roc", "board resolution", "memorandum of association", "articles of association"]),
    ("Passport", &["passport"]),
    ("Visa", &["visa"]),
    ("Birth certificate", &["birth certificate"]),
    ("Rent", &["rent agreement", "rent receipt", "lease", "rental"]),
    ("Property", &["possession", "payment plan", "allotment", "sale deed", "installment"]),
    ("Medical", &["prescription", "lab report", "medical report", "vaccination", "discharge summary"]),
    ("Travel booking", &["boarding pass", "itinerary", "flight ticket", "e ticket", "hotel booking"]),
    ("Resume", &["resume", "curriculum vitae"]),
    ("Education", &["marksheet", "degree certificate", "transcript"]),
    ("Receipt", &["receipt"]),
];

fn flat(text: &str) -> String {
    format!(" {} ", crate::search::name_words(text).join(" ").to_lowercase())
}

pub fn tags_in(text: &str) -> Vec<&'static str> {
    let hay = flat(text);
    TAGS.iter().filter(|(_, phrases)| phrases.iter().any(|p| hay.contains(&format!(" {p} ")))).map(|(t, _)| *t).collect()
}

const BROAD: [&str; 40] = [
    "first", "plan", "form", "history", "statement", "report", "service", "bill", "account", "payment", "work", "income", "return", "term", "life", "pass", "sale", "letter", "offer", "booking", "policy", "package", "private", "mobile", "phone", "internet", "summary",
    "association", "articles", "memorandum", "board", "resolution", "certificate", "slip", "lab", "flight", "hotel", "and", "the", "transaction",
];

fn single(word: &str) -> String {
    let w = word.to_lowercase();
    if w.chars().count() > 4 && w.ends_with("ies") {
        format!("{}y", &w[..w.len() - 3])
    } else if w.chars().count() > 3 && w.ends_with('s') && !w.ends_with("ss") {
        w[..w.len() - 1].to_string()
    } else {
        w
    }
}

pub fn topics(question: &str) -> Vec<&'static str> {
    let mut out = tags_in(question);
    if !out.is_empty() {
        return out;
    }
    let asked: Vec<String> = question.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3).map(single).filter(|w| !BROAD.contains(&w.as_str())).collect();
    let near: Vec<&'static str> = TAGS
        .iter()
        .filter(|(name, phrases)| std::iter::once(name).chain(phrases.iter()).flat_map(|p| p.split(' ')).map(single).any(|w| asked.contains(&w)))
        .map(|(t, _)| *t)
        .collect();
    if near.len() <= 4 {
        for t in near {
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out
}

pub fn keep_label(text: &str) -> Option<&'static str> {
    static KEPT: std::sync::OnceLock<std::sync::Mutex<std::collections::BTreeSet<&'static str>>> = std::sync::OnceLock::new();
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    if clean.is_empty() || clean.chars().count() > 40 {
        return None;
    }
    if let Some((t, _)) = TAGS.iter().find(|(t, _)| t.to_lowercase() == clean) {
        return Some(*t);
    }
    let mut kept = KEPT.get_or_init(Default::default).lock().ok()?;
    if let Some(have) = kept.get(clean.as_str()) {
        return Some(*have);
    }
    let made: &'static str = Box::leak(clean.into_boxed_str());
    kept.insert(made);
    Some(made)
}

pub fn about<'a>(docs: &'a [Doc], tags: &std::collections::BTreeMap<String, Vec<&'static str>>, question: &str, cap: usize) -> Vec<&'a Doc> {
    let mut wanted = topics(question);
    let asked = flat(question);
    let own: std::collections::BTreeSet<&'static str> = tags.values().flatten().copied().filter(|t| !TAGS.iter().any(|(k, _)| k == t)).collect();
    for t in own {
        if !wanted.contains(&t) && (asked.contains(&format!(" {t} ")) || asked.contains(&format!(" {t}s "))) {
            wanted.insert(0, t);
        }
    }
    let mut lists: Vec<Vec<&Doc>> = wanted
        .iter()
        .map(|t| {
            let mut l: Vec<&Doc> = docs.iter().filter(|d| !d.private && tags.get(&d.file).is_some_and(|v| v.contains(t))).collect();
            l.sort_by_key(|d| std::cmp::Reverse((d.year, d.month, d.day)));
            l
        })
        .collect();
    let mut out: Vec<&Doc> = Vec::new();
    let mut round = 0;
    while out.len() < cap && lists.iter().any(|l| l.len() > round) {
        for l in &mut lists {
            if let Some(d) = l.get(round) {
                if out.len() < cap && !out.iter().any(|o| o.file == d.file || (o.title == d.title && o.year == d.year)) {
                    out.push(d);
                }
            }
        }
        round += 1;
    }
    out
}

pub fn tags(doc: &Doc, what: &str) -> Vec<&'static str> {
    let mut out = tags_in(&format!("{} {}", doc.title, doc.trail.join(" ")));
    for t in tags_in(what) {
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out.truncate(3);
    out
}

const NOISE: [&str; 40] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "sept", "oct", "nov", "dec", "january", "february", "march", "april", "june", "july", "august", "september", "october", "november", "december", "fy", "ay", "copy", "final", "new", "old", "updated", "signed", "scan",
    "to", "the", "of", "and", "for", "pdf", "page",
];


fn pattern(title: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in crate::search::name_words(title) {
        let low = w.to_lowercase();
        let keep = low.chars().count() > 2 && low.chars().all(|c| c.is_alphabetic()) && !low.chars().all(|c| c == 'x') && !NOISE.contains(&low.as_str());
        if keep && !out.contains(&low) {
            out.push(low);
        }
    }
    out
}

fn titled(words: &[String]) -> String {
    words.iter().map(|w| if !w.chars().any(|c| "aeiouy".contains(c)) || ["itr", "tds", "gst", "sow", "nda", "firc", "hdfc", "icici"].contains(&w.as_str()) { w.to_uppercase() } else { let mut c = w.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() }).collect::<Vec<_>>().join(" ")
}

fn dated_folder(name: &str) -> bool {
    name.chars().filter(|c| c.is_ascii_digit()).count() >= 4
}

pub fn link_series(docs: &mut [Doc]) {
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    for (i, d) in docs.iter().enumerate() {
        if d.private {
            continue;
        }
        let words = pattern(&d.title);
        if words.is_empty() {
            continue;
        }
        let mut sorted = words.clone();
        sorted.sort();
        let (key, name) = if words.len() == 1 {
            let folder = d.trail.iter().rev().find(|f| !dated_folder(f)).cloned().unwrap_or_else(|| d.top.clone());
            let inside = pattern(&folder);
            if inside.contains(&words[0]) || inside.is_empty() { (format!("{} / {}", folder.to_lowercase(), words[0]), titled(&words)) } else { (format!("{} / {}", folder.to_lowercase(), words[0]), format!("{} in {}", titled(&words), folder)) }
        } else {
            (sorted.join(" "), titled(&words))
        };
        names.entry(key.clone()).or_insert(name);
        groups.entry(key).or_default().push(i);
    }
    for (key, members) in groups {
        let mut seen = std::collections::BTreeSet::new();
        let distinct = members.iter().filter(|i| seen.insert((docs[**i].year, docs[**i].month, docs[**i].day, docs[**i].title.clone()))).count();
        if distinct >= 3 {
            for i in members {
                docs[i].series = names.get(&key).cloned();
            }
        }
    }
}

pub struct Run {
    pub name: String,
    pub count: usize,
    pub from: i32,
    pub to: i32,
    pub rhythm: Option<&'static str>,
}

pub fn runs_in(catalog: &Catalog) -> Vec<Run> {
    let mut by: BTreeMap<&str, Vec<&Doc>> = BTreeMap::new();
    for d in &catalog.docs {
        if let Some(s) = d.series.as_deref() {
            by.entry(s).or_default().push(d);
        }
    }
    let mut out: Vec<Run> = by
        .into_iter()
        .map(|(name, docs)| {
            let mut months: Vec<i32> = docs.iter().filter(|d| d.dated != Dated::Added).filter_map(|d| d.month.map(|m| d.year * 12 + m as i32)).collect();
            months.sort_unstable();
            let per_month = months.len() as f32 / months.iter().collect::<std::collections::BTreeSet<_>>().len().max(1) as f32;
            months.dedup();
            let mut gaps: Vec<i32> = months.windows(2).map(|w| w[1] - w[0]).collect();
            gaps.sort_unstable();
            let rhythm = match (months.len() >= 4, gaps.get(gaps.len() / 2)) {
                (true, Some(1)) if per_month >= 1.8 => Some("every two weeks"),
                (true, Some(1)) => Some("monthly"),
                (true, Some(2..=3)) => Some("every quarter"),
                (true, Some(11..=13)) => Some("yearly"),
                _ => None,
            };
            Run { name: name.to_string(), count: docs.len(), from: docs.iter().map(|d| d.year).min().unwrap_or(0), to: docs.iter().map(|d| d.year).max().unwrap_or(0), rhythm }
        })
        .collect();
    out.sort_by_key(|r| (std::cmp::Reverse(r.count), r.name.clone()));
    out
}

pub fn names_in(catalog: &Catalog, skip: &[String]) -> Vec<(String, usize, i32, i32)> {
    let common: std::collections::BTreeSet<String> = TAGS.iter().flat_map(|(_, p)| p.iter()).flat_map(|p| p.split(' ')).map(str::to_string).chain(RULES.iter().flat_map(|(_, w)| w.iter()).map(|w| w.to_string())).chain(["documents", "downloads", "desktop", "finance", "business", "personal", "files", "file", "invoices", "bills", "statements", "receipts", "document", "form", "letter", "details", "report", "notes", "data", "export", "exports", "screenshot", "image", "untitled", "payment", "private", "limited", "india", "original", "customer", "year", "assessment", "digital", "team", "daily"].iter().map(|w| w.to_string())).collect();
    let mut by: BTreeMap<String, (usize, i32, i32)> = BTreeMap::new();
    for d in catalog.docs.iter().filter(|d| !d.private) {
        let mut words = pattern(&d.title);
        for folder in &d.trail {
            for w in pattern(folder) {
                if !words.contains(&w) {
                    words.push(w);
                }
            }
        }
        for w in words.into_iter().filter(|w| w.chars().count() >= 4 && !common.contains(w) && !skip.contains(w)) {
            let e = by.entry(w).or_insert((0, d.year, d.year));
            *e = (e.0 + 1, e.1.min(d.year), e.2.max(d.year));
        }
    }
    let mut out: Vec<(String, usize, i32, i32)> = by.into_iter().filter(|(_, v)| v.0 >= 6).map(|(w, v)| (titled(&[w]), v.0, v.1, v.2)).collect();
    out.sort_by_key(|(w, n, _, _)| (std::cmp::Reverse(*n), w.clone()));
    out.truncate(28);
    out
}
