use std::collections::{BTreeMap, BTreeSet, HashMap};

use rust_stemmers::{Algorithm, Stemmer};
use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::apple;
use crate::writing::{Kind, Piece, flat};

pub const CHUNK_CHARS: usize = 900;
pub const K1: f32 = 1.2;
pub const B: f32 = 0.75;
pub const EXACT: f32 = 1.0;
pub const FOLDED: f32 = 0.6;
pub const STEMMED: f32 = 0.5;
pub const PREFIX: f32 = 0.3;
pub const MIN_PREFIX: usize = 4;
pub const COMMON_FLOOR: usize = 20;

pub const STEMMED_LANGUAGES: [(&str, Algorithm); 17] = [
    ("en", Algorithm::English),
    ("da", Algorithm::Danish),
    ("nl", Algorithm::Dutch),
    ("fi", Algorithm::Finnish),
    ("fr", Algorithm::French),
    ("de", Algorithm::German),
    ("el", Algorithm::Greek),
    ("hu", Algorithm::Hungarian),
    ("it", Algorithm::Italian),
    ("nb", Algorithm::Norwegian),
    ("nn", Algorithm::Norwegian),
    ("pt", Algorithm::Portuguese),
    ("ro", Algorithm::Romanian),
    ("ru", Algorithm::Russian),
    ("es", Algorithm::Spanish),
    ("sv", Algorithm::Swedish),
    ("tr", Algorithm::Turkish),
];

pub fn stemmer_for(lang: &str) -> Option<Algorithm> {
    STEMMED_LANGUAGES.iter().find(|(c, _)| *c == lang).map(|(_, a)| *a)
}

