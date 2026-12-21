use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::train::{self, Base};

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub id: String,
    pub revision: String,
    pub path: Option<PathBuf>,
    pub gb: f32,
}

const SKIP: [&str; 14] = ["tts", "whisper", "musetalk", "flux", "image", "portrait", "tokenizer", "chatterbox", "embed", "diffusion", "vae", "clip", "audio", "speech"];

fn hub_roots(home: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for key in ["HF_HUB_CACHE", "HUGGINGFACE_HUB_CACHE"] {
        if let Some(v) = std::env::var_os(key) {
            out.push(PathBuf::from(v));
        }
    }
    if let Some(v) = std::env::var_os("HF_HOME") {
        out.push(PathBuf::from(v).join("hub"));
    }
    out.push(home.join(".cache/huggingface/hub"));
    out.dedup();
    out
}

fn studio_roots(home: &Path) -> Vec<PathBuf> {
    vec![home.join(".lmstudio/models"), home.join(".cache/lm-studio/models")]
}

pub fn is_text_model(dir: &Path, id: &str) -> bool {
    let lower = id.to_lowercase();
    if SKIP.iter().any(|s| lower.contains(s)) {
        return false;
    }
    let Ok(raw) = std::fs::read(dir.join("config.json")) else { return false };
    let Ok(config) = serde_json::from_slice::<serde_json::Value>(&raw) else { return false };
    let arch: Vec<String> = config["architectures"].as_array().into_iter().flatten().filter_map(|a| a.as_str()).map(str::to_string).collect();
    let text = arch.iter().any(|a| a.contains("CausalLM")) || (arch.iter().any(|a| a.contains("ConditionalGeneration")) && config.get("text_config").is_some());
    let tokenizer = dir.join("tokenizer.json").exists() || dir.join("tokenizer.model").exists();
    text && tokenizer && weights_gb(dir) > 0.0
}

pub fn weights_gb(dir: &Path) -> f32 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "safetensors"))
        .filter_map(|e| std::fs::metadata(e.path()).ok())
        .map(|m| m.len())
        .sum::<u64>() as f32
        / 1_073_741_824.0
}

pub fn detect(home: &Path) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    for root in hub_roots(home) {
        for repo in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            let name = repo.file_name().to_string_lossy().to_string();
            let Some(rest) = name.strip_prefix("models--") else { continue };
            let id = rest.replacen("--", "/", 1);
            for snap in std::fs::read_dir(repo.path().join("snapshots")).into_iter().flatten().flatten() {
                let path = snap.path();
                if is_text_model(&path, &id) {
                    out.push(Found { id: id.clone(), revision: snap.file_name().to_string_lossy().to_string(), gb: weights_gb(&path), path: Some(path) });
                    break;
                }
            }
        }
    }
    for root in studio_roots(home) {
        for org in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            for repo in std::fs::read_dir(org.path()).into_iter().flatten().flatten() {
                let id = format!("{}/{}", org.file_name().to_string_lossy(), repo.file_name().to_string_lossy());
                let path = repo.path();
                if is_text_model(&path, &id) {
                    out.push(Found { id, revision: "local".into(), gb: weights_gb(&path), path: Some(path) });
                }
            }
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    out.retain(|f| seen.insert(f.id.clone()));
    out
}

pub fn from_folder(dir: &Path) -> Option<Found> {
    let name = dir.file_name()?.to_string_lossy().to_string();
    let id = format!("local/{name}");
    is_text_model(dir, &id).then(|| Found { id, revision: "local".into(), gb: weights_gb(dir), path: Some(dir.to_path_buf()) })
}

pub fn from_name(name: &str) -> Option<Found> {
    let n = name.trim().trim_start_matches("https://huggingface.co/").trim_matches('/');
    let mut parts = n.split('/');
    let (org, repo) = (parts.next()?, parts.next()?);
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (ok(org) && ok(repo) && parts.next().is_none()).then(|| Found { id: format!("{org}/{repo}"), revision: "main".into(), path: None, gb: 0.0 })
}

pub fn params_hint(name: &str) -> String {
    let lower = name.to_lowercase();
    let bytes: Vec<char> = lower.chars().collect();
    let mut best = String::new();
    for i in 0..bytes.len() {
        if bytes[i] != 'b' {
            continue;
        }
        let mut j = i;
        while j > 0 && (bytes[j - 1].is_ascii_digit() || bytes[j - 1] == '.') {
            j -= 1;
        }
        let after_ok = i + 1 == bytes.len() || !bytes[i + 1].is_ascii_alphanumeric();
        let before_ok = j == 0 || !bytes[j - 1].is_ascii_alphanumeric() || bytes[j - 1] == 'e';
        if j < i && after_ok && before_ok {
            best = format!("{}B", bytes[j..i].iter().collect::<String>());
        }
    }
    best
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

pub fn to_base(f: &Found) -> &'static Base {
    if let Some(b) = train::base(&f.id) {
        return b;
    }
    let repo = f.id.rsplit('/').next().unwrap_or(&f.id).to_string();
    let params = params_hint(&repo);
    let gb = if f.gb > 0.0 { f.gb } else { train::estimate_gb(&params) };
    Box::leak(Box::new(Base { id: leak(f.id.clone()), revision: leak(f.revision.clone()), name: leak(repo), params: leak(params), download_gb: gb }))
}

