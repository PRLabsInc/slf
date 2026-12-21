use std::path::{Path, PathBuf};

use anyhow::Result;
use rusqlite::{Connection, params};

use crate::reader::Cards;
use crate::search::{Chunk, split};
use crate::writing::{Kind, Piece, Source};

pub fn path(data: &Path) -> PathBuf {
    data.join("search.db")
}

fn open(data: &Path) -> Result<Connection> {
    if let Some(dir) = path(data).parent() {
        std::fs::create_dir_all(dir)?;
    }
    let conn = Connection::open(path(data))?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA secure_delete = ON;
         PRAGMA synchronous = NORMAL;
         PRAGMA temp_store = MEMORY;
         PRAGMA mmap_size = 268435456;
         CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS card_prints (file TEXT PRIMARY KEY, print TEXT NOT NULL);
         CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(
             title,
             text,
             file UNINDEXED,
             kind UNINDEXED,
             page UNINDEXED,
             when_ts UNINDEXED,
             origin UNINDEXED,
             tokenize='porter unicode61'
         );",
    )?;
    Ok(conn)
}

fn open_readonly(data: &Path) -> Result<Connection> {
    let conn = Connection::open(path(data))?;
    conn.execute_batch(
        "PRAGMA temp_store = MEMORY;
         PRAGMA mmap_size = 268435456;
         PRAGMA query_only = ON;",
    )?;
    Ok(conn)
}

fn kind_tag(k: Kind) -> &'static str {
    match k {
        Kind::Mail => "mail",
        Kind::Messages => "messages",
        Kind::Notes => "notes",
        Kind::ChatGpt => "chatgpt",
        Kind::Claude => "claude",
    }
}

fn parse_kind(s: &str) -> Option<Kind> {
    match s {
        "mail" => Some(Kind::Mail),
        "messages" => Some(Kind::Messages),
        "notes" => Some(Kind::Notes),
        "chatgpt" => Some(Kind::ChatGpt),
        "claude" => Some(Kind::Claude),
        _ => None,
    }
}

fn sources_sig(all: &[(Source, Vec<Piece>)]) -> String {
    let inner = all.iter().map(|(s, p)| format!("{}:{}", s.id, p.len())).collect::<Vec<_>>().join("|");
    format!("v3|{inner}")
}

pub fn sig_for_counts(counts: &[(String, usize)]) -> String {
    let inner = counts.iter().map(|(id, n)| format!("{id}:{n}")).collect::<Vec<_>>().join("|");
    format!("v3|{inner}")
}

pub fn is_synced(data: &Path, counts: &[(String, usize)]) -> bool {
    if counts.is_empty() || !path(data).is_file() {
        return false;
    }
    let Ok(conn) = Connection::open(path(data)) else { return false };
    let prev: Option<String> = conn.query_row("SELECT v FROM meta WHERE k = 'sources_sig'", [], |r| r.get(0)).ok();
    prev.as_deref() == Some(sig_for_counts(counts).as_str())
}

pub fn file_text(data: &Path, file: &str, max_chars: usize) -> Option<String> {
    let stem = Path::new(file).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let title_words: Vec<String> = stem
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 2)
        .take(5)
        .map(|w| format!("\"{w}\""))
        .collect();
    if title_words.is_empty() {
        return None;
    }
    let expr = format!("title : ({})", title_words.join(" AND "));
    let conn = open_readonly(data).ok()?;
    let mut stmt = conn
        .prepare("SELECT text, file, origin FROM chunks_fts WHERE chunks_fts MATCH ?1 LIMIT 200")
        .ok()?;
    let rows = stmt
        .query_map(params![expr], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?)))
        .ok()?;
    let mut out = String::new();
    for (text, row_file, origin) in rows.flatten() {
        if origin == "source" && row_file.as_deref() == Some(file) {
            out.push_str(&text);
            out.push('\n');
            if out.len() >= max_chars {
                break;
            }
        }
    }
    (!out.trim().is_empty()).then_some(out)
}