fn algorithm_tag(a: Algorithm) -> &'static str {
    STEMMED_LANGUAGES.iter().find(|(_, x)| *x == a).map(|(c, _)| *c).unwrap_or("xx")
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Chunk {
    pub kind: Option<Kind>,
    pub title: String,
    pub file: Option<String>,
    pub page: Option<u32>,
    pub when: Option<u64>,
    pub text: String,
    pub language: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct Terms {
    ids: HashMap<String, u32>,
    posts: Vec<Vec<(u32, u16)>>,
}

impl Terms {
    fn id(&mut self, term: &str) -> u32 {
        if let Some(i) = self.ids.get(term) {
            return *i;
        }
        let i = self.posts.len() as u32;
        self.ids.insert(term.to_string(), i);
        self.posts.push(Vec::new());
        i
    }

    fn count(&mut self, doc: u32, ids: &mut Vec<u32>) {
        ids.sort_unstable();
        let mut i = 0;
        while i < ids.len() {
            let mut j = i;
            while j < ids.len() && ids[j] == ids[i] {
                j += 1;
            }
            self.posts[ids[i] as usize].push((doc, (j - i).min(u16::MAX as usize) as u16));
            i = j;
        }
        ids.clear();
    }

    fn absorb(&mut self, other: Terms, offset: u32) {
        let mut posts = other.posts;
        for (term, theirs) in other.ids {
            let list = std::mem::take(&mut posts[theirs as usize]);
            let next = self.posts.len() as u32;
            let mine = *self.ids.entry(term).or_insert(next);
            if mine == next {
                self.posts.push(Vec::with_capacity(list.len()));
            }
            self.posts[mine as usize].extend(list.into_iter().map(|(doc, n)| (doc + offset, n)));
        }
    }

    fn of(&self, term: &str) -> &[(u32, u16)] {
        self.ids.get(term).map(|i| self.posts[*i as usize].as_slice()).unwrap_or(&[])
    }

    fn df(&self, term: &str) -> usize {
        self.of(term).len()
    }
}

#[derive(Default)]
struct Part {
    exact: Terms,
    folded: Terms,
    stems: Terms,
    lens: Vec<f32>,
    languages: BTreeSet<String>,
    forms: HashMap<String, (u32, Vec<u32>)>,
    stemmed: HashMap<&'static str, HashMap<String, u32>>,
}

impl Part {
    fn add(&mut self, c: &Chunk) {
        let doc = self.lens.len() as u32;
        let words = exact_terms(&c.text);
        let language = c.language.clone().or_else(|| apple::language(&c.text));
        let stemmer = language.as_deref().and_then(stemmer_for).map(|a| (algorithm_tag(a), Stemmer::create(a)));
        let (mut exact, mut folded, mut stems) = (Vec::new(), Vec::new(), Vec::new());
        for w in &words {
            if !self.forms.contains_key(w) {
                let id = self.exact.id(w);
                let forms = folded_forms(w).iter().map(|f| self.folded.id(f)).collect();
                self.forms.insert(w.clone(), (id, forms));
            }
            let (id, forms) = &self.forms[w];
            exact.push(*id);
            folded.extend(forms);
            if let Some((tag, stemmer)) = &stemmer {
                let known = self.stemmed.entry(tag).or_default();
                let id = match known.get(w) {
                    Some(i) => *i,
                    None => {
                        let i = self.stems.id(&format!("{tag}:{}", stemmer.stem(w)));
                        known.insert(w.clone(), i);
                        i
                    }
                };
                stems.push(id);
            }
        }
        self.exact.count(doc, &mut exact);
        self.folded.count(doc, &mut folded);
        self.stems.count(doc, &mut stems);
        self.lens.push(words.len().max(1) as f32);
        self.languages.extend(language);
    }
}

#[derive(Clone, Debug, Default)]
pub struct Index {
    pub chunks: Vec<Chunk>,
    lens: Vec<f32>,
    exact: Terms,
    folded: Terms,
    stems: Terms,
    vocab: BTreeSet<String>,
    avg: f32,
    languages: BTreeSet<String>,
    pub mine: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub chunk: usize,
    pub score: f32,
}

pub fn split(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for para in text.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
        let pieces: Vec<String> = if para.chars().count() > CHUNK_CHARS { hard_split(para) } else { vec![para.to_string()] };
        for p in pieces {
            if !cur.is_empty() && cur.chars().count() + p.chars().count() + 2 > CHUNK_CHARS {
                out.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push_str("\n\n");
            }
            cur.push_str(&p);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn hard_split(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if !cur.is_empty() && cur.chars().count() + word.chars().count() + 1 > CHUNK_CHARS {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn chunks_of(kind: Kind, piece: &Piece) -> Vec<Chunk> {
    split(&piece.text)
        .into_iter()
        .map(|text| Chunk { kind: Some(kind), title: piece.title.clone(), file: piece.file.clone(), page: piece.page, when: piece.when, text, language: piece.language.clone() })
        .collect()
}

fn spaced(text: &str) -> bool {
    !text.chars().any(|c| matches!(c as u32, 0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF | 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF))
}

fn exact_terms(text: &str) -> Vec<String> {
    if spaced(text) {
        return text.unicode_words().filter(|w| w.chars().any(char::is_alphanumeric)).map(|w| w.to_lowercase()).collect();
    }
    apple::words(&apple::lower(text)).into_iter().map(|w| w.to_lowercase()).collect()
}

fn stop_list(lang: &str) -> Option<&'static [&'static str]> {
    stop_words::lookup(match lang {
        "nb" | "nn" => "no",
        l => l,
    })
}

pub fn is_stop_word(word: &str, langs: &[String]) -> bool {
    langs.iter().any(|l| stop_list(l).is_some_and(|list| list.contains(&word)))
}

pub fn content_words(query: &str) -> Vec<String> {
    content_words_in(query, &BTreeSet::new())
}

pub fn content_words_in(query: &str, known: &BTreeSet<String>) -> Vec<String> {
    let mut langs = vec!["en".to_string()];
    langs.extend(apple::language(query));
    langs.extend(known.iter().cloned());
    langs.sort();
    langs.dedup();
    let mut seen = BTreeSet::new();
    exact_terms(query).into_iter().filter(|w| w.chars().count() >= 2 && !is_stop_word(w, &langs) && seen.insert(w.clone())).collect()
}

fn folded_forms(word: &str) -> Vec<String> {
    let a = apple::strip_marks(word);
    let b = apple::spelled_out(word);
    if a == b { vec![a] } else { vec![a, b] }
}

fn query_stems(word: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    for (tag, alg) in STEMMED_LANGUAGES {
        let s = Stemmer::create(alg);
        seen.insert(format!("{}:{}", algorithm_tag(alg), s.stem(word)));
        let _ = tag;
    }
    seen.into_iter().collect()
}

impl Index {
    pub fn build(chunks: Vec<Chunk>) -> Index {
        let workers = std::thread::available_parallelism().map(|n| n.get() / 2).unwrap_or(2).clamp(1, crate::setup::share(6));
        let per = chunks.len().div_ceil(workers).max(1);
        let parts: Vec<Part> = std::thread::scope(|scope| {
            let handles: Vec<_> = chunks
                .chunks(per)
                .map(|some| {
                    scope.spawn(move || {
                        let mut part = Part::default();
                        some.iter().for_each(|c| part.add(c));
                        part
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().expect("index worker")).collect()
        });
        let mut index = Index { chunks, ..Default::default() };
        for part in parts {
            let offset = index.lens.len() as u32;
            index.exact.absorb(part.exact, offset);
            index.folded.absorb(part.folded, offset);
            index.stems.absorb(part.stems, offset);
            index.lens.extend(part.lens);
            index.languages.extend(part.languages);
        }
        index.vocab = index.folded.ids.keys().cloned().collect();
        index.avg = if index.lens.is_empty() { 1.0 } else { index.lens.iter().sum::<f32>() / index.lens.len() as f32 };
        index
    }

    pub fn from_pieces<'a>(sources: impl IntoIterator<Item = (Kind, &'a [Piece])>) -> Index {
        let mut chunks = Vec::new();
        for (kind, pieces) in sources {
            for p in pieces {
                chunks.extend(chunks_of(kind, p));
            }
        }
        Index::build(chunks)
    }

    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    fn idf(&self, df: usize) -> f32 {
        let n = self.lens.len() as f32;
        (1.0 + (n - df as f32 + 0.5) / (df as f32 + 0.5)).ln()
    }

    fn part(&self, tf: u32, df: usize, len: f32) -> f32 {
        if tf == 0 || df == 0 {
            return 0.0;
        }
        let tf = tf as f32;
        self.idf(df) * tf * (K1 + 1.0) / (tf + K1 * (1.0 - B + B * len / self.avg))
    }

    fn prefix_matches(&self, q: &str) -> Vec<String> {
        let chars: Vec<char> = q.chars().collect();
        if chars.len() < MIN_PREFIX {
            return Vec::new();
        }
        let head: String = chars[..MIN_PREFIX].iter().collect();
        self.vocab
            .range(head.clone()..)
            .take_while(|t| t.starts_with(&head))
            .filter(|t| t.as_str() != q)
            .filter(|t| {
                let shared = t.chars().zip(q.chars()).take_while(|(a, b)| a == b).count();
                let shorter = t.chars().count().min(chars.len());
                shared * 5 >= shorter * 3
            })
            .cloned()
            .collect()
    }

    pub fn query_words(&self, query: &str) -> Vec<String> {
        let n = self.lens.len();
        let content = content_words_in(query, &self.languages);
        let rare: Vec<String> = content.iter().filter(|w| n < COMMON_FLOOR || folded_forms(w).iter().all(|f| self.folded.df(f) * 2 <= n)).cloned().collect();
        if rare.is_empty() { content } else { rare }
    }

    pub fn pick(&self, query: &str, k: usize, now: u64) -> Vec<Hit> {
        let low = format!(" {} ", query.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "));
        let fresh = [" last ", " latest ", " recent ", " current ", " newest ", " now ", " end ", " ends ", " expire ", " expires ", " expiry ", " due ", " renew ", " renewal ", " valid ", " next "].iter().any(|w| low.contains(w));
        let personal = [" my ", " i ", " me ", " mine ", " our ", " we "].iter().any(|w| low.contains(w));
        let mut hits = self.search(query, k * 30);
        for h in hits.iter_mut() {
            let c = &self.chunks[h.chunk];
            if c.file.as_ref().is_some_and(|f| self.mine.contains(f)) {
                h.score *= if personal { 2.2 } else { 1.4 };
            }
            if fresh {
                if let Some(when) = c.when {
                    let age = now.saturating_sub(when) as f32 / (86_400.0 * 365.0);
                    h.score *= 1.0 + 0.8 * (1.0 - (age / 3.0).min(1.0));
                }
            }
        }
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.chunk.cmp(&b.chunk)));
        let mut per: BTreeMap<String, usize> = BTreeMap::new();
        let mut out = Vec::new();
        for h in hits {
            let c = &self.chunks[h.chunk];
            let key = c.file.clone().unwrap_or_else(|| format!("{:?}{}", c.kind, c.title));
            let n = per.entry(key).or_insert(0);
            if *n < if fresh { 1 } else { 2 } {
                *n += 1;
                out.push(h);
            }
            if out.len() >= k {
                break;
            }
        }
        out
    }

    pub fn search(&self, query: &str, k: usize) -> Vec<Hit> {
        if self.lens.is_empty() {
            return Vec::new();
        }
        let words = self.query_words(query);
        let mut scores: BTreeMap<usize, f32> = BTreeMap::new();
        for w in &words {
            let folded = folded_forms(w);
            let stems = query_stems(w);
            let prefixes: Vec<String> = folded.iter().flat_map(|f| self.prefix_matches(f)).collect::<BTreeSet<_>>().into_iter().collect();
            let mut found: HashMap<u32, [f32; 4]> = HashMap::new();
            let mut put = |slot: usize, list: &[(u32, u16)]| {
                for (doc, tf) in list {
                    let s = self.part(*tf as u32, list.len(), self.lens[*doc as usize]);
                    let best = found.entry(*doc).or_insert([0.0; 4]);
                    if s > best[slot] {
                        best[slot] = s;
                    }
                }
            };
            put(0, self.exact.of(w));
            for f in &folded {
                put(1, self.folded.of(f));
            }
            for t in &stems {
                put(2, self.stems.of(t));
            }
            for t in &prefixes {
                put(3, self.folded.of(t));
            }
            for (doc, best) in found {
                let s = EXACT * best[0] + FOLDED * best[1] + STEMMED * best[2] + PREFIX * best[3];
                if s > 0.0 {
                    *scores.entry(doc as usize).or_insert(0.0) += s;
                }
            }
        }
        let mut hits: Vec<Hit> = scores.into_iter().map(|(chunk, score)| Hit { chunk, score }).collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.chunk.cmp(&b.chunk)));
        hits.truncate((k * 10).max(80));
        let wanted: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
        for h in hits.iter_mut() {
            let c = &self.chunks[h.chunk];
            let Some(file) = c.file.as_deref() else { continue };
            let folder = std::path::Path::new(file).parent().and_then(|d| d.file_name()).map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
            let (name, near) = (name_words(&c.title), name_words(&folder));
            let hit = |list: &[String], w: &str| list.iter().any(|t| t == w || (w.chars().count() >= 4 && (t.starts_with(w) || w.starts_with(t.as_str()) && t.chars().count() >= 4)));
            let in_name = wanted.iter().filter(|w| hit(&name, w)).count() as f32;
            let in_folder = wanted.iter().filter(|w| !hit(&name, w) && hit(&near, w)).count() as f32;
            h.score *= 1.0 + 0.6 * in_name + 0.2 * in_folder;
            let low = file.to_lowercase();
            if ["export", "takeout", "duplicates", "node_modules", "/backup"].iter().any(|d| low.contains(d)) {
                h.score *= 0.6;
            }
            if ["/code/", "/src/", "/docs/", "/repos/", "/github/"].iter().any(|d| low.contains(d)) {
                h.score *= 0.7;
            }
        }
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.chunk.cmp(&b.chunk)));
        hits.truncate(k);
        hits
    }
}