fn repo_dir(models: &Path, id: &str) -> PathBuf {
    models.join("hub").join(format!("models--{}", id.replace('/', "--")))
}

pub fn adopt(models: &Path, f: &Found, as_revision: &str) -> std::io::Result<()> {
    let Some(path) = &f.path else { return Ok(()) };
    let repo = repo_dir(models, &f.id);
    let target = repo.join("snapshots").join(as_revision);
    if target.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(repo.join("snapshots"))?;
    std::os::unix::fs::symlink(path, &target)?;
    let hash = as_revision.len() == 40 && as_revision.chars().all(|c| c.is_ascii_hexdigit());
    if !hash {
        std::fs::create_dir_all(repo.join("refs"))?;
        std::fs::write(repo.join("refs").join(as_revision), as_revision)?;
    }
    Ok(())
}

pub fn take_in(models: &Path, f: &Found) -> &'static Base {
    let base = to_base(f);
    if f.path.is_some() {
        adopt(models, f, base.revision).ok();
    }
    train::register(base);
    base
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Served {
    pub app: String,
    pub url: String,
    pub model: String,
}

static SERVED: Mutex<Vec<Served>> = Mutex::new(Vec::new());

pub const SPLASH: &str = "Splash";

pub fn splash_url() -> String {
    std::env::var("SLF_SPLASH").unwrap_or_else(|_| "http://127.0.0.1:8000".into())
}

pub fn is_splash(url: &str) -> bool {
    url == format!("{}/v1", splash_url())
}

pub fn splash_up() -> bool {
    let url = splash_url();
    let host = url.trim_start_matches("http://").trim_start_matches("https://");
    host.parse::<std::net::SocketAddr>().is_ok_and(|a| std::net::TcpStream::connect_timeout(&a, Duration::from_millis(200)).is_ok())
}

fn ids(v: &serde_json::Value) -> Vec<String> {
    v["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_string)).filter(|m| !m.contains("embed")).collect()
}

fn names(url: &str, pick: &dyn Fn(&serde_json::Value) -> Vec<String>) -> Vec<String> {
    ureq::get(url).timeout(Duration::from_millis(800)).call().ok().and_then(|r| r.into_json::<serde_json::Value>().ok()).map(|v| pick(&v)).unwrap_or_default()
}

pub fn scan_servers() -> Vec<Served> {
    let mut out = Vec::new();
    let splash = splash_url();
    for m in names(&format!("{splash}/v1/models"), &ids) {
        out.push(Served { app: SPLASH.into(), url: format!("{splash}/v1"), model: m });
    }
    let ollama = std::env::var("SLF_OLLAMA").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    for m in names(&format!("{ollama}/api/tags"), &|v| v["models"].as_array().into_iter().flatten().filter(|m| ollama_runs_here(m) && !m["name"].as_str().unwrap_or("").contains("embed")).filter_map(|m| m["name"].as_str().map(str::to_string)).collect()) {
        out.push(Served { app: "Ollama".into(), url: format!("{ollama}/v1"), model: m });
    }
    for m in names("http://127.0.0.1:1234/v1/models", &ids) {
        out.push(Served { app: "LM Studio".into(), url: "http://127.0.0.1:1234/v1".into(), model: m });
    }
    if let Ok(mut g) = SERVED.lock() {
        *g = out.clone();
    }
    out
}

pub fn runs_elsewhere(url: &str, model: &str) -> bool {
    let host = url.split("://").last().unwrap_or(url).split('/').next().unwrap_or_default();
    let name = host.rsplit_once(':').filter(|(_, port)| port.chars().all(|c| c.is_ascii_digit())).map_or(host, |(h, _)| h);
    !matches!(name, "127.0.0.1" | "localhost" | "[::1]") || in_ollama_cloud(model)
}

fn in_ollama_cloud(model: &str) -> bool {
    model.ends_with(":cloud") || model.ends_with("-cloud")
}

fn ollama_runs_here(m: &serde_json::Value) -> bool {
    m["remote_host"].as_str().is_none_or(str::is_empty) && !in_ollama_cloud(m["name"].as_str().unwrap_or_default())
}

pub fn billions(name: &str) -> f32 {
    let low = name.to_lowercase();
    let mut best = 0.0f32;
    let bytes = low.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b'b' && !bytes.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic()) {
                best = best.max(low[start..i].parse().unwrap_or(0.0));
            }
        } else {
            i += 1;
        }
    }
    best
}