pub fn sync_sources(data: &Path, all: &[(Source, Vec<Piece>)]) -> Result<bool> {
    let mut conn = open(data)?;
    let sig = sources_sig(all);
    let prev: Option<String> = conn.query_row("SELECT v FROM meta WHERE k = 'sources_sig'", [], |r| r.get(0)).ok();
    if prev.as_deref() == Some(sig.as_str()) {
        return Ok(false);
    }
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM chunks_fts WHERE origin = 'source'", [])?;
    let home = std::env::var("HOME").unwrap_or_default();
    {
        let mut stmt = tx.prepare("INSERT INTO chunks_fts (title, text, file, kind, page, when_ts, origin) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'source')")?;
        for (src, pieces) in all {
            let kt = kind_tag(src.kind);
            for p in pieces {
                if src.kind == Kind::Notes
                    && let Some(f) = p.file.as_deref()
                    && !home.is_empty()
                    && !crate::catalog::is_personal_file(Path::new(f), &home)
                {
                    continue;
                }
                for chunk in split(&p.text) {
                    stmt.execute(params![p.title, chunk, p.file, kt, p.page.map(|n| n as i64), p.when.map(|w| w as i64)])?;
                }
            }
        }
    }
    tx.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('sources_sig', ?1)", params![sig])?;
    tx.commit()?;
    wipe_leftovers(&conn)?;
    Ok(true)
}

pub fn rebuild_sources(data: &Path, all: &[(Source, Vec<Piece>)]) -> Result<bool> {
    open(data)?.execute("DELETE FROM meta WHERE k = 'sources_sig'", [])?;
    sync_sources(data, all)
}

fn wipe_leftovers(conn: &Connection) -> Result<()> {
    conn.execute("INSERT INTO chunks_fts (chunks_fts) VALUES ('optimize')", [])?;
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    Ok(())
}

pub fn prune(data: &Path, keep: &std::collections::BTreeSet<String>) -> Result<usize> {
    if !path(data).is_file() {
        return Ok(0);
    }
    let mut conn = open(data)?;
    let has_vectors: bool = conn.query_row("SELECT count(*) FROM sqlite_master WHERE name = 'doc_vectors'", [], |r| r.get::<_, i64>(0))? > 0;
    let mut listing = String::from("SELECT file FROM card_prints UNION SELECT file FROM chunks_fts WHERE origin = 'card'");
    if has_vectors {
        listing.push_str(" UNION SELECT file FROM doc_vectors");
    }
    let gone: Vec<String> = conn.prepare(&listing)?.query_map([], |r| r.get::<_, String>(0))?.flatten().filter(|f| !keep.contains(f)).collect();
    if gone.is_empty() {
        return Ok(0);
    }
    let tx = conn.transaction()?;
    for file in &gone {
        tx.execute("DELETE FROM chunks_fts WHERE origin = 'card' AND file = ?1", params![file])?;
        tx.execute("DELETE FROM card_prints WHERE file = ?1", params![file])?;
        if has_vectors {
            tx.execute("DELETE FROM doc_vectors WHERE file = ?1", params![file])?;
        }
    }
    tx.commit()?;
    wipe_leftovers(&conn)?;
    Ok(gone.len())
}

pub fn upsert_cards(data: &Path, cards: &Cards) -> Result<usize> {
    let mut conn = open(data)?;
    let mut existing: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT file, print FROM card_prints")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows.flatten() {
            existing.insert(row.0, row.1);
        }
    }
    let changed: Vec<(&String, &crate::reader::Card)> = cards.iter().filter(|(f, c)| !c.what.is_empty() && existing.get(*f).map(String::as_str) != Some(c.print.as_str())).collect();
    if changed.is_empty() {
        return Ok(0);
    }
    let tx = conn.transaction()?;
    {
        let mut del = tx.prepare("DELETE FROM chunks_fts WHERE origin = 'card' AND file = ?1")?;
        let mut ins = tx.prepare("INSERT INTO chunks_fts (title, text, file, kind, page, when_ts, origin) VALUES (?1, ?2, ?3, 'notes', NULL, ?4, 'card')")?;
        let mut mark = tx.prepare("INSERT OR REPLACE INTO card_prints (file, print) VALUES (?1, ?2)")?;
        for (file, card) in &changed {
            del.execute(params![file])?;
            let title = Path::new(file).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let body = format!("{}. {}", card.what, card.lines.join(" "));
            ins.execute(params![title, body, file, card.at as i64])?;
            mark.execute(params![file, card.print])?;
        }
    }
    tx.commit()?;
    Ok(changed.len())
}