pub fn name_words(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut last: Option<char> = None;
    for c in name.chars() {
        let split = !c.is_alphanumeric() || last.is_some_and(|l| (l.is_lowercase() && c.is_uppercase()) || (l.is_alphabetic() != c.is_alphabetic() && l.is_alphanumeric()));
        if split && !cur.is_empty() {
            out.push(std::mem::take(&mut cur).to_lowercase());
        }
        if c.is_alphanumeric() {
            cur.push(c);
        }
        last = Some(c);
    }
    if !cur.is_empty() {
        out.push(cur.to_lowercase());
    }
    out
}

pub fn sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let bytes: Vec<(usize, char)> = text.char_indices().collect();
    for (n, (i, c)) in bytes.iter().enumerate() {
        let end_mark = matches!(c, '.' | '!' | '?' | '\n' | '\u{3002}' | '\u{ff01}' | '\u{ff1f}');
        let next_space = bytes.get(n + 1).is_none_or(|(_, d)| d.is_whitespace());
        if end_mark && next_space {
            let s = text[start..i + c.len_utf8()].trim();
            if !s.is_empty() {
                out.push(s);
            }
            start = i + c.len_utf8();
        }
    }
    let rest = text[start..].trim();
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

pub fn quote(text: &str, query: &str) -> Option<String> {
    quote_words(text, &content_words(query))
}

