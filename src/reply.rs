use std::collections::{BTreeMap, BTreeSet};

use crate::chat::Turn;
use crate::writing::{Piece, clip};

const EXAMPLES: usize = 12;
const FACTS: usize = 4;
const STYLE: usize = 16;

pub const SYSTEM: &str = "You write my text messages for me. Below are real messages people sent me and exactly what I texted back. Reply to the last one the way I would: same length, same casing and punctuation, same mix of languages, same bluntness. Use only what the conversation and my notes in square brackets give you. Never invent plans, facts, names, places or numbers. If a note says what I want to say, say exactly that in my voice and add nothing. Output only the message text, nothing else.";

fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric()).map(|w| w.to_lowercase()).filter(|w| w.chars().count() >= 4 && w.chars().any(|c| c.is_alphabetic())).collect()
}

pub fn examples<'a>(pieces: &'a [Piece], to: Option<&str>) -> Vec<&'a Piece> {
    let mut with: Vec<&Piece> = pieces.iter().filter(|p| p.context.as_deref().is_some_and(|c| !c.trim().is_empty()) && !p.text.trim().is_empty()).collect();
    with.sort_by_key(|p| p.when.unwrap_or(0));
    let same: Vec<&Piece> = with.iter().copied().filter(|p| to.is_some() && p.to.as_deref() == to).collect();
    let mut picked: Vec<&Piece> = same.into_iter().rev().take(EXAMPLES).collect();
    if picked.len() < EXAMPLES {
        let more: Vec<&Piece> = with.iter().copied().rev().filter(|p| !(to.is_some() && p.to.as_deref() == to)).take(EXAMPLES - picked.len()).collect();
        picked.extend(more);
    }
    picked.sort_by_key(|p| p.when.unwrap_or(0));
    picked
}

pub fn facts(pieces: &[Piece], incoming: &str) -> Vec<String> {
    let asked = words(incoming);
    if !incoming.contains('?') || asked.is_empty() || pieces.is_empty() {
        return Vec::new();
    }
    let mut seen: BTreeMap<&String, usize> = BTreeMap::new();
    let bags: Vec<BTreeSet<String>> = pieces.iter().map(|p| words(&p.text)).collect();
    for bag in &bags {
        for w in asked.iter().filter(|w| bag.contains(*w)) {
            *seen.entry(w).or_insert(0) += 1;
        }
    }
    let ceiling = (pieces.len() / 40).max(3);
    let rare: BTreeSet<&String> = seen.iter().filter(|(_, n)| **n <= ceiling).map(|(w, _)| *w).collect();
    if rare.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(usize, u64, &Piece)> = pieces.iter().zip(&bags).map(|(p, bag)| (rare.iter().filter(|w| bag.contains(**w)).count(), p.when.unwrap_or(0), p)).filter(|(n, _, _)| *n > 0).collect();
    hits.sort_by_key(|(n, when, _)| std::cmp::Reverse((*n, *when)));
    hits.into_iter().take(FACTS).map(|(_, when, p)| format!("{}: {}", if when > 0 { crate::apple::local_moment(when) } else { "Earlier".into() }, clip(&p.text.replace('\n', " / "), 320))).collect()
}

const REQUESTS: [&str; 9] = ["could you", "can you", "would you", "send me", "let me know", "are you", "do you", "did you", "have you"];

pub fn needs_you(incoming: &str, facts: &[String]) -> bool {
    let low = incoming.to_lowercase();
    facts.is_empty() && (low.contains('?') || REQUESTS.iter().any(|r| low.contains(r)))
}

pub fn turns(pieces: &[Piece], to: Option<&str>, who: &str, incoming: &str, gist: Option<&str>) -> Vec<Turn> {
    let mut out = vec![Turn::new("system", SYSTEM)];
    for e in examples(pieces, to) {
        out.push(Turn::new("user", &format!("{}: {}", e.to.as_deref().unwrap_or("Someone"), e.context.as_deref().unwrap_or("").trim())));
        out.push(Turn::new("assistant", e.text.trim()));
    }
    let mut last = format!("{who}: {}", incoming.trim());
    match gist.map(str::trim).filter(|g| !g.is_empty()) {
        Some(g) => last.push_str(&format!("\n\n[What I want to say: {g}]")),
        None => {
            let found = facts(pieces, incoming);
            if !found.is_empty() {
                last.push_str("\n\n[Things I wrote before, with when I wrote them. Use one only if it answers the question, in my own words, never word for word:");
                for f in found {
                    last.push_str(&format!("\n- {f}"));
                }
                last.push(']');
            }
        }
    }
    out.push(Turn::new("user", &last));
    out
}

pub fn style_block(pieces: &[Piece]) -> Option<String> {
    let mut mine: Vec<&Piece> = pieces.iter().filter(|p| !p.text.trim().is_empty() && p.text.chars().count() <= 400).collect();
    if mine.is_empty() {
        return None;
    }
    mine.sort_by_key(|p| p.when.unwrap_or(0));
    let mut block = String::from("These are real messages I wrote. Match how they sound: length, casing, punctuation, word choice. Never copy their content and never invent facts.");
    for p in mine.into_iter().rev().take(STYLE) {
        block.push_str(&format!("\n- {}", p.text.trim().replace('\n', " / ")));
    }
    Some(block)
}