const NOISE_PATHS: [&str; 4] = [
    "node_modules",
    "/.git/",
    "/target/",
    "lorem ipsum",
];

const CODE_EXTS: [&str; 14] = [
    ".html", ".htm", ".css", ".js", ".ts", ".jsx", ".tsx", ".json", ".xml", ".yml", ".yaml", ".toml", ".py", ".rs",
];

const FILLER_WORDS: [&str; 38] = [
    "last", "latest", "recent", "recently", "done", "did", "does", "have", "has", "had",
    "get", "got", "make", "made", "take", "taken", "check", "need", "want", "know",
    "please", "about", "file", "files", "document", "documents", "doc", "docs", "info", "details",
    "end", "ends", "expire", "expires", "expiry", "find", "tell", "show",
];

fn is_noise(file: Option<&str>, title: &str, text: &str) -> bool {
    let low_file = file.unwrap_or_default().to_lowercase();
    if CODE_EXTS.iter().any(|ext| low_file.ends_with(ext)) {
        return true;
    }
    let low = format!("{low_file} {} {}", title.to_lowercase(), text.chars().take(120).collect::<String>().to_lowercase());
    NOISE_PATHS.iter().any(|n| low.contains(n))
}

const ALIKE: [&[&str]; 8] = [
    &["car", "auto", "automobile", "vehicle"],
    &["insurance", "policy", "insurer", "coverage"],
    &["doctor", "physician", "clinic"],
    &["apartment", "flat", "lease", "rent"],
    &["salary", "pay", "payslip", "paycheck", "wage"],
    &["flight", "boarding", "airline", "itinerary"],
    &["phone", "mobile", "cell"],
    &["tax", "taxes", "irs", "return"],
];

fn alike(word: &str) -> &'static [&'static str] {
    ALIKE.iter().find(|group| group.contains(&word)).copied().unwrap_or(&[])
}

fn query_terms(q: &str) -> Vec<String> {
    crate::search::content_words(q)
        .into_iter()
        .map(|w| w.chars().filter(|c| c.is_alphanumeric()).collect::<String>())
        .filter(|w| w.len() >= 2 && !FILLER_WORDS.contains(&w.as_str()) && !matches!(w.as_str(), "list" | "many" | "much" | "current" | "currently" | "active" | "next" | "previous"))
        .take(8)
        .collect()
}

pub fn search(data: &Path, query: &str, limit: usize) -> Result<Vec<Chunk>> {
    let mut words = query_terms(query);
    if words.is_empty() {
        words = crate::search::content_words(query)
            .into_iter()
            .map(|w| w.chars().filter(|c| c.is_alphanumeric()).collect::<String>())
            .filter(|w| w.len() >= 2)
            .take(8)
            .collect();
    }
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let token = |w: &String| if w.len() >= 6 { format!("\"{w}\"*") } else { format!("\"{w}\"") };
    let and_expr = words.iter().map(token).collect::<Vec<_>>().join(" AND ");

    let conn = open_readonly(data)?;

    let mut out = Vec::new();
    let mut seen_files: std::collections::HashSet<String> = std::collections::HashSet::new();

    let mut run_pass = |expr: &str| -> Result<usize> {
        if out.len() >= limit {
            return Ok(out.len());
        }
        let mut stmt = conn.prepare(
            "SELECT title, text, file, kind, page, when_ts, origin
             FROM chunks_fts
             WHERE chunks_fts MATCH ?1
             ORDER BY bm25(chunks_fts, 3.0, 1.0)
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![expr, (limit * 10) as i64], |r| {
            let kind_s: Option<String> = r.get(3)?;
            let page: Option<i64> = r.get(4)?;
            let when: Option<i64> = r.get(5)?;
            let origin: String = r.get(6)?;
            Ok((
                origin,
                Chunk {
                    title: r.get(0)?,
                    text: r.get(1)?,
                    file: r.get(2)?,
                    kind: kind_s.as_deref().and_then(parse_kind),
                    page: page.map(|n| n as u32),
                    when: when.map(|w| w as u64),
                    language: None,
                },
            ))
        })?;
        let mut cards_hits = Vec::new();
        let mut src_hits = Vec::new();
        for (origin, chunk) in rows.flatten() {
            if is_noise(chunk.file.as_deref(), &chunk.title, &chunk.text) {
                continue;
            }
            if origin == "card" {
                cards_hits.push(chunk);
            } else {
                src_hits.push(chunk);
            }
        }
        for chunk in cards_hits.into_iter().chain(src_hits) {
            let key = chunk.file.clone().unwrap_or_else(|| chunk.title.clone());
            if !seen_files.insert(key) {
                continue;
            }
            out.push(chunk);
            if out.len() >= limit {
                break;
            }
        }
        Ok(out.len())
    };

    let got = run_pass(&and_expr)?;
    if got < limit {
        let any = words
            .iter()
            .flat_map(|w| std::iter::once(w.clone()).chain(alike(w).iter().map(|s| s.to_string())))
            .map(|w| token(&w))
            .collect::<Vec<_>>()
            .join(" OR ");
        run_pass(&any)?;
    }
    Ok(out)
}