fn shares_prefix(a: &str, b: &str) -> bool {
    let (la, lb) = (a.chars().count(), b.chars().count());
    let shared = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    shared >= MIN_PREFIX && shared * 5 >= la.min(lb) * 3
}

pub fn word_matches(query: &str, word: &str) -> bool {
    let qf = folded_forms(query);
    let wf = folded_forms(word);
    if qf.iter().any(|f| wf.contains(f)) {
        return true;
    }
    if qf.iter().any(|a| wf.iter().any(|b| shares_prefix(a, b))) {
        return true;
    }
    let qs: BTreeSet<String> = query_stems(query).into_iter().collect();
    query_stems(word).iter().any(|s| qs.contains(s))
}

pub fn quote_words(text: &str, words: &[String]) -> Option<String> {
    if words.is_empty() {
        return None;
    }
    let need = words.len().div_ceil(2).max(1);
    let mut best: Option<(usize, usize, &str)> = None;
    for (i, s) in sentences(text).into_iter().enumerate() {
        let have = exact_terms(s);
        let hits = words.iter().filter(|w| have.iter().any(|h| word_matches(w, h))).count();
        if hits >= need && best.is_none_or(|(h, _, _)| hits > h) {
            best = Some((hits, i, s));
        }
    }
    best.map(|(_, _, s)| s.to_string())
}

