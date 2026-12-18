use std::collections::HashMap;

use unicode_segmentation::UnicodeSegmentation;

pub struct Sample<'a> {
    pub text: &'a str,
    pub when: Option<u64>,
    pub to_person: bool,
    pub mail: bool,
    pub english: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Insights {
    pub count: usize,
    pub to_people: usize,
    pub dated: usize,
    pub message_words: Option<usize>,
    pub mail_words: Option<usize>,
    pub hours: [u32; 24],
    pub weekdays: [u32; 7],
    pub lowercase: f32,
    pub no_period: f32,
    pub questions: f32,
    pub exclaims: f32,
    pub emoji: f32,
    pub top_emoji: Vec<String>,
    pub openers: Vec<String>,
    pub words: Vec<String>,
    pub phrases: Vec<String>,
}

const STOP: &[&str] = &[
    "a", "about", "after", "again", "all", "also", "am", "an", "and", "any", "are", "as", "at", "be", "because", "been", "before", "being", "but", "by", "can", "could", "did", "do", "does", "doing", "done", "dont", "down", "for", "from", "get", "go",
    "going", "got", "had", "has", "have", "having", "he", "her", "here", "him", "his", "how", "i", "if", "ill", "im", "in", "into", "is", "it", "its", "ive", "just", "know", "let", "like", "me", "more", "much", "my", "no", "not", "now", "of", "off",
    "on", "one", "only", "or", "other", "our", "out", "over", "so", "some", "than", "that", "thats", "the", "their", "them", "then", "there", "these", "they", "this", "those", "to", "too", "up", "us", "very", "was", "we", "well", "were", "what", "when",
    "where", "which", "who", "why", "will", "with", "would", "you", "your", "youre", "yes", "yeah", "ok", "okay", "hi", "hey", "hello", "thanks", "thank", "please", "can't", "don't", "i'm", "i'll", "it's", "that's", "i've", "you're", "didn't", "doesn't",
    "won't", "isn't", "she", "should", "been", "really", "still", "even", "back", "way", "want", "need", "see", "say", "said", "make", "think", "time", "today", "tomorrow", "good", "great", "sure", "maybe", "them", "him", "via", "per", "etc", "re", "fwd",
    "sent", "regards", "best", "dear", "http", "https", "www", "com", "will", "shall", "may", "might", "must", "each", "every", "both", "few", "most", "such", "own", "same", "s", "t",
];

fn is_emoji(g: &str) -> bool {
    g.chars().next().is_some_and(|c| {
        let u = c as u32;
        (0x1F300..=0x1FAFF).contains(&u) || (0x2600..=0x27BF).contains(&u) || (0x1F1E6..=0x1F1FF).contains(&u) || (0x1F000..=0x1F2FF).contains(&u)
    })
}

fn median(mut v: Vec<usize>) -> Option<usize> {
    if v.is_empty() {
        return None;
    }
    v.sort_unstable();
    Some(v[v.len() / 2])
}

fn top(counts: HashMap<String, usize>, floor: usize, take: usize) -> Vec<String> {
    let mut v: Vec<(String, usize)> = counts.into_iter().filter(|(_, n)| *n >= floor).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.into_iter().take(take).map(|(w, _)| w).collect()
}

pub fn local_hour_and_weekday(unix: u64) -> (usize, usize) {
    let t = unix as libc::time_t;
    let mut out: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut out) };
    ((out.tm_hour.clamp(0, 23)) as usize, (out.tm_wday.clamp(0, 6)) as usize)
}

fn plain_words(text: &str) -> Vec<String> {
    text.unicode_words().map(|w| w.to_lowercase().replace('\u{2019}', "'")).filter(|w| w.chars().any(|c| c.is_alphabetic())).collect()
}

fn looks_private(word: &str) -> bool {
    word.chars().any(|c| c.is_ascii_digit()) || word.contains('@') || word.len() > 18
}

