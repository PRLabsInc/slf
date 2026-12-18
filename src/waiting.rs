use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::writing::{Kind, clip};

pub const WINDOW_DAYS: u64 = 14;
pub const MAX_PEOPLE: usize = 8;
pub const DRAFT_FIRST: usize = 5;
pub const ACKS: [&str; 24] = [
    "ok", "okay", "k", "kk", "thanks", "thank you", "thx", "ty", "cool", "great", "nice", "sure", "yes", "no", "yep", "nope", "lol", "haha", "got it", "sounds good", "perfect", "noted", "👍", "❤️",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incoming {
    pub source: Kind,
    pub contact: String,
    pub name: Option<String>,
    pub sender_hint: String,
    pub text: String,
    pub when: u64,
    pub people: usize,
    pub newsletter: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    Old,
    NoReply,
    Newsletter,
    Ack,
    BigGroup,
}

pub fn is_noreply(hint: &str) -> bool {
    let h = hint.to_lowercase();
    ["noreply", "no-reply", "no_reply", "donotreply", "do-not-reply", "mailer-daemon", "notifications@", "notification@"].iter().any(|n| h.contains(n))
}

pub const QUESTION_MARKS: [char; 5] = ['?', ';', '\u{37e}', '\u{ff1f}', '\u{61f}'];

pub fn is_question(text: &str) -> bool {
    text.trim().ends_with(QUESTION_MARKS)
}

pub fn is_ack(text: &str) -> bool {
    if is_question(text) {
        return false;
    }
    let t: String = text.trim().trim_end_matches(['.', '!']).trim().to_lowercase();
    t.is_empty() || ACKS.contains(&t.as_str())
}

pub fn is_short_code(handle: &str) -> bool {
    let h = handle.trim();
    !h.is_empty() && !h.contains('@') && h.chars().all(|c| c.is_ascii_digit()) && h.len() <= 6
}

pub fn answered(items: &[Incoming], sent: &[(String, u64)]) -> Vec<Incoming> {
    let mut last: BTreeMap<&str, u64> = BTreeMap::new();
    for (c, w) in sent {
        let e = last.entry(c.as_str()).or_insert(0);
        *e = (*e).max(*w);
    }
    items.iter().filter(|i| last.get(i.contact.as_str()).is_none_or(|w| *w < i.when)).cloned().collect()
}

pub fn waiting(items: &[Incoming], sent: &[(String, u64)], now: u64) -> Vec<Incoming> {
    let counts = sent_counts(sent.iter().map(|(c, _)| c.as_str()));
    rank(&answered(items, sent), &counts, now)
}

pub fn skip(i: &Incoming, now: u64) -> Option<Skip> {
    if i.when + WINDOW_DAYS * 86_400 < now || i.when > now + 86_400 {
        return Some(Skip::Old);
    }
    if is_noreply(&i.sender_hint) {
        return Some(Skip::NoReply);
    }
    if i.newsletter {
        return Some(Skip::Newsletter);
    }
    if i.people > MAX_PEOPLE {
        return Some(Skip::BigGroup);
    }
    if is_ack(&i.text) {
        return Some(Skip::Ack);
    }
    None
}

pub fn sent_counts<'a>(contacts: impl IntoIterator<Item = &'a str>) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for c in contacts {
        *out.entry(c.to_string()).or_insert(0) += 1;
    }
    out
}

pub fn rank(items: &[Incoming], counts: &BTreeMap<String, usize>, now: u64) -> Vec<Incoming> {
    let mut latest: BTreeMap<String, &Incoming> = BTreeMap::new();
    for i in items.iter().filter(|i| skip(i, now).is_none() && counts.get(&i.contact).is_some_and(|n| *n > 0)) {
        let key = format!("{:?}:{}", i.source, i.contact);
        if latest.get(&key).is_none_or(|old| i.when > old.when) {
            latest.insert(key, i);
        }
    }
    let mut out: Vec<Incoming> = latest.into_values().cloned().collect();
    out.sort_by(|a, b| {
        let ca = counts.get(&a.contact).copied().unwrap_or(0);
        let cb = counts.get(&b.contact).copied().unwrap_or(0);
        cb.cmp(&ca).then(b.when.cmp(&a.when)).then(a.contact.cmp(&b.contact))
    });
    out
}

pub fn who(i: &Incoming) -> String {
    i.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| if i.people > 1 { "A group chat".into() } else { format!("Someone on {}", i.source.label()) })
}

pub fn summary(text: &str) -> String {
    let first = crate::search::sentences(text).into_iter().next().unwrap_or(text);
    clip(first, 90)
}

