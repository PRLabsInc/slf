use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, params};
use serde_json::json;

use crate::catalog::Doc;
use crate::reader::Cards;

pub const MODEL_FILE: &str = "bge-small-en-v1.5-q8_0.gguf";
pub const MODEL_URL: &str = "https://huggingface.co/CompendiumLabs/bge-small-en-v1.5-gguf/resolve/main/bge-small-en-v1.5-q8_0.gguf";

struct EmbedServer {
    child: Child,
    url: String,
}

impl Drop for EmbedServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

type VecRows = Arc<Vec<(String, String, String, Vec<f32>)>>;
static SERVER: Mutex<Option<EmbedServer>> = Mutex::new(None);
static VEC_CACHE: Mutex<Option<(PathBuf, usize, VecRows)>> = Mutex::new(None);

pub fn is_warm() -> bool {
    SERVER.try_lock().ok().is_some_and(|g| g.is_some())
}

pub fn model_path(data: &Path) -> PathBuf {
    data.join("models").join("embed").join(MODEL_FILE)
}

pub fn ensure_model(data: &Path) -> Result<PathBuf> {
    let dest = model_path(data);
    if dest.is_file() {
        return Ok(dest);
    }
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = dest.with_extension("gguf.part");
    crate::setup::download(MODEL_URL, &tmp, &|_| {})?;
    std::fs::rename(&tmp, &dest)?;
    Ok(dest)
}

pub fn available(data: &Path) -> bool {
    crate::llama::binary(data).is_some() && model_path(data).is_file()
}

fn server_url(data: &Path) -> Result<String> {
    let mut guard = SERVER.lock().map_err(|_| anyhow::anyhow!("embed server lock poisoned"))?;
    if let Some(srv) = guard.as_mut() {
        if srv.child.try_wait().ok().flatten().is_none() {
            return Ok(srv.url.clone());
        }
        *guard = None;
    }
    let bin = crate::llama::binary(data).context("llama-server not found for embeddings")?;
    let model = ensure_model(data)?;
    let port = crate::train::free_port()?;
    let mut child = Command::new(&bin)
        .args([
            "--model",
            &model.to_string_lossy(),
            "--embedding",
            "--pooling",
            "cls",
            "-ngl",
            "99",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "-c",
            "4096",
            "-b",
            "4096",
            "-ub",
            "4096",
            "--no-webui",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Couldn't start llama-server for embeddings")?;

    let health = format!("http://127.0.0.1:{port}/health");
    let until = Instant::now() + Duration::from_secs(30);
    let mut ready = false;
    while Instant::now() < until {
        if let Ok(Some(st)) = child.try_wait() {
            bail!("embedding server exited early ({st})");
        }
        if ureq::get(&health).timeout(Duration::from_secs(2)).call().is_ok_and(|r| r.status() == 200) {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    if !ready {
        let _ = child.kill();
        let _ = child.wait();
        bail!("embedding server didn't start in time");
    }
    let url = format!("http://127.0.0.1:{port}/v1/embeddings");
    *guard = Some(EmbedServer { child, url: url.clone() });
    Ok(url)
}

fn normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-8 {
        for x in v.iter_mut() {
            *x /= norm;
        }
    }
}

pub fn embed_batch(data: &Path, texts: &[String]) -> Result<Vec<Vec<f32>>> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    let url = server_url(data)?;
    let resp: serde_json::Value = ureq::post(&url)
        .timeout(Duration::from_secs(60))
        .send_json(json!({ "input": texts }))?
        .into_json()?;
    let arr = resp["data"].as_array().context("missing data array in embedding response")?;
    let mut indexed: Vec<(usize, Vec<f32>)> = Vec::with_capacity(arr.len());
    for item in arr {
        let idx = item["index"].as_u64().unwrap_or(indexed.len() as u64) as usize;
        let mut vec: Vec<f32> = item["embedding"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_f64().map(|f| f as f32))
            .collect();
        normalize(&mut vec);
        indexed.push((idx, vec));
    }
    indexed.sort_by_key(|(i, _)| *i);
    Ok(indexed.into_iter().map(|(_, v)| v).collect())
}

fn encode_f32(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for f in v {
        out.extend_from_slice(&f.to_le_bytes());
    }
    out
}

fn decode_f32(bytes: &[u8]) -> Vec<f32> {
    bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

fn open_db(data: &Path) -> Result<Connection> {
    let p = crate::fts::path(data);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let conn = Connection::open(p)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         CREATE TABLE IF NOT EXISTS doc_vectors (
             file TEXT PRIMARY KEY,
             print TEXT NOT NULL,
             title TEXT NOT NULL,
             text TEXT NOT NULL,
             vec BLOB NOT NULL
         );",
    )?;
    Ok(conn)
}

pub fn sync_docs(data: &Path, docs: &[Doc], cards: &Cards) -> Result<usize> {
    if !available(data) {
        return Ok(0);
    }
    let mut conn = open_db(data)?;
    let mut existing: HashMap<String, String> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT file, print FROM doc_vectors")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows.flatten() {
            existing.insert(row.0, row.1);
        }
    }

    let mut todo: Vec<(String, String, String, String)> = Vec::new();
    for d in docs {
        if d.private {
            continue;
        }
        let folder = std::iter::once(d.top.as_str()).chain(d.trail.iter().map(String::as_str)).collect::<Vec<_>>().join(" / ");
        let (print, text) = if let Some(card) = cards.get(&d.file).filter(|c| !c.what.is_empty()) {
            let t = format!("{} ({folder}). {}. {}", d.title, card.what, card.lines.join(" "));
            (format!("c:{}", card.print), crate::writing::clip(&t, 700))
        } else if let Some(raw) = crate::fts::file_text(data, &d.file, 800) {
            let p = crate::writing::fingerprint(&raw);
            let t = format!("{} ({folder}). {}", d.title, crate::writing::clip(raw.trim(), 600));
            (format!("s:{p}"), crate::writing::clip(&t, 700))
        } else {
            let t = format!("{} ({folder})", d.title);
            (format!("t:{}", crate::writing::fingerprint(&t)), crate::writing::clip(&t, 700))
        };
        if existing.get(&d.file).map(String::as_str) == Some(print.as_str()) {
            continue;
        }
        todo.push((d.file.clone(), print, d.title.clone(), text));
    }

    if todo.is_empty() {
        return Ok(0);
    }

    let mut total = 0usize;
    for chunk in todo.chunks(8) {
        let inputs: Vec<String> = chunk.iter().map(|(_, _, _, text)| text.clone()).collect();
        let vecs = embed_batch(data, &inputs)?;
        let tx = conn.transaction()?;
        {
            let mut ins = tx.prepare("INSERT OR REPLACE INTO doc_vectors (file, print, title, text, vec) VALUES (?1, ?2, ?3, ?4, ?5)")?;
            for ((file, print, title, text), vec) in chunk.iter().zip(vecs.iter()) {
                if !vec.is_empty() {
                    ins.execute(params![file, print, title, text, encode_f32(vec)])?;
                    total += 1;
                }
            }
        }
        tx.commit()?;
    }
    if let Ok(mut cache) = VEC_CACHE.lock() {
        *cache = None;
    }
    Ok(total)
}