pub fn hybrid_search(data: &Path, query: &str, limit: usize) -> Result<Vec<Chunk>> {
    let lex = search(data, query, 18).unwrap_or_default();
    let use_sem = crate::embed::is_warm() || lex.len() < limit;
    let sem = if use_sem { crate::embed::search(data, query, 18).unwrap_or_default() } else { Vec::new() };
    if sem.is_empty() {
        return Ok(lex.into_iter().take(limit).collect());
    }
    let mut scores: std::collections::HashMap<String, (f32, Chunk)> = std::collections::HashMap::new();
    const K: f32 = 60.0;
    for (rank, chunk) in lex.into_iter().enumerate() {
        let key = chunk.file.clone().unwrap_or_else(|| chunk.title.clone());
        let add = 1.0 / (K + rank as f32 + 1.0);
        scores.entry(key).and_modify(|(s, _)| *s += add).or_insert((add, chunk));
    }
    for (rank, (file, title, text, cos)) in sem.into_iter().enumerate() {
        if cos < 0.42 {
            continue;
        }
        let add = 1.35 / (K + rank as f32 + 1.0);
        scores
            .entry(file.clone())
            .and_modify(|(s, _)| *s += add)
            .or_insert_with(|| {
                (
                    add,
                    Chunk {
                        kind: Some(Kind::Notes),
                        title,
                        file: Some(file),
                        page: None,
                        when: None,
                        text,
                        language: None,
                    },
                )
            });
    }
    let mut ranked: Vec<(f32, Chunk)> = scores.into_values().collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(ranked.into_iter().take(limit).map(|(_, c)| c).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::Card;

    #[test]
    fn fts_indexes_sources_and_incrementally_upserts_cards() {
        let dir = std::env::temp_dir().join(format!("slf-fts-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
        let car_path = format!("{home}/Documents/car.pdf");
        let pass_path = format!("{home}/Documents/passport.pdf");
        let src = Source { id: "s1".into(), kind: Kind::Notes, name: "Docs".into(), path: String::new(), count: 1, added: 100, skipped: Vec::new(), left_out: 0 };
        let piece = Piece { title: "Car Policy".into(), text: "Northlake Mutual motor insurance for Kestrel Wagon valid until 2027.".into(), file: Some(car_path.clone()), when: Some(100), ..Default::default() };
        assert!(sync_sources(&dir, &[(src.clone(), vec![piece.clone()])]).unwrap());
        assert!(!sync_sources(&dir, &[(src, vec![piece])]).unwrap());

        let mut cards = Cards::new();
        cards.insert(pass_path.clone(), Card { what: "Passport of Maya".into(), lines: vec!["Expires 14 August 2030".into()], print: "p1".into(), at: 200 });
        assert_eq!(upsert_cards(&dir, &cards).unwrap(), 1);
        assert_eq!(upsert_cards(&dir, &cards).unwrap(), 0);

        let hits = search(&dir, "passport expires", 5).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].file.as_deref(), Some(pass_path.as_str()));

        let car_hits = search(&dir, "Kestrel Wagon insurance", 5).unwrap();
        assert_eq!(car_hits.len(), 1);
        assert_eq!(car_hits[0].file.as_deref(), Some(car_path.as_str()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
