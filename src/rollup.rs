use std::collections::BTreeMap;

use crate::catalog::{Catalog, Doc};
use crate::reader::Cards;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    pub summary: String,
    pub file: String,
    pub docs: usize,
    pub year: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub id: &'static str,
    pub title: &'static str,
    pub question: &'static str,
    pub items: Vec<Item>,
}

const VEHICLE_WORDS: [&str; 21] = [
    "car", "cars", "vehicle", "vehicles", "jeep", "skoda", "rto", "motor",
    "honda", "maruti", "hyundai", "toyota", "tata", "mahindra", "kia", "bmw",
    "mercedes", "audi", "volvo", "tesla", "scooter",
];
const POLICY_WORDS: [&str; 5] = ["insurance", "mediclaim", "policy", "policies", "lic"];
const ID_WORDS: [&str; 9] = ["passport", "passports", "visa", "license", "licence", "aadhaar", "aadhar", "pan", "voter"];
const HOME_WORDS: [&str; 7] = ["lease", "rent", "possession", "deed", "property", "apartment", "flat"];

fn has_word(hay: &str, words: &[&str]) -> bool {
    hay.split(|c: char| !c.is_alphanumeric()).any(|tok| !tok.is_empty() && words.contains(&tok))
}

fn norm_key(doc: &Doc) -> String {
    if let Some(series) = &doc.series {
        return series.to_lowercase();
    }
    let words: Vec<String> = doc
        .title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !(w.len() == 4 && w.chars().all(|c| c.is_ascii_digit())) && !matches!(*w, "copy" | "final" | "signed" | "scan" | "pdf" | "new" | "old" | "renew" | "renewal" | "policy" | "certificate"))
        .take(4)
        .map(str::to_string)
        .collect();
    if words.is_empty() {
        doc.title.to_lowercase()
    } else {
        words.join(" ")
    }
}

fn collect(docs: &[Doc], cards: &Cards, predicate: impl Fn(&Doc, &str) -> bool) -> Vec<Item> {
    let mut by_key: BTreeMap<String, Item> = BTreeMap::new();
    for d in docs {
        if d.private {
            continue;
        }
        let card = cards.get(&d.file);
        let what = card.map(|c| c.what.as_str()).unwrap_or_default();
        let hay = format!("{} {} {}", d.title.to_lowercase(), d.trail.join(" ").to_lowercase(), what.to_lowercase());
        if !predicate(d, &hay) {
            continue;
        }
        let key = norm_key(d);
        let summary = if !what.is_empty() {
            what.to_string()
        } else if let Some(line) = card.and_then(|c| c.lines.first()) {
            line.clone()
        } else {
            d.title.clone()
        };
        let label = d.series.clone().unwrap_or_else(|| d.title.clone());
        match by_key.get_mut(&key) {
            Some(existing) => {
                existing.docs += 1;
                if d.year > existing.year || (d.year == existing.year && !what.is_empty() && existing.summary == existing.label) {
                    existing.year = d.year;
                    existing.file = d.file.clone();
                    if !what.is_empty() {
                        existing.summary = summary;
                    }
                }
            }
            None => {
                by_key.insert(key, Item { label, summary, file: d.file.clone(), docs: 1, year: d.year });
            }
        }
    }
    let mut out: Vec<Item> = by_key.into_values().collect();
    out.sort_by(|a, b| b.year.cmp(&a.year).then(b.docs.cmp(&a.docs)).then(a.label.cmp(&b.label)));
    out
}