pub fn best(found: &[Served]) -> Option<Served> {
    found.iter().max_by(|a, b| billions(&a.model).total_cmp(&billions(&b.model))).cloned()
}

pub fn ollama_on_disk() -> Vec<String> {
    let root = crate::writing::home().join(".ollama/models/manifests/registry.ollama.ai/library");
    let mut out = Vec::new();
    for model in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        let name = model.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.contains("embed") {
            continue;
        }
        for tag in std::fs::read_dir(model.path()).into_iter().flatten().flatten() {
            let tag = tag.file_name().to_string_lossy().to_string();
            if !tag.starts_with('.') {
                out.push(format!("{name}:{tag}"));
            }
        }
    }
    out.sort_by(|a, b| billions(b).total_cmp(&billions(a)).then(a.cmp(b)));
    out
}

pub fn served() -> Vec<Served> {
    SERVED.lock().map(|g| g.clone()).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Provider {
    OpenAi,
    Anthropic,
    OpenRouter,
    Other,
}

impl Provider {
    pub const ALL: [Provider; 4] = [Provider::OpenAi, Provider::Anthropic, Provider::OpenRouter, Provider::Other];

    pub fn name(self) -> &'static str {
        match self {
            Provider::OpenAi => "OpenAI",
            Provider::Anthropic => "Anthropic",
            Provider::OpenRouter => "OpenRouter",
            Provider::Other => "Other",
        }
    }

    pub fn url(self) -> &'static str {
        match self {
            Provider::OpenAi => "https://api.openai.com/v1",
            Provider::Anthropic => "https://api.anthropic.com/v1",
            Provider::OpenRouter => "https://openrouter.ai/api/v1",
            Provider::Other => "",
        }
    }

    pub fn account(self) -> &'static str {
        match self {
            Provider::OpenAi => "openai",
            Provider::Anthropic => "anthropic",
            Provider::OpenRouter => "openrouter",
            Provider::Other => "other",
        }
    }
}

const SERVICE: &str = "si.prlabs.slf.key";

pub fn save_key(account: &str, key: &str) -> bool {
    let key = key.trim();
    if key.is_empty() || key.contains(['\n', '"', '\\']) || account.contains(['\n', '"', ' ']) {
        return false;
    }
    let Ok(mut child) = Command::new("/usr/bin/security").arg("-i").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    if let Some(mut stdin) = child.stdin.take() {
        let line = format!("add-generic-password -U -s {SERVICE} -a {account} -w \"{key}\"\n");
        if stdin.write_all(line.as_bytes()).is_err() {
            return false;
        }
    }
    child.wait().is_ok_and(|s| s.success()) && load_key(account).as_deref() == Some(key)
}

pub fn load_key(account: &str) -> Option<String> {
    let out = Command::new("/usr/bin/security").args(["find-generic-password", "-s", SERVICE, "-a", account, "-w"]).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|k| !k.is_empty())
}

pub fn forget_key(account: &str) {
    Command::new("/usr/bin/security").args(["delete-generic-password", "-s", SERVICE, "-a", account]).stdout(Stdio::null()).stderr(Stdio::null()).status().ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sizes_from_names() {
        assert_eq!(params_hint("Llama-3.1-8B-Instruct-4bit"), "8B");
        assert_eq!(params_hint("Qwen3.5-0.8B-4bit"), "0.8B");
        assert_eq!(params_hint("gemma-4-e4b-it-4bit"), "4B");
        assert_eq!(from_name("mlx-community/Some-Model-1B").map(|f| f.id), Some("mlx-community/Some-Model-1B".into()));
        assert!(from_name("not a name").is_none());
    }

    #[test]
    fn models_outside_this_mac_are_told_apart() {
        for (url, model) in [("http://127.0.0.1:11434/v1", "llama3.1:8b"), ("http://localhost:1234/v1", "qwen"), ("http://[::1]:8000/v1", "qwen"), ("http://localhost", "qwen")] {
            assert!(!runs_elsewhere(url, model), "{url} {model}");
        }
        for (url, model) in [("https://api.openai.com/v1", "gpt"), ("http://192.168.1.4:11434/v1", "qwen"), ("http://localhost.example.com/v1", "qwen"), ("http://127.0.0.1:11434/v1", "qwen3-coder:480b-cloud"), ("http://127.0.0.1:11434/v1", "glm-5:cloud")] {
            assert!(runs_elsewhere(url, model), "{url} {model}");
        }
        assert!(ollama_runs_here(&serde_json::json!({"name": "llama3.1:8b"})));
        assert!(!ollama_runs_here(&serde_json::json!({"name": "mine", "remote_host": "https://ollama.com:443"})));
    }
}