pub fn vector_count(data: &Path) -> usize {
    open_db(data)
        .ok()
        .and_then(|c| c.query_row("SELECT count(*) FROM doc_vectors", [], |r| r.get::<_, i64>(0)).ok())
        .unwrap_or(0) as usize
}

pub fn search(data: &Path, query: &str, limit: usize) -> Result<Vec<(String, String, String, f32)>> {
    if !available(data) || query.trim().is_empty() {
        return Ok(Vec::new());
    }
    let db_path = crate::fts::path(data);
    let count = vector_count(data);
    if count == 0 {
        return Ok(Vec::new());
    }
    let rows: VecRows = {
        let mut cache = VEC_CACHE.lock().map_err(|_| anyhow::anyhow!("vec cache poisoned"))?;
        let hit = cache.as_ref().is_some_and(|(p, n, _)| *p == db_path && *n == count);
        if !hit {
            let conn = open_db(data)?;
            let mut stmt = conn.prepare("SELECT file, title, text, vec FROM doc_vectors")?;
            let loaded: Vec<(String, String, String, Vec<f32>)> = stmt
                .query_map([], |r| {
                    let blob: Vec<u8> = r.get(3)?;
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, decode_f32(&blob)))
                })?
                .flatten()
                .collect();
            *cache = Some((db_path, count, Arc::new(loaded)));
        }
        cache.as_ref().map(|(_, _, v)| Arc::clone(v)).unwrap_or_else(|| Arc::new(Vec::new()))
    };

    let q_text = format!("Represent this sentence for searching relevant passages: {}", query.trim());
    let q_vecs = embed_batch(data, &[q_text])?;
    let Some(q_vec) = q_vecs.first().filter(|v| !v.is_empty()) else {
        return Ok(Vec::new());
    };

    let mut scored: Vec<(usize, f32)> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, (_, _, _, v))| {
            if v.len() != q_vec.len() {
                return None;
            }
            let dot: f32 = v.iter().zip(q_vec.iter()).map(|(a, b)| a * b).sum();
            Some((i, dot))
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.truncate(limit);
    Ok(scored
        .into_iter()
        .map(|(i, score)| {
            let (file, title, text, _) = &rows[i];
            (file.clone(), title.clone(), text.clone(), score)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_normalized_f32_vectors() {
        let mut v = vec![3.0f32, 4.0f32, 0.0f32];
        normalize(&mut v);
        assert!((v[0] - 0.6).abs() < 1e-5);
        assert!((v[1] - 0.8).abs() < 1e-5);
        let back = decode_f32(&encode_f32(&v));
        assert_eq!(v, back);
    }
}