pub fn build(catalog: &Catalog, cards: &Cards) -> Vec<Group> {
    let defs: [(&'static str, &'static str, &'static str, Vec<Item>); 5] = [
        ("vehicles", "Vehicles", "How many cars or vehicles do I have?", collect(&catalog.docs, cards, |d, hay| (d.area == "insurance" || d.area == "other") && has_word(hay, &VEHICLE_WORDS))),
        ("policies", "Insurance", "What insurance policies do I have?", collect(&catalog.docs, cards, |d, hay| d.area == "insurance" || has_word(hay, &POLICY_WORDS))),
        ("companies", "Companies", "Which companies do I have documents for?", collect(&catalog.docs, cards, |d, _| d.area == "company")),
        ("ids", "IDs & passports", "What passports and IDs do I have on file?", collect(&catalog.docs, cards, |d, hay| d.area == "identity" && has_word(hay, &ID_WORDS))),
        ("properties", "Home & lease", "What home or property documents do I have?", collect(&catalog.docs, cards, |d, hay| d.area == "home" && has_word(hay, &HOME_WORDS))),
    ];
    defs.into_iter().filter(|(_, _, _, items)| !items.is_empty()).map(|(id, title, question, items)| Group { id, title, question, items }).collect()
}

pub fn for_question(groups: &[Group], question: &str) -> Option<String> {
    let q = question.to_lowercase();
    let wanted = if has_word(&q, &["car", "cars", "vehicle", "vehicles", "jeep", "skoda", "bike", "scooter"]) {
        "vehicles"
    } else if has_word(&q, &["insurance", "policy", "policies", "mediclaim", "cover"]) {
        "policies"
    } else if has_word(&q, &["company", "companies", "entity", "entities", "business", "startup", "incorporated"]) {
        "companies"
    } else if has_word(&q, &["passport", "passports", "visa", "license", "licence", "id", "ids", "pan", "aadhaar"]) {
        "ids"
    } else if has_word(&q, &["property", "properties", "house", "home", "apartment", "flat", "lease", "rent"]) {
        "properties"
    } else {
        return None;
    };
    let group = groups.iter().find(|g| g.id == wanted)?;
    if group.items.is_empty() {
        return None;
    }
    let mut out = format!("Rolled-up summary of {} ({} distinct):\n", group.title.to_lowercase(), group.items.len());
    for item in group.items.iter().take(10) {
        let count = if item.docs > 1 { format!(" ({} docs)", item.docs) } else { String::new() };
        out.push_str(&format!("- {}: {}{count}\n", item.label, item.summary));
    }
    Some(out)
}

fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(m);
    let d = u64::from(d);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

pub fn days_between(from: (i32, u32, u32), to: (i32, u32, u32)) -> i64 {
    days_from_civil(to.0, to.1, to.2) - days_from_civil(from.0, from.1, from.2)
}

pub fn due_label(days: i64) -> String {
    if days <= 0 {
        "Today".into()
    } else if days == 1 {
        "Tomorrow".into()
    } else if days < 14 {
        format!("In {days} days")
    } else if days < 60 {
        format!("In {} weeks", (days + 3) / 7)
    } else if days < 365 {
        format!("In {} months", (days + 15) / 30)
    } else {
        let yrs = days / 365;
        if yrs == 1 { "In 1 year".into() } else { format!("In {yrs} years") }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Dated;
    use crate::reader::Card;

    fn doc(file: &str, title: &str, area: &str, year: i32, series: Option<&str>) -> Doc {
        Doc {
            file: file.into(),
            title: title.into(),
            top: "Documents".into(),
            trail: Vec::new(),
            year,
            month: Some(6),
            day: Some(1),
            period: None,
            dated: Dated::Name,
            area: area.into(),
            party: None,
            what: None,
            pieces: 1,
            private: false,
            series: series.map(str::to_string),
        }
    }

    #[test]
    fn rolls_up_vehicles_and_answers_car_questions() {
        let catalog = Catalog {
            docs: vec![
                doc("/a/jeep-2024.pdf", "2024 Jeep Compass Insurance", "insurance", 2024, Some("Jeep Compass")),
                doc("/a/jeep-2025.pdf", "2025 Jeep Compass Insurance", "insurance", 2025, Some("Jeep Compass")),
                doc("/a/honda-2025.pdf", "2025 Honda City Policy", "insurance", 2025, Some("Honda City")),
            ],
            ..Default::default()
        };
        let mut cards = Cards::new();
        cards.insert("/a/jeep-2025.pdf".into(), Card { what: "Motor insurance for Jeep Compass".into(), lines: vec![], print: "1".into(), at: 1 });
        cards.insert("/a/honda-2025.pdf".into(), Card { what: "Motor insurance for Honda City".into(), lines: vec![], print: "2".into(), at: 2 });

        let groups = build(&catalog, &cards);
        let vehicles = groups.iter().find(|g| g.id == "vehicles").unwrap();
        assert_eq!(vehicles.items.len(), 2);
        assert_eq!(vehicles.items.iter().find(|i| i.label == "Jeep Compass").unwrap().docs, 2);

        let block = for_question(&groups, "How many cars do I have?").unwrap();
        assert!(block.contains("2 distinct"));
        assert!(block.contains("Jeep Compass"));
        assert!(block.contains("Honda City"));
    }

    #[test]
    fn computes_calendar_days_and_due_labels() {
        assert_eq!(days_between((2026, 12, 4), (2026, 12, 5)), 1);
        assert_eq!(days_between((2026, 12, 4), (2027, 1, 3)), 30);
        assert_eq!(due_label(1), "Tomorrow");
        assert_eq!(due_label(10), "In 10 days");
        assert_eq!(due_label(28), "In 4 weeks");
        assert_eq!(due_label(90), "In 3 months");
    }
}