pub fn headline(n: usize) -> String {
    match n {
        0 => "Nobody is waiting on you".into(),
        1 => "1 person is waiting on you".into(),
        n => format!("{} people are waiting on you", crate::writing::count(n as u64)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 2_000_000_000;

    fn msg(contact: &str, text: &str, days_ago: u64) -> Incoming {
        Incoming { source: Kind::Messages, contact: contact.into(), name: None, sender_hint: String::new(), text: text.into(), when: NOW - days_ago * 86_400, people: 1, newsletter: false }
    }

    #[test]
    fn the_filter_skips_old_noreply_newsletters_acks_and_big_groups() {
        assert_eq!(skip(&msg("a", "Can you call me tomorrow?", 2), NOW), None);
        assert_eq!(skip(&msg("a", "Can you call me tomorrow?", 15), NOW), Some(Skip::Old));
        assert_eq!(skip(&Incoming { sender_hint: "no-reply@shop.example".into(), ..msg("a", "Your order shipped today", 1) }, NOW), Some(Skip::NoReply));
        assert_eq!(skip(&Incoming { newsletter: true, ..msg("a", "This week in gardening", 1) }, NOW), Some(Skip::Newsletter));
        assert_eq!(skip(&msg("a", "Thanks!", 1), NOW), Some(Skip::Ack));
        assert_eq!(skip(&msg("a", "ok", 1), NOW), Some(Skip::Ack));
        assert_eq!(skip(&msg("a", "👍", 1), NOW), Some(Skip::Ack));
        assert_eq!(skip(&msg("a", "Tomorrow?", 1), NOW), None);
        assert_eq!(skip(&Incoming { people: 9, ..msg("g", "Who is bringing snacks?", 1) }, NOW), Some(Skip::BigGroup));
        assert_eq!(skip(&Incoming { people: 8, ..msg("g", "Who is bringing snacks?", 1) }, NOW), None);
        assert!(is_noreply("Notifications@service.example") && !is_noreply("sam@example.com"));
    }

    #[test]
    fn people_i_write_to_most_come_first_with_their_latest_message() {
        let items = vec![
            msg("rare", "Are you free for lunch on Friday?", 1),
            msg("close", "Did you see the photos I sent?", 3),
            msg("close", "Can you pick up the kids at four?", 1),
            msg("close", "thanks", 0),
            msg("middle", "What time is the game?", 5),
            msg("spam", "ok", 1),
        ];
        let counts = sent_counts(["close", "close", "close", "middle", "middle", "rare"]);
        let ranked = rank(&items, &counts, NOW);
        let order: Vec<(&str, &str)> = ranked.iter().map(|i| (i.contact.as_str(), i.text.as_str())).collect();
        assert_eq!(order, vec![("close", "Can you pick up the kids at four?"), ("middle", "What time is the game?"), ("rare", "Are you free for lunch on Friday?")]);
        assert_eq!(headline(ranked.len()), "3 people are waiting on you");
        assert_eq!(headline(1), "1 person is waiting on you");
        assert_eq!(who(&ranked[0]), "Someone on Messages");
        assert_eq!(who(&Incoming { name: Some("Book club".into()), ..ranked[0].clone() }), "Book club");
    }

    #[test]
    fn ties_break_by_time_then_contact() {
        let items = vec![msg("b", "Is the room booked?", 2), msg("a", "Is the car fixed?", 2), msg("c", "Did the parcel come?", 1)];
        assert!(rank(&items, &BTreeMap::new(), NOW).is_empty());
        let ranked = rank(&items, &sent_counts(["a", "b", "c"]), NOW);
        assert_eq!(ranked.iter().map(|i| i.contact.as_str()).collect::<Vec<_>>(), vec!["c", "a", "b"]);
        assert_eq!(summary("Can you call me? It's about the lease."), "Can you call me?");
    }
}

fn short_ask(question: &str) -> Option<String> {
    let q = question.to_lowercase().replace("last name", " ").replace("previous message", " ").replace("last message you", " ").replace("your last", " ");
    (q.split_whitespace().count() <= 14 && question.matches(['.', '!']).count() <= 1).then_some(q)
}

pub fn asks_what_i_sent_last(question: &str) -> bool {
    let Some(q) = short_ask(question) else { return false };
    let q = format!(" {q} ");
    let recent = ["last", "latest", "most recent", "newest"].iter().any(|w| q.contains(w));
    let mine = [" i ", " my ", " me "].iter().any(|w| q.contains(w));
    let sent = ["send", "sent", "wrote", "write", "text", "messag", "mail", "repl"].iter().any(|w| q.contains(w));
    recent && mine && sent && !q.contains("to me") && !q.contains("wrote me") && !q.contains("wrote to me")
}

pub fn asks_who_wrote_last(question: &str) -> bool {
    let Some(q) = short_ask(question) else { return false };
    let recent = ["last", "latest", "recent", "today", "just now", "newest"].iter().any(|w| q.contains(w));
    let contact = ["messag", "text", "mail", "wrote", "write", "sent", "contact", "reach", "call", "hear from", "heard from"].iter().any(|w| q.contains(w));
    (q.starts_with("who") || q.contains("who ")) && recent && contact
}

pub fn latest(items: &[Incoming], k: usize) -> Vec<Incoming> {
    let mut all: Vec<Incoming> = items.iter().filter(|i| !i.newsletter && !is_noreply(&i.sender_hint)).cloned().collect();
    all.sort_by_key(|i| std::cmp::Reverse(i.when));
    all.truncate(k);
    all
}
