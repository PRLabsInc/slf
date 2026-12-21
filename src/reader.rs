use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::catalog::Doc;
use crate::chat::Turn;
use crate::writing::clip;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub what: String,
    pub lines: Vec<String>,
    pub print: String,
    pub at: u64,
}

pub type Cards = BTreeMap<String, Card>;

const TEXT: usize = 3200;
const ROUTINE_TEXT: usize = 1800;
const LINES: usize = 7;
const ROUTINE_LINES: usize = 4;
const MAX_TOKENS: u32 = 280;
const ROUTINE_MAX_TOKENS: u32 = 160;
const HIDE: [&str; 14] = ["pan ", "pan:", "aadhaar", "aadhar", "mobile", "phone", "account number", "customer id", "email", "e-mail", "inferred", "blank", "passport number", "password"];
const ROUTINE_WORDS: [&str; 12] = ["invoice", "receipt", "challan", "gst", "tds", "statement", "timesheet", "payslip", "bill", "expense", "firc", "26q"];
static SAVE_LOCK: Mutex<()> = Mutex::new(());
static CARD_CACHE: Mutex<Option<(std::path::PathBuf, std::time::SystemTime, u64, Cards)>> = Mutex::new(None);

pub fn is_routine(doc: &Doc) -> bool {
    if doc.area == "money" {
        return true;
    }
    if doc.area != "other" {
        return false;
    }
    let low = doc.title.to_lowercase();
    ROUTINE_WORDS.iter().any(|w| low.contains(w))
}

pub fn priority(doc: &Doc) -> (u8, u8, std::cmp::Reverse<(i32, Option<u32>, Option<u32>)>) {
    let (tier, sub) = match doc.area.as_str() {
        "identity" => (0, 0),
        "insurance" => (0, 1),
        "contracts" => (0, 2),
        "company" => (0, 3),
        "health" => (0, 4),
        "family" => (0, 5),
        "home" => (0, 6),
        "money" => (2, 0),
        _ if is_routine(doc) => (2, 1),
        _ => (1, 0),
    };
    (tier, sub, std::cmp::Reverse((doc.year, doc.month, doc.day)))
}

pub fn concurrency(memory_gb: f32) -> usize {
    crate::setup::share(if memory_gb >= 32.0 {
        6
    } else if memory_gb >= 15.0 {
        4
    } else {
        2
    })
}

pub fn effective_concurrency(mac: &crate::setup::Mac) -> usize {
    if mac.low_power {
        0
    } else if mac.on_battery {
        concurrency(mac.memory_gb).min(2)
    } else {
        concurrency(mac.memory_gb)
    }
}

pub fn path(data: &Path) -> std::path::PathBuf {
    data.join("profile").join("cards.json")
}

pub fn load(data: &Path) -> Cards {
    let p = path(data);
    let stamp = std::fs::metadata(&p).ok().and_then(|m| m.modified().ok().map(|t| (t, m.len())));
    if let Some((mtime, len)) = stamp
        && let Ok(g) = CARD_CACHE.lock()
        && let Some((cached_path, cached_mtime, cached_len, cached_cards)) = g.as_ref()
        && *cached_path == p
        && *cached_mtime == mtime
        && *cached_len == len
    {
        return cached_cards.clone();
    }
    let mut cards: Cards = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    for card in cards.values_mut() {
        for line in card.lines.iter_mut().chain(std::iter::once(&mut card.what)) {
            if line.contains("(`)") {
                *line = line.replace(" (`)", "").replace("(`)", "");
            }
        }
    }
    if let Some((mtime, len)) = stamp
        && let Ok(mut g) = CARD_CACHE.lock()
    {
        *g = Some((p, mtime, len, cards.clone()));
    }
    cards
}

pub fn save(data: &Path, cards: &Cards) -> Result<()> {
    let _guard = SAVE_LOCK.lock().ok();
    write_cards(data, cards)
}

pub fn merge_and_save(data: &Path, updates: &Cards) -> Result<Cards> {
    let _guard = SAVE_LOCK.lock().ok();
    let mut merged = load(data);
    for (file, card) in updates {
        merged.insert(file.clone(), card.clone());
    }
    write_cards(data, &merged)?;
    crate::fts::upsert_cards(data, updates).ok();
    Ok(merged)
}

