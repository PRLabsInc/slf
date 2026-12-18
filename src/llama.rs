use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use base64::Engine;
use ring::rand::{SecureRandom, SystemRandom};

use crate::setup::Mac;
use crate::train::Endpoint;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GgufModel {
    pub id: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    pub label: &'static str,
    pub gb: f32,
}

pub const GGUF_MODELS: [GgufModel; 2] = [
    GgufModel {
        id: "unsloth/Qwen3.5-4B-GGUF",
        file: "Qwen3.5-4B-Q4_K_M.gguf",
        url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/main/Qwen3.5-4B-Q4_K_M.gguf",
        label: "Qwen 3.5 4B (GGUF)",
        gb: 2.8,
    },
    GgufModel {
        id: "unsloth/Qwen3.5-9B-GGUF",
        file: "Qwen3.5-9B-Q4_K_M.gguf",
        url: "https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/resolve/main/Qwen3.5-9B-Q4_K_M.gguf",
        label: "Qwen 3.5 9B (GGUF)",
        gb: 5.8,
    },
];

pub fn ready(data: &Path) -> bool {
    binary(data).is_some() && find_local_gguf(data, &crate::setup::hardware()).is_some()
}

pub fn pick_gguf(mac: &Mac) -> &'static GgufModel {
    if mac.memory_gb >= 15.0 {
        &GGUF_MODELS[1]
    } else {
        &GGUF_MODELS[0]
    }
}

pub fn models_dir(data: &Path) -> PathBuf {
    data.join("models").join("gguf")
}

fn bundled_binary() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let contents = exe.parent()?.parent()?;
    let cand = contents.join("Resources/llama/llama-server");
    cand.is_file().then_some(cand)
}