pub fn verified(haystack: &str, quote: &str) -> bool {
    let q = flat(quote);
    !q.is_empty() && flat(&apple::nfc(haystack)).contains(&flat(&apple::nfc(&q)))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Citation {
    pub kind: Option<Kind>,
    pub title: String,
    pub file: Option<String>,
    pub page: Option<u32>,
    pub when: Option<u64>,
    pub quote: String,
}

pub fn source_text(chunk: &Chunk) -> Option<String> {
    type Checked = std::collections::HashMap<(String, Option<u32>, u128), Option<String>>;
    static CHECKED: std::sync::Mutex<Option<Checked>> = std::sync::Mutex::new(None);
    let file = chunk.file.as_deref()?;
    let Some(stamp) = crate::writing::stamp(std::path::Path::new(file)) else { return read_source(chunk) };
    let key = (file.to_string(), chunk.page, stamp);
    if let Ok(cache) = CHECKED.lock()
        && let Some(hit) = cache.as_ref().and_then(|c| c.get(&key))
    {
        return hit.clone();
    }
    let text = read_source(chunk);
    if let Ok(mut cache) = CHECKED.lock() {
        let cache = cache.get_or_insert_with(Default::default);
        if cache.len() >= 512 {
            cache.clear();
        }
        cache.insert(key, text.clone());
    }
    text
}

fn read_source(chunk: &Chunk) -> Option<String> {
    let file = chunk.file.as_deref()?;
    let path = std::path::Path::new(file);
    if path.extension().is_some_and(|e| crate::memos::EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x))) {
        return Some(std::fs::read(path).ok().and_then(|b| crate::memos::saved_transcript(&b)).map(|t| crate::writing::scrub(&t)).unwrap_or_else(|| chunk.text.clone()));
    }
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("emlx")) {
        return std::fs::read(path).ok().and_then(|raw| crate::mail::parse_email(&raw)).map(|e| e.own);
    }
    match chunk.page {
        Some(page) => crate::files::page_text(path, page),
        None => crate::files::read_text(path),
    }
}