pub fn prune(data: &Path) -> Result<Cards> {
    let _guard = SAVE_LOCK.lock().ok();
    let keep: std::collections::BTreeSet<String> = crate::writing::note_paths(data).into_iter().filter(|f| !crate::writing::closed(f)).collect();
    let mut cards = load(data);
    let before = cards.len();
    cards.retain(|file, card| keep.contains(file) || (card.what.is_empty() && card.lines.is_empty() && crate::writing::closed(file)));
    if cards.len() != before {
        write_cards(data, &cards)?;
    }
    crate::fts::prune(data, &keep)?;
    Ok(cards)
}

fn write_cards(data: &Path, cards: &Cards) -> Result<()> {
    let p = path(data);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = p.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(cards)?)?;
    std::fs::rename(&tmp, &p)?;
    if let Ok(m) = std::fs::metadata(&p)
        && let Ok(mtime) = m.modified()
        && let Ok(mut g) = CARD_CACHE.lock()
    {
        *g = Some((p, mtime, m.len(), cards.clone()));
    }
    Ok(())
}

pub fn masked(text: &str) -> String {
    let text = &text.split(' ').map(|w| {
        let core = w.trim_matches(|c: char| !c.is_alphanumeric());
        let digits = core.chars().filter(|c| c.is_ascii_digit()).count();
        if core.chars().count() >= 9 && digits >= 4 && core.chars().any(|c| c.is_alphabetic()) && core.chars().all(|c| c.is_alphanumeric()) { w.replace(core, "(number on file)") } else { w.to_string() }
    }).collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        let digits = run.chars().filter(|c| c.is_ascii_digit()).count();
        if digits >= 9 {
            let tail: String = run.chars().filter(|c| c.is_ascii_digit()).skip(digits - 4).collect();
            out.push_str("number ending ");
            out.push_str(&tail);
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in text.chars() {
        if c.is_ascii_digit() {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

pub fn read(doc: &Doc, text: &str, now: u64, ask: &dyn Fn(Vec<Turn>, u32) -> Result<String>) -> Result<Card> {
    let print = crate::writing::fingerprint(text);
    let routine = is_routine(doc);
    let body = clip(text.trim(), if routine { ROUTINE_TEXT } else { TEXT });
    if doc.private || body.chars().filter(|c| c.is_alphanumeric()).count() < 40 {
        return Ok(Card { print, at: now, ..Default::default() });
    }
    let folder = std::iter::once(doc.top.as_str()).chain(doc.trail.iter().map(String::as_str)).collect::<Vec<_>>().join(" / ");
    let system = "Read one personal document and note key facts concisely. First write one line starting with \"What: \" naming the document type and who it is between or about, using the file name and folder as hints. Then write short factual bullets starting with \"- \": who, what, amount, date, place. Copy names, amounts, dates and places exactly as written. Keep each bullet under 14 words. Never guess, never add outside knowledge, never say what is missing, never list blank fields, and never copy ID, account, card, policy or phone numbers. If the text is unreadable, write only the What line.";
    let max_lines = if routine { ROUTINE_LINES } else { LINES };
    let max_tokens = if routine { ROUTINE_MAX_TOKENS } else { MAX_TOKENS };
    let user = format!("File name: {}\nFolder: {folder}\n\n{body}", doc.title);
    let answer = ask(vec![Turn::new("system", system), Turn::new("user", &user)], max_tokens)?;
    let source = format!("{} {folder} {text}", doc.title);
    let mut card = Card { print, at: now, ..Default::default() };
    for line in answer.lines().map(str::trim) {
        if let Some(what) = line.strip_prefix("What:") {
            if card.what.is_empty() {
                card.what = masked(&clip(what.trim().trim_end_matches('.'), 140));
            }
        } else if line.starts_with(['-', '*', '•']) {
            let fact = line.trim_start_matches(['-', '*', '•']).trim().replace("**", "");
            let low = format!("{} ", fact.to_lowercase());
            if fact.chars().count() > 8 && card.lines.len() < max_lines && !(HIDE.iter().any(|h| low.contains(h)) && (fact.chars().any(|c| c.is_ascii_digit()) || fact.contains('@') || low.contains("inferred") || low.contains("blank"))) && crate::profile::grounded(&fact, &source) {
                let fact = masked(&fact);
                if !card.lines.contains(&fact) {
                    card.lines.push(fact);
                }
            }
        }
    }
    Ok(card)
}

pub fn with_facts(context: &str, cards: &Cards, files: &[(String, String)]) -> String {
    let mut facts = String::new();
    let mut seen = std::collections::BTreeSet::new();
    for (file, title) in files {
        if seen.len() >= 8 || !seen.insert(file.clone()) {
            continue;
        }
        if let Some(card) = cards.get(file).filter(|c| !c.lines.is_empty()) {
            facts.push_str(&format!("\nFacts already checked in {title}: {}\n", card.what));
            for line in card.lines.iter().take(5) {
                facts.push_str(&format!("- {line}\n"));
            }
        }
    }
    if facts.is_empty() {
        return context.to_string();
    }
    match context.split_once('\n') {
        Some((head, rest)) => format!("{head} Trust the checked facts first, and treat each document separately: never join a date from one document to a name from another.\n{facts}{rest}"),
        None => format!("{context}\n{facts}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Dated;

    fn doc(title: &str, area: &str, year: i32, dated: Dated) -> Doc {
        Doc {
            file: format!("/tmp/{title}.pdf"),
            title: title.into(),
            top: "Documents".into(),
            trail: Vec::new(),
            year,
            month: Some(6),
            day: Some(15),
            period: None,
            dated,
            area: area.into(),
            party: None,
            what: None,
            pieces: 1,
            private: false,
            series: None,
        }
    }

    #[test]
    fn prioritizes_identity_insurance_and_contracts_ahead_of_routine_money() {
        let passport = doc("Passport", "identity", 2018, Dated::Added);
        let policy = doc("Car Insurance", "insurance", 2024, Dated::Name);
        let contract = doc("MSA Agreement", "contracts", 2023, Dated::Name);
        let note = doc("Trip Plan", "travel", 2025, Dated::Name);
        let invoice = doc("2026-03-01 Invoice", "money", 2026, Dated::Name);
        let mut list = vec![&invoice, &note, &contract, &policy, &passport];
        list.sort_by_key(|d| priority(d));
        let titles: Vec<&str> = list.iter().map(|d| d.title.as_str()).collect();
        assert_eq!(titles, vec!["Passport", "Car Insurance", "MSA Agreement", "Trip Plan", "2026-03-01 Invoice"]);
    }

    #[test]
    fn routine_docs_use_smaller_budgets_and_concurrency_scales_with_ram() {
        assert_eq!(concurrency(8.0), 2);
        assert_eq!(concurrency(16.0), 4);
        assert_eq!(concurrency(64.0), 6);

        let inv = doc("March Invoice", "money", 2026, Dated::Name);
        let pass = doc("Passport", "identity", 2020, Dated::Added);
        assert!(is_routine(&inv));
        assert!(!is_routine(&pass));

        let body = "Acme Corp issued invoice dated 12 March 2026 for USD 4500 to Maya Lin in Lisbon for consulting work.";
        let seen_max = std::cell::Cell::new(0u32);
        let card = read(&inv, body, 100, &|_, max| {
            seen_max.set(max);
            Ok("What: Invoice from Acme Corp\n- Issued by Acme Corp\n- Dated 12 March 2026\n- Amount USD 4500\n- Billed to Maya Lin\n- Location Lisbon".into())
        })
        .unwrap();
        assert_eq!(seen_max.get(), ROUTINE_MAX_TOKENS);
        assert_eq!(card.lines.len(), ROUTINE_LINES);

        let _ = read(&pass, body, 100, &|_, max| {
            seen_max.set(max);
            Ok("What: Passport of Maya Lin".into())
        })
        .unwrap();
        assert_eq!(seen_max.get(), MAX_TOKENS);
    }

    #[test]
    fn merge_and_save_preserves_existing_cards() {
        let dir = std::env::temp_dir().join(format!("slf-reader-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut first = Cards::new();
        first.insert("a.pdf".into(), Card { what: "Passport".into(), lines: vec!["Valid to 2030".into()], print: "p1".into(), at: 1 });
        save(&dir, &first).unwrap();

        let mut second = Cards::new();
        second.insert("b.pdf".into(), Card { what: "Insurance".into(), lines: vec!["Car policy".into()], print: "p2".into(), at: 2 });
        let merged = merge_and_save(&dir, &second).unwrap();
        assert!(merged.contains_key("a.pdf") && merged.contains_key("b.pdf"));
        let reloaded = load(&dir);
        assert_eq!(reloaded, merged);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