pub fn binary(data: &Path) -> Option<PathBuf> {
    if let Ok(env) = std::env::var("SLF_LLAMA_SERVER") {
        let p = PathBuf::from(env);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(p) = bundled_binary() {
        return Some(p);
    }
    let local = data.join("llama/llama-server");
    if local.is_file() {
        return Some(local);
    }
    for sys in ["/opt/homebrew/bin/llama-server", "/usr/local/bin/llama-server"] {
        let p = PathBuf::from(sys);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn is_chat_gguf(path: &Path) -> bool {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gguf")) {
        return false;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    !["mmproj", "embed", "nomic", "bge-", "e5-", "rerank", "whisper", "tts"].iter().any(|s| name.contains(s))
}

fn scan_gguf_dir(dir: &Path, depth: usize, out: &mut Vec<(u64, PathBuf)>) {
    if depth == 0 {
        return;
    }
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = entry.path();
        if p.is_dir() {
            scan_gguf_dir(&p, depth - 1, out);
        } else if is_chat_gguf(&p)
            && let Ok(m) = std::fs::metadata(&p)
            && m.len() > 200 * 1024 * 1024
        {
            out.push((m.len(), p));
        }
    }
}

pub fn find_local_gguf(data: &Path, mac: &Mac) -> Option<PathBuf> {
    if let Ok(env) = std::env::var("SLF_GGUF") {
        let p = PathBuf::from(env);
        if p.is_file() {
            return Some(p);
        }
    }
    let max_bytes = ((mac.model_memory_gb() * 0.85).max(3.0) as f64 * 1_073_741_824.0) as u64;
    let mut found = Vec::new();
    scan_gguf_dir(&models_dir(data), 2, &mut found);
    if let Ok(home) = std::env::var("HOME") {
        let h = PathBuf::from(home);
        scan_gguf_dir(&h.join(".lmstudio/models"), 4, &mut found);
        scan_gguf_dir(&h.join(".cache/lm-studio/models"), 4, &mut found);
    }
    found.retain(|(sz, _)| *sz <= max_bytes);
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().next().map(|(_, p)| p)
}

pub fn download_gguf(data: &Path, model: &GgufModel, progress: &dyn Fn(f32)) -> Result<PathBuf> {
    let dir = models_dir(data);
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(model.file);
    if dest.is_file() {
        return Ok(dest);
    }
    let tmp = dest.with_extension("gguf.part");
    crate::setup::download(model.url, &tmp, progress)?;
    std::fs::rename(&tmp, &dest)?;
    Ok(dest)
}

fn random_token() -> String {
    let mut bytes = [0u8; 24];
    let _ = SystemRandom::new().fill(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub fn args_for(model: &Path, port: u16, slots: usize, token: &str) -> Vec<String> {
    let slots = slots.clamp(1, 6);
    let ctx = (slots * 2048).clamp(4096, 16384);
    vec![
        "--model".into(),
        model.to_string_lossy().to_string(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "--api-key".into(),
        token.to_string(),
        "-ngl".into(),
        "99".into(),
        "-np".into(),
        slots.to_string(),
        "-c".into(),
        ctx.to_string(),
        "-fa".into(),
        "on".into(),
        "--cache-type-k".into(),
        "q8_0".into(),
        "--cache-type-v".into(),
        "q8_0".into(),
        "--reasoning-budget".into(),
        "0".into(),
    ]
}

pub struct Server {
    child: Child,
    pub endpoint: Endpoint,
}

impl Server {
    pub fn start(bin: &Path, model: &Path, port: u16, memory_gb: f32, log: Option<&Path>) -> Result<Server> {
        let slots = crate::reader::concurrency(memory_gb);
        let token = random_token();
        let args = args_for(model, port, slots, &token);
        let (stdout, stderr) = match log {
            Some(p) => {
                if let Some(dir) = p.parent() {
                    std::fs::create_dir_all(dir).ok();
                }
                match std::fs::OpenOptions::new().create(true).append(true).open(p) {
                    Ok(f) => {
                        let f2 = f.try_clone().ok();
                        (Stdio::from(f), f2.map(Stdio::from).unwrap_or_else(Stdio::null))
                    }
                    Err(_) => (Stdio::null(), Stdio::null()),
                }
            }
            None => (Stdio::null(), Stdio::null()),
        };
        let mut child = Command::new(bin)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr)
            .spawn()
            .with_context(|| format!("Couldn't start {}", bin.display()))?;

        let health = format!("http://127.0.0.1:{port}/health");
        let until = Instant::now() + Duration::from_secs(90);
        let mut ready = false;
        while Instant::now() < until {
            if let Ok(Some(status)) = child.try_wait() {
                bail!("llama-server exited early ({status})");
            }
            if ureq::get(&health).timeout(Duration::from_secs(2)).call().is_ok_and(|r| r.status() == 200) {
                ready = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        if !ready {
            let _ = child.kill();
            let _ = child.wait();
            bail!("llama-server didn't become ready in time");
        }
        let url = format!("http://127.0.0.1:{port}/v1");
        crate::chat::remember_token(&url, Some(&token));
        let model_name = model.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "default_model".into());
        Ok(Server { child, endpoint: Endpoint { url, model: model_name } })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_metal_batched_llama_server_args() {
        let args = args_for(Path::new("/tmp/Qwen3.5-9B-Q4_K_M.gguf"), 18080, 4, "tok");
        assert!(args.contains(&"-ngl".into()) && args.contains(&"99".into()));
        assert!(args.contains(&"-np".into()) && args.contains(&"4".into()));
        assert!(args.contains(&"-fa".into()) && args.contains(&"on".into()));
        assert!(args.contains(&"q8_0".into()));
        assert!(args.contains(&"--reasoning-budget".into()));
    }

    #[test]
    fn ignores_embedding_and_mmproj_ggufs() {
        assert!(is_chat_gguf(Path::new("Qwen3.5-9B-Q4_K_M.gguf")));
        assert!(!is_chat_gguf(Path::new("mmproj-model-f16.gguf")));
        assert!(!is_chat_gguf(Path::new("nomic-embed-text-v1.5.Q8_0.gguf")));
    }
}