pub fn cite(index: &Index, hits: &[Hit], query: &str, check: &dyn Fn(&Chunk) -> Option<String>) -> Vec<Citation> {
    let mut out: Vec<Citation> = Vec::new();
    let words = index.query_words(query);
    for h in hits {
        let c = &index.chunks[h.chunk];
        let Some(q) = quote_words(&c.text, &words) else { continue };
        let ok = match check(c) {
            Some(original) => verified(&original, &q),
            None => c.file.is_none() && verified(&c.text, &q),
        };
        if ok && !out.iter().any(|o| o.quote == q && o.file == c.file) {
            out.push(Citation { kind: c.kind, title: c.title.clone(), file: c.file.clone(), page: c.page, when: c.when, quote: q });
        }
    }
    out
}

pub const NOT_FOUND: &str = "I couldn't find this in your files.";

pub fn context_block(index: &Index, hits: &[Hit]) -> String {
    let mut out = String::from("Here are passages from my own files, mail and messages. Answer only from them. If they don't answer the question, say so.\n");
    for (n, h) in hits.iter().enumerate() {
        let c = &index.chunks[h.chunk];
        let page = c.page.map(|p| format!(", page {p}")).unwrap_or_default();
        out.push_str(&format!("\n[{}] {}{}\n{}\n", n + 1, c.title, page, crate::writing::clip(&c.text, 1100)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(title: &str, text: &str) -> Chunk {
        Chunk { kind: Some(Kind::Notes), title: title.into(), text: text.into(), ..Default::default() }
    }

    fn top(index: &Index, q: &str) -> Vec<String> {
        index.search(q, 5).into_iter().map(|h| index.chunks[h.chunk].title.clone()).collect()
    }

    #[test]
    fn bm25_ranks_the_most_relevant_chunk_first_and_breaks_ties_by_order() {
        let index = Index::build(vec![
            chunk("pets", "The cat sat on the mat. The cat likes fish."),
            chunk("garden", "Tomatoes need sun and water every day."),
            chunk("pets2", "A dog and a cat play in the yard."),
            chunk("same", "Tomatoes need sun and water every day."),
        ]);
        assert_eq!(top(&index, "cat fish"), vec!["pets", "pets2"]);
        assert_eq!(top(&index, "tomatoes water"), vec!["garden", "same"]);
        assert!(index.search("zebra", 5).is_empty());
        assert!(Index::build(vec![]).search("cat", 5).is_empty());
        let s = index.search("cat", 5);
        assert!(s.iter().all(|h| h.score > 0.0));
    }

    #[test]
    fn exact_spelling_ranks_before_folded_and_folding_still_matches() {
        let index = Index::build(vec![chunk("plain", "Meeting in zurich next week."), chunk("accent", "Meeting in Zürich next week.")]);
        assert_eq!(top(&index, "Zürich"), vec!["accent", "plain"]);
        assert_eq!(top(&index, "zurich"), vec!["plain", "accent"]);
        assert_eq!(top(&index, "Zuerich"), vec!["accent"]);
        let nordic = Index::build(vec![chunk("ae", "Vi bor på aero i sommer."), chunk("ae2", "Vi bor på Ærø i sommer.")]);
        assert_eq!(top(&nordic, "Ærø"), vec!["ae2", "ae"]);
        let eth = Index::build(vec![chunk("fo", "Vit fóru til Tórshavn í góðveðri."), chunk("is", "Þórshöfn er lítill bær.")]);
        assert_eq!(top(&eth, "thorshofn"), vec!["is"]);
        assert_eq!(top(&eth, "godvedri"), vec!["fo"]);
    }

    #[test]
    fn search_works_in_many_european_languages() {
        let index = Index::build(vec![
            Chunk { language: Some("en".into()), ..chunk("en", "The dentist appointment is on Tuesday at nine.") },
            Chunk { language: Some("de".into()), ..chunk("de", "Der Zahnarzttermin ist am Dienstag um neun Uhr in München.") },
            Chunk { language: Some("fr".into()), ..chunk("fr", "Le rendez-vous chez le dentiste est mardi à neuf heures.") },
            Chunk { language: Some("pl".into()), ..chunk("pl", "Wizyta u dentysty jest we wtorek o dziewiątej w Łodzi.") },
            Chunk { language: Some("el".into()), ..chunk("el", "Το ραντεβού με τον οδοντίατρο είναι την Τρίτη.") },
            Chunk { language: Some("cs".into()), ..chunk("cs", "Návštěva u zubaře je v úterý v devět hodin.") },
            Chunk { language: Some("sv".into()), ..chunk("sv", "Tandläkartiden är på tisdag klockan nio i Göteborg.") },
            Chunk { language: Some("uk".into()), ..chunk("uk", "Візит до стоматолога у вівторок о дев'ятій.") },
        ]);
        assert_eq!(top(&index, "dentist appointments")[0], "en");
        assert_eq!(top(&index, "München")[0], "de");
        assert_eq!(top(&index, "Munchen")[0], "de");
        assert_eq!(top(&index, "dentiste mardi")[0], "fr");
        assert_eq!(top(&index, "Łodzi")[0], "pl");
        assert_eq!(top(&index, "lodzi")[0], "pl");
        assert_eq!(top(&index, "οδοντίατρο")[0], "el");
        assert_eq!(top(&index, "οδοντιατρο")[0], "el");
        assert_eq!(top(&index, "zubaře")[0], "cs");
        assert_eq!(top(&index, "zubare")[0], "cs");
        assert_eq!(top(&index, "Göteborg")[0], "sv");
        assert_eq!(top(&index, "goteborg")[0], "sv");
        assert_eq!(top(&index, "стоматолога")[0], "uk");
    }

    #[test]
    fn nordic_inflections_and_compounds_match() {
        let index = Index::build(vec![
            Chunk { language: Some("fi".into()), ..chunk("fi", "Talo on järven rannalla.") },
            Chunk { language: Some("da".into()), ..chunk("da", "Vi købte huset sidste år.") },
            Chunk { language: Some("sv".into()), ..chunk("sv", "Bilarna står i garaget.") },
            Chunk { language: Some("nb".into()), ..chunk("nb", "Hytta ligger ved fjorden.") },
            Chunk { language: Some("nn".into()), ..chunk("nn", "Kyrkja står ved vegen og er gamal.") },
            Chunk { language: Some("is".into()), ..chunk("is", "Húsið stendur við sjóinn.") },
            Chunk { language: Some("fo".into()), ..chunk("fo", "Húsini standa við sjógvin í bygdini.") },
            Chunk { language: Some("kl".into()), ..chunk("kl", "Illorsuaq qaqqap qaavaniippoq.") },
            Chunk { language: Some("se".into()), ..chunk("se", "Viessu lea jávrri guoras.") },
        ]);
        assert_eq!(top(&index, "taloissa")[0], "fi");
        assert_eq!(top(&index, "huse")[0], "da");
        assert_eq!(top(&index, "bilar")[0], "sv");
        assert_eq!(top(&index, "hytter")[0], "nb");
        assert_eq!(top(&index, "kyrkjene")[0], "nn");
        assert_eq!(top(&index, "húsinu")[0], "is");
        assert_eq!(top(&index, "bygd")[0], "fo");
        assert_eq!(top(&index, "illorsuarmi")[0], "kl");
        assert_eq!(top(&index, "viessus")[0], "se");
        for q in ["kyrkjene", "taloissa", "bilar", "húsinu"] {
            let cited = cite(&index, &index.search(q, 1), q, &|c| Some(c.text.clone()));
            assert_eq!(cited.len(), 1, "{q}");
        }
        assert_eq!(cite(&index, &index.search("kyrkjene", 1), "kyrkjene", &|c| Some(c.text.clone()))[0].quote, "Kyrkja står ved vegen og er gamal.");
    }

    #[test]
    fn short_questions_drop_their_small_words_in_each_language() {
        let langs: BTreeSet<String> = ["de", "sv", "pl", "fr"].iter().map(|s| s.to_string()).collect();
        assert_eq!(content_words_in("Wo ist der Schlüssel?", &langs), vec!["schlüssel"]);
        assert_eq!(content_words_in("Var är nyckeln?", &langs), vec!["nyckeln"]);
        assert_eq!(content_words_in("Gdzie są klucze?", &langs), vec!["klucze"]);
        let fr = content_words_in("Où est la clé ?", &langs);
        assert!(fr.contains(&"clé".to_string()) && !fr.contains(&"est".to_string()) && !fr.contains(&"la".to_string()));
        let many: Vec<Chunk> = (0..30).map(|i| chunk(&format!("n{i}"), &format!("Kaffi númer {i}."))).collect();
        let is = Index::build(many);
        assert_eq!(is.query_words("kaffi"), vec!["kaffi"]);
    }

    #[test]
    fn chunks_split_on_paragraphs_and_cap_their_size() {
        let long = "word ".repeat(400);
        let parts = split(&format!("First para.\n\nSecond para.\n\n{long}"));
        assert!(parts[0].starts_with("First para.\n\nSecond para."));
        assert!(parts.iter().all(|p| p.chars().count() <= CHUNK_CHARS));
        assert!(parts.len() >= 3);
        assert!(split("   ").is_empty());
    }

    #[test]
    fn quotes_are_whole_sentences_that_must_exist_in_the_file() {
        let text = "We moved in last spring. The garden gate code is 4471. Keys are under the pot.";
        assert_eq!(quote(text, "what is the gate code").as_deref(), Some("The garden gate code is 4471."));
        assert_eq!(quote(text, "zebra"), None);
        assert!(verified("The garden\n gate code is 4471.", "The garden gate code is 4471."));
        assert!(!verified("The garden gate code is 1111.", "The garden gate code is 4471."));
        assert!(!verified("anything", ""));
        let index = Index::build(vec![Chunk { file: Some("/x/home.md".into()), ..chunk("home", text) }]);
        let hits = index.search("gate code", 3);
        let good = cite(&index, &hits, "gate code", &|_| Some(text.to_string()));
        assert_eq!(good.len(), 1);
        assert_eq!(good[0].quote, "The garden gate code is 4471.");
        let changed = cite(&index, &hits, "gate code", &|_| Some("The file changed since.".to_string()));
        assert!(changed.is_empty());
        let gone = cite(&index, &hits, "gate code", &|_| None);
        assert!(gone.is_empty());
        assert!(context_block(&index, &hits).contains("[1] home"));
    }

    #[test]
    fn questions_made_of_common_words_find_nothing() {
        let text = "We moved in last spring. The garden gate code is 4471. Keys are under the pot.";
        let index = Index::build(vec![Chunk { file: Some("/x/home.md".into()), ..chunk("home", text) }]);
        assert_eq!(content_words("What is the wifi password?"), vec!["wifi", "password"]);
        let hits = index.search("what is the wifi password", 3);
        assert!(hits.is_empty(), "{hits:?}");
        assert!(cite(&index, &index.search("what is the wifi password", 3), "what is the wifi password", &|_| Some(text.to_string())).is_empty());
        assert_eq!(quote(text, "where is the wifi password"), None);
        assert!(index.search("what is it and where is it", 3).is_empty());
        let de = Index::build(vec![chunk("de", "Der Schlüssel liegt unter dem Blumentopf.")]);
        assert_eq!(top(&de, "Wo ist der Schlüssel?"), vec!["de"]);
        assert!(de.search("Wo ist der Hund?", 3).is_empty());
        let mut many: Vec<Chunk> = (0..30).map(|i| chunk(&format!("n{i}"), &format!("Kaffi númer {i} í morgun."))).collect();
        many.push(chunk("lykill", "Lykillinn er undir pottinum."));
        let is = Index::build(many);
        assert_eq!(top(&is, "kaffi lykillinn"), vec!["lykill"]);
    }

    #[test]
    fn sentences_split_on_end_marks_only() {
        assert_eq!(sentences("Hi there. Version 2.5 is out! Ok?"), vec!["Hi there.", "Version 2.5 is out!", "Ok?"]);
        assert_eq!(sentences("no end"), vec!["no end"]);
    }
}