pub fn of(samples: &[Sample], place: &dyn Fn(u64) -> (usize, usize)) -> Insights {
    let mut out = Insights { count: samples.len(), ..Default::default() };
    let (mut msg_len, mut mail_len) = (Vec::new(), Vec::new());
    let (mut lower, mut cased, mut no_period, mut questions, mut exclaims, mut emoji) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let mut emoji_counts: HashMap<String, usize> = HashMap::new();
    let mut opener_counts: HashMap<String, usize> = HashMap::new();
    let mut word_counts: HashMap<String, usize> = HashMap::new();
    let mut phrase_counts: HashMap<String, usize> = HashMap::new();
    for s in samples {
        if let Some(w) = s.when.filter(|w| *w > 0) {
            let (hour, day) = place(w);
            out.hours[hour.min(23)] += 1;
            out.weekdays[day.min(6)] += 1;
            out.dated += 1;
        }
        if !s.to_person {
            continue;
        }
        let text = s.text.trim();
        if text.is_empty() {
            continue;
        }
        out.to_people += 1;
        let words = plain_words(text);
        if s.mail { mail_len.push(words.len()) } else { msg_len.push(words.len()) }
        if let Some(first) = text.chars().find(|c| c.is_alphabetic()) {
            cased += 1;
            if first.is_lowercase() {
                lower += 1;
            }
        }
        if !s.mail && !text.ends_with(['.', '!', '?']) {
            no_period += 1;
        }
        if text.contains('?') {
            questions += 1;
        }
        if text.contains('!') {
            exclaims += 1;
        }
        let mut had = false;
        for g in text.graphemes(true).filter(|g| is_emoji(g)) {
            had = true;
            *emoji_counts.entry(g.to_string()).or_default() += 1;
        }
        if had {
            emoji += 1;
        }
        if !s.english {
            continue;
        }
        if let Some(first) = words.first().filter(|w| !looks_private(w)) {
            *opener_counts.entry(first.clone()).or_default() += 1;
        }
        let mut seen: Vec<&String> = Vec::new();
        for w in words.iter().filter(|w| w.chars().count() >= 3 && !STOP.contains(&w.as_str()) && !looks_private(w)) {
            if !seen.contains(&w) {
                seen.push(w);
                *word_counts.entry(w.clone()).or_default() += 1;
            }
        }
        let mut seen_pairs: Vec<String> = Vec::new();
        for pair in words.windows(2) {
            if pair.iter().any(|w| STOP.contains(&w.as_str()) || looks_private(w) || w.chars().count() < 3) {
                continue;
            }
            let phrase = format!("{} {}", pair[0], pair[1]);
            if !seen_pairs.contains(&phrase) {
                *phrase_counts.entry(phrase.clone()).or_default() += 1;
                seen_pairs.push(phrase);
            }
        }
    }
    let share = |n: usize, of: usize| if of == 0 { 0.0 } else { n as f32 / of as f32 };
    let messages = msg_len.len();
    out.message_words = median(msg_len);
    out.mail_words = median(mail_len);
    out.lowercase = share(lower, cased);
    out.no_period = share(no_period, messages);
    out.questions = share(questions, out.to_people);
    out.exclaims = share(exclaims, out.to_people);
    out.emoji = share(emoji, out.to_people);
    out.top_emoji = top(emoji_counts, 2, 5);
    out.openers = top(opener_counts, 3, 4);
    out.words = top(word_counts, 3, 12);
    out.phrases = top(phrase_counts, 3, 8);
    out
}

pub fn hour_label(hour: usize) -> String {
    match hour % 24 {
        0 => "12 am".into(),
        12 => "12 pm".into(),
        h if h < 12 => format!("{h} am"),
        h => format!("{} pm", h - 12),
    }
}

pub fn peak_window(hours: &[u32; 24]) -> Option<(usize, usize)> {
    if hours.iter().all(|h| *h == 0) {
        return None;
    }
    let best = (0..24).max_by_key(|h| (hours[*h] + hours[(*h + 1) % 24] + hours[(*h + 2) % 24], std::cmp::Reverse(*h)))?;
    Some((best, (best + 3) % 24))
}

pub fn quiet_hour(hours: &[u32; 24]) -> Option<usize> {
    if hours.iter().all(|h| *h == 0) {
        return None;
    }
    (0..24).min_by_key(|h| (hours[*h], *h))
}

pub const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

pub fn busiest_day(days: &[u32; 7]) -> Option<&'static str> {
    if days.iter().all(|d| *d == 0) {
        return None;
    }
    (0..7).max_by_key(|d| (days[*d], std::cmp::Reverse(*d))).map(|d| WEEKDAYS[d])
}

pub fn percent(share: f32) -> String {
    format!("{}%", (share * 100.0).round() as u32)
}
