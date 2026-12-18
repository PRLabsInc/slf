use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Digest;

use crate::setup::Mac;

pub const MLX_LM: &str = "mlx-lm==0.32.2";
pub const PYTHON_VERSION: &str = "3.12";
pub const TRAINING_FACTOR: f32 = 2.5;
pub const SMALL_MAC_LIMIT_GB: f32 = 8.0;
pub const SPLIT_SEED: u64 = 7;
pub const TEST_SHARE: f32 = 0.2;
pub const VALID_SHARE: f32 = 0.1;
pub const SNAPSHOT_FILES: [&str; 3] = ["train/train.jsonl", "train/valid.jsonl", "test.jsonl"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Base {
    pub id: &'static str,
    pub revision: &'static str,
    pub name: &'static str,
    pub params: &'static str,
    pub download_gb: f32,
}

const fn b(id: &'static str, revision: &'static str, name: &'static str, params: &'static str, download_gb: f32) -> Base {
    Base { id, revision, name, params, download_gb }
}

pub const BASES: [Base; 13] = [
    b("mlx-community/Qwen3.5-0.8B-4bit", "da28692b5f139cb0ec58a356b437486b7dac7462", "Qwen 3.5", "0.8B", 0.65),
    b("mlx-community/Qwen3.5-2B-4bit", "674aaa7240b91e8012fcad5d791b7dfe5ba90207", "Qwen 3.5", "2B", 1.75),
    b("mlx-community/Llama-3.2-3B-Instruct-4bit", "7f0dc925e0d0afb0322d96f9255cfddf2ba5636e", "Llama 3.2", "3B", 1.82),
    b("mlx-community/Qwen3-4B-Instruct-2507-4bit", "50d427756c6b1b2fe0c0a10f67fbda1fc8e82c1b", "Qwen 3", "4B", 2.28),
    b("mlx-community/Ministral-3-3B-Instruct-2512-4bit", "a962dcb09eee4169c890e544c9eb938f1113fdee", "Ministral 3", "3B", 2.78),
    b("mlx-community/Qwen3.5-4B-4bit", "0e7ffd5c629ef7719d4cbc04069232580bfa9d9c", "Qwen 3.5", "4B", 3.06),
    b("mlx-community/gemma-4-e2b-it-4bit", "238767527555cb75a05732a84dff5d6ba0dd6809", "Gemma 4", "E2B", 3.58),
    b("mlx-community/gemma-4-e4b-it-4bit", "475b9088d29754a3379866cf5aeb6b41acd313c2", "Gemma 4", "E4B", 5.18),
    b("mlx-community/Ministral-3-8B-Instruct-2512-4bit", "182f003f01daa75f9de0f2c4d379722fd0bc1c61", "Ministral 3", "8B", 5.63),
    b("mlx-community/Qwen3.5-9B-4bit", "8b2b98c00a6b4d291155e4890773ca8f769aee53", "Qwen 3.5", "9B", 5.98),
    b("mlx-community/Ministral-3-14B-Instruct-2512-4bit", "95b6f345475c8c8c92b7959d02f4ad86d3ba8384", "Ministral 3", "14B", 8.46),
    b("mlx-community/Qwen3.5-27B-4bit", "45797d2985a12c55e6473686e9ea91b95e959553", "Qwen 3.5", "27B", 16.08),
    b("mlx-community/gemma-4-31b-it-4bit", "696d436c404745a59f30e4939a658162b0a9e57f", "Gemma 4", "31B", 18.44),
];

pub const ANSWER: Base = b("nicolasramos/Qwen3.8-9B-Distill-MLX-4bit-mtp", "5d029e010c2a1cecc50552be420527b21c0bee8d", "Qwen 3.8 Distill", "9B", 4.7);

pub fn answer_default(mac: &Mac) -> Option<&'static Base> {
    (mac.memory_gb >= 16.0).then_some(&ANSWER)
}

impl Base {
    pub fn training_gb(&self) -> f32 {
        self.download_gb * TRAINING_FACTOR
    }

    pub fn too_big_for_16gb(&self) -> bool {
        self.training_gb() > SMALL_MAC_LIMIT_GB
    }

    pub fn label(&self) -> String {
        if self.params.is_empty() || self.name.contains(self.params) { self.name.to_string() } else { format!("{} {}", self.name, self.params) }
    }
}

static EXTRA: Mutex<Vec<&'static Base>> = Mutex::new(Vec::new());

pub fn register(b: &'static Base) {
    if BASES.iter().any(|x| x.id == b.id) {
        return;
    }
    if let Ok(mut g) = EXTRA.lock()
        && !g.iter().any(|x| x.id == b.id)
    {
        g.push(b);
    }
}

pub fn extra() -> Vec<&'static Base> {
    EXTRA.lock().map(|g| g.clone()).unwrap_or_default()
}

pub fn estimate_gb(params: &str) -> f32 {
    params.trim_end_matches(['B', 'b']).parse::<f32>().map(|p| p * 0.6).unwrap_or(2.5)
}

pub fn base(id: &str) -> Option<&'static Base> {
    BASES.iter().find(|b| b.id == id).or_else(|| (ANSWER.id == id).then_some(&ANSWER)).or_else(|| extra().into_iter().find(|b| b.id == id))
}

pub fn draft_for(id: &str) -> Option<&'static Base> {
    let draft_id = match id {
        "mlx-community/gemma-4-31b-it-4bit" => "mlx-community/gemma-4-e2b-it-4bit",
        "mlx-community/Ministral-3-14B-Instruct-2512-4bit" => "mlx-community/Ministral-3-3B-Instruct-2512-4bit",
        _ => return None,
    };
    base(draft_id)
}

pub fn training_budget_gb(mac: &Mac) -> f32 {
    if mac.apple_silicon() { mac.memory_gb / 2.0 } else { 0.0 }
}

pub fn fits(base: &Base, mac: &Mac) -> bool {
    base.training_gb() <= training_budget_gb(mac)
}

pub fn batch_size_for(mac: &Mac) -> u32 {
    if mac.memory_gb >= 16.0 { 4 } else { 2 }
}

pub fn needs_grad_checkpoint(base: &Base, mac: &Mac) -> bool {
    mac.memory_gb < 16.0 || base.training_gb() > mac.memory_gb * 0.45
}

pub fn choices(mac: &Mac) -> Vec<&'static Base> {
    BASES.iter().chain(extra()).filter(|b| fits(b, mac)).collect()
}

pub fn recommended(mac: &Mac) -> Option<&'static Base> {
    let all = choices(mac);
    let roomy = all.iter().copied().filter(|b| b.download_gb <= mac.memory_gb * 0.12).max_by(|a, b| a.download_gb.total_cmp(&b.download_gb));
    roomy.or_else(|| all.into_iter().min_by(|a, b| a.download_gb.total_cmp(&b.download_gb)))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
}

impl Message {
    pub fn new(role: &str, content: &str) -> Message {
        Message { role: role.into(), content: content.into() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Example {
    pub id: String,
    pub messages: Vec<Message>,
}

impl Example {
    pub fn new(id: &str, system: Option<&str>, question: &str, answer: &str) -> Example {
        let mut messages = Vec::new();
        if let Some(s) = system {
            messages.push(Message::new("system", s));
        }
        messages.push(Message::new("user", question));
        messages.push(Message::new("assistant", answer));
        Example { id: id.into(), messages }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub hash: String,
    pub dir: PathBuf,
    pub train: u64,
    pub valid: u64,
    pub test: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub rank: u32,
    pub steps: u32,
    pub learning_rate: f64,
    pub seed: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { rank: 8, steps: 600, learning_rate: 1e-5, seed: SPLIT_SEED }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    #[default]
    Lora,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    #[default]
    ThisMac,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Waiting,
    Running,
    Done,
    Failed,
    Stopped,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Waiting => "Waiting",
            Status::Running => "Training",
            Status::Done => "Trained",
            Status::Failed => "Didn't finish",
            Status::Stopped => "Stopped",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    pub task: String,
    pub base: String,
    pub revision: String,
    pub data_hash: String,
    pub method: Method,
    pub settings: Settings,
    pub place: Place,
    pub adapter: PathBuf,
    pub status: Status,
    pub error: Option<String>,
    pub loss: Option<f32>,
    pub valid_loss: Option<f32>,
    pub started: u64,
    pub finished: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub step: u32,
    pub steps: u32,
    pub loss: Option<f32>,
    pub valid_loss: Option<f32>,
}

impl Progress {
    pub fn share(&self) -> f32 {
        if self.steps == 0 { 0.0 } else { (self.step as f32 / self.steps as f32).clamp(0.0, 1.0) }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub url: String,
    pub model: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub messages: Vec<Message>,
    pub expected: String,
    pub answer: String,
}

#[derive(Debug)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Training was stopped")
    }
}

impl std::error::Error for Stopped {}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn snapshot_hash(dir: &Path) -> Result<String> {
    let mut h = sha2::Sha256::new();
    for name in SNAPSHOT_FILES {
        let data = std::fs::read(dir.join(name)).with_context(|| format!("The training data is missing {name}"))?;
        h.update(format!("{name} {}\n", data.len()).as_bytes());
        h.update(&data);
    }
    Ok(hex(&h.finalize()))
}

pub fn training_root(data: &Path) -> PathBuf {
    data.join("training")
}

pub fn task_dir(root: &Path, task: &str) -> PathBuf {
    let slug: String = task.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let slug = slug.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
    let tag = &hex(&sha2::Sha256::digest(task.as_bytes()))[..8];
    root.join("tasks").join(if slug.is_empty() { tag.to_string() } else { format!("{slug}-{tag}") })
}

pub fn snapshots_dir(root: &Path, task: &str) -> PathBuf {
    task_dir(root, task).join("snapshots")
}

pub fn snapshot_dir(root: &Path, task: &str, hash: &str) -> PathBuf {
    snapshots_dir(root, task).join(hash)
}

pub fn run_dir(root: &Path, run: &Run) -> PathBuf {
    task_dir(root, &run.task).join("runs").join(&run.id)
}

pub fn new_run(root: &Path, task: &str, base: &Base, data_hash: &str, settings: Settings, at: u64) -> Run {
    let key = json!([task, base.id, base.revision, data_hash, settings, at]).to_string();
    let id = hex(&sha2::Sha256::digest(key.as_bytes()))[..12].to_string();
    let mut run = Run {
        id,
        task: task.into(),
        base: base.id.into(),
        revision: base.revision.into(),
        data_hash: data_hash.into(),
        method: Method::Lora,
        settings,
        place: Place::ThisMac,
        adapter: PathBuf::new(),
        status: Status::Waiting,
        error: None,
        loss: None,
        valid_loss: None,
        started: at,
        finished: None,
        resume: None,
    };
    run.adapter = run_dir(root, &run).join("adapter");
    run
}

pub fn carry_forward(root: &Path, previous: &Run, base: &Base, at: u64) -> Run {
    new_run(root, &previous.task, base, &previous.data_hash, previous.settings, at)
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn runs_path(root: &Path) -> PathBuf {
    root.join("runs.json")
}

pub fn load_runs(root: &Path) -> Vec<Run> {
    std::fs::read(runs_path(root)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn record(root: &Path, run: &Run) -> Result<()> {
    std::fs::create_dir_all(root)?;
    let path = runs_path(root);
    crate::store::locked(&path, || -> Result<()> {
        let mut runs = load_runs(root);
        match runs.iter_mut().find(|r| r.id == run.id) {
            Some(r) => *r = run.clone(),
            None => runs.push(run.clone()),
        }
        let staging = path.with_extension(format!("json.{}.new", std::process::id()));
        std::fs::write(&staging, serde_json::to_vec_pretty(&runs)?)?;
        std::fs::rename(&staging, &path)?;
        Ok(())
    })?
}

pub fn runs_for(root: &Path, task: &str) -> Vec<Run> {
    load_runs(root).into_iter().filter(|r| r.task == task).collect()
}

pub fn engine_dir(data: &Path) -> PathBuf {
    data.join("train-engine")
}

pub fn python(data: &Path) -> PathBuf {
    engine_dir(data).join("venv/bin/python")
}

fn marker(data: &Path) -> PathBuf {
    engine_dir(data).join("ready")
}

fn resources() -> PathBuf {
    let bundled = std::env::current_exe().ok().and_then(|exe| {
        let contents = exe.parent()?.parent()?.to_path_buf();
        let res = contents.join("Resources");
        (contents.file_name()? == "Contents" && res.join("tools/train_server.py").is_file()).then_some(res)
    });
    bundled.or_else(checkout).unwrap_or_default()
}

#[cfg(not(test))]
fn checkout() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().skip(1).take(5).find(|d| d.join("tools/train_server.py").is_file()).map(Path::to_path_buf)
}

#[cfg(test)]
fn checkout() -> Option<PathBuf> {
    Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")))
}

pub fn script() -> PathBuf {
    resources().join("tools/train_server.py")
}

pub fn installed(data: &Path) -> bool {
    marker(data).is_file() && python(data).is_file() && script().is_file()
}

pub fn find_uv(_home: &Path, data: &Path) -> Option<PathBuf> {
    let uv = engine_dir(data).join("uv");
    let pinned = std::fs::read_to_string(engine_dir(data).join("uv.version")).ok().is_some_and(|v| v.trim() == UV_VERSION);
    (uv.is_file() && pinned).then_some(uv)
}

pub const UV_VERSION: &str = "0.9.21";
const UV_SHA256: &str = "473977236ef8ac5937c80de08a3599cb6ed6021d0e015e10f88076767877a153";

fn uv_url() -> String {
    format!("https://github.com/astral-sh/uv/releases/download/{UV_VERSION}/uv-aarch64-apple-darwin.tar.gz")
}

fn requirements() -> PathBuf {
    resources().join("tools/train_requirements.txt")
}

fn run(cmd: &mut Command, what: &str) -> Result<()> {
    let out = cmd.stdin(Stdio::null()).output().with_context(|| format!("Couldn't start {what}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
        bail!("{what} failed{}", if last.is_empty() { String::new() } else { format!(": {last}") });
    }
    Ok(())
}

pub fn ensure_uv(data: &Path, progress: &dyn Fn(String)) -> Result<PathBuf> {
    let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_default();
    if let Some(uv) = find_uv(&home, data) {
        return Ok(uv);
    }
    let dir = engine_dir(data);
    std::fs::create_dir_all(&dir)?;
    progress("Getting the Python installer".into());
    let tarball = dir.join("uv.tar.gz");
    crate::setup::download(&uv_url(), &tarball, &|_| {})?;
    let got = hex(&sha2::Sha256::digest(std::fs::read(&tarball)?));
    if got != UV_SHA256 {
        std::fs::remove_file(&tarball).ok();
        bail!("The Python installer didn't match the expected copy, so slf didn't use it");
    }
    run(Command::new("/usr/bin/tar").arg("-xzf").arg(&tarball).arg("-C").arg(&dir).arg("--strip-components=1"), "Unpacking the Python installer")?;
    std::fs::remove_file(&tarball).ok();
    std::fs::write(dir.join("uv.version"), UV_VERSION)?;
    Ok(dir.join("uv"))
}

pub fn install(data: &Path, progress: &dyn Fn(String)) -> Result<()> {
    ensure!(std::env::consts::ARCH == "aarch64", "Training needs a Mac with an Apple chip");
    let dir = engine_dir(data);
    std::fs::create_dir_all(&dir)?;
    std::fs::remove_file(marker(data)).ok();
    let uv = ensure_uv(data, progress)?;
    progress("Setting up Python".into());
    run(Command::new(&uv).args(["venv", "--allow-existing", "--python", PYTHON_VERSION]).arg(dir.join("venv")), "Setting up Python")?;
    progress("Installing the training engine".into());
    run(Command::new(&uv).args(["pip", "install", "--require-hashes", "--python"]).arg(python(data)).arg("-r").arg(requirements()), "Installing the training engine")?;
    run(Command::new(python(data)).args(["-I", "-c", "import mlx_lm.lora, mlx_lm.server"]), "Checking the training engine")?;
    std::fs::write(marker(data), MLX_LM)?;
    ensure!(installed(data), "The training engine installed but won't start");
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Launch {
    pub python: PathBuf,
    pub script: PathBuf,
    pub home: PathBuf,
    pub downloads: bool,
    pub env: Vec<(String, String)>,
    pub gentle: bool,
}

pub static MAKING_ROOM: AtomicBool = AtomicBool::new(false);
pub static TRAINING: AtomicBool = AtomicBool::new(false);
pub static PAUSED_ONCE: AtomicBool = AtomicBool::new(false);
pub static RIGHT_AWAY: AtomicBool = AtomicBool::new(false);
static PLAIN: Mutex<Option<(String, String)>> = Mutex::new(None);

pub fn plain_model(url: &str, model: &str) -> String {
    PLAIN.lock().ok().and_then(|g| g.as_ref().filter(|(u, _)| u == url).map(|(_, p)| p.clone())).unwrap_or_else(|| model.to_string())
}

fn in_front() -> bool {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    unsafe {
        let ws: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if ws.is_null() {
            return false;
        }
        let app: *mut AnyObject = msg_send![ws, frontmostApplication];
        if app.is_null() {
            return false;
        }
        let pid: i32 = msg_send![app, processIdentifier];
        pid as u32 == std::process::id()
    }
}

fn make_room(pid: i32, alive: Arc<AtomicBool>) {
    unsafe { libc::setpriority(libc::PRIO_PROCESS, pid as libc::id_t, 10) };
    Command::new("/usr/bin/caffeinate").args(["-i", "-w", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok();
    std::thread::spawn(move || {
        let mut held = false;
        while alive.load(Ordering::SeqCst) {
            let busy = !RIGHT_AWAY.load(Ordering::SeqCst) && crate::schedule::idle_secs() < 60 && !in_front();
            if busy != held {
                unsafe { libc::kill(pid, if busy { libc::SIGSTOP } else { libc::SIGCONT }) };
                held = busy;
                MAKING_ROOM.store(busy, Ordering::SeqCst);
                if busy {
                    PAUSED_ONCE.store(true, Ordering::SeqCst);
                }
            }
            std::thread::sleep(Duration::from_millis(if RIGHT_AWAY.load(Ordering::SeqCst) || !held { 2000 } else { 500 }));
        }
        if held {
            unsafe { libc::kill(pid, libc::SIGCONT) };
        }
        MAKING_ROOM.store(false, Ordering::SeqCst);
    });
}

impl Launch {
    pub fn installed(data: &Path) -> Result<Launch> {
        ensure!(installed(data), "Set up training in Settings first");
        Ok(Launch { python: python(data), script: script(), home: engine_dir(data), downloads: false, env: Vec::new(), gentle: false })
    }

    pub fn gentle(mut self) -> Launch {
        self.gentle = true;
        self
    }

    pub fn with_downloads(mut self) -> Launch {
        self.downloads = true;
        self
    }

    pub fn models_dir(&self) -> PathBuf {
        self.home.join("models")
    }

    fn command(&self) -> Result<Command> {
        std::fs::create_dir_all(&self.home)?;
        let log = std::fs::OpenOptions::new().create(true).append(true).open(self.home.join("worker.log"))?;
        let mut cmd = Command::new(&self.python);
        cmd.arg(&self.script)
            .env("HF_HOME", self.models_dir())
            .env("HF_HUB_OFFLINE", if self.downloads { "0" } else { "1" })
            .env("HF_HUB_DISABLE_TELEMETRY", "1")
            .env("TOKENIZERS_PARALLELISM", "false")
            .env("PYTHONUNBUFFERED", "1")
            .envs(self.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(log));
        Ok(cmd)
    }
}

#[derive(Clone)]
pub struct Stopper {
    input: Arc<Mutex<Option<ChildStdin>>>,
    asked: Arc<AtomicBool>,
}

impl Stopper {
    pub fn stop(&self) {
        self.asked.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.input.lock()
            && let Some(input) = guard.as_mut()
        {
            writeln!(input, "{}", json!({ "job": "stop" })).ok();
            input.flush().ok();
        }
    }
}

pub struct Worker {
    child: Child,
    input: Arc<Mutex<Option<ChildStdin>>>,
    output: BufReader<ChildStdout>,
    asked: Arc<AtomicBool>,
    server: Option<i32>,
    alive: Arc<AtomicBool>,
    pub engine: String,
}

impl Worker {
    pub fn start(launch: &Launch) -> Result<Worker> {
        let mut child = launch.command()?.spawn().context("Couldn't start the training engine")?;
        let input = child.stdin.take().context("The training engine has no input")?;
        let output = BufReader::new(child.stdout.take().context("The training engine has no output")?);
        let mut worker = Worker { child, input: Arc::new(Mutex::new(Some(input))), output, asked: Arc::new(AtomicBool::new(false)), server: None, alive: Arc::new(AtomicBool::new(true)), engine: String::new() };
        if launch.gentle {
            make_room(worker.child.id() as i32, worker.alive.clone());
        }
        let first = worker.read()?;
        ensure!(first["ready"] == true, "The training engine didn't start");
        worker.engine = first["engine"].as_str().unwrap_or_default().to_string();
        Ok(worker)
    }

    pub fn stopper(&self) -> Stopper {
        Stopper { input: self.input.clone(), asked: self.asked.clone() }
    }

    fn read(&mut self) -> Result<Value> {
        let mut line = String::new();
        loop {
            line.clear();
            if self.output.read_line(&mut line)? == 0 {
                bail!("The training engine stopped");
            }
            if let Ok(v) = serde_json::from_str::<Value>(line.trim()) {
                return Ok(v);
            }
        }
    }

    fn send(&mut self, job: &Value) -> Result<()> {
        let mut guard = self.input.lock().map_err(|_| anyhow!("The training engine is busy"))?;
        let input = guard.as_mut().context("The training engine was closed")?;
        writeln!(input, "{job}")?;
        input.flush()?;
        Ok(())
    }

    pub fn stopping(&self) -> bool {
        self.asked.load(Ordering::SeqCst)
    }

    pub fn call(&mut self, job: Value, on_event: &mut dyn FnMut(&Value)) -> Result<Value> {
        let name = job["job"].as_str().unwrap_or_default().to_string();
        let stopping = |e: anyhow::Error, asked: bool| if asked && name != "stop" { anyhow::Error::from(Stopped) } else { e };
        if let Err(e) = self.send(&job) {
            return Err(stopping(e, self.stopping()));
        }
        loop {
            let reply = match self.read() {
                Ok(r) => r,
                Err(e) => return Err(stopping(e, self.stopping())),
            };
            if reply.get("event").is_some() {
                on_event(&reply);
                continue;
            }
            if reply["job"] == "stop" && name != "stop" {
                return Err(Stopped.into());
            }
            if reply.get("job").is_some_and(|j| j.as_str() != Some(name.as_str())) {
                bail!("The training engine answered a different job");
            }
            if reply["ok"] == true {
                return Ok(reply);
            }
            if reply["stopped"] == true {
                return Err(Stopped.into());
            }
            bail!("{}", reply["error"].as_str().unwrap_or("The training engine gave no answer"));
        }
    }

    pub fn prepare(&mut self, dir: &Path, examples: &[Example], seed: u64) -> Result<Snapshot> {
        let reply = self.call(json!({ "job": "prepare", "dir": dir, "examples": examples, "seed": seed, "test_share": TEST_SHARE, "valid_share": VALID_SHARE }), &mut |_| {})?;
        let snapshot: Snapshot = serde_json::from_value(reply)?;
        ensure!(snapshot_hash(&snapshot.dir)? == snapshot.hash, "The training data didn't match its fingerprint");
        Ok(snapshot)
    }

    pub fn transcribe(&mut self, audio: &Path, model: &str, hf_fallback: &str, language: Option<&str>, mode: &str) -> Result<String> {
        let reply = self.call(
            json!({
                "job": "transcribe",
                "audio": audio,
                "model": model,
                "hf_fallback": hf_fallback,
                "language": language.unwrap_or("auto"),
                "transcript_mode": mode,
            }),
            &mut |_| {},
        )?;
        Ok(reply["text"].as_str().unwrap_or_default().trim().to_string())
    }

    pub fn warmup_asr(&mut self, model: &str, hf_fallback: &str) -> Result<()> {
        let _ = self.call(json!({ "job": "warmup_asr", "model": model, "hf_fallback": hf_fallback }), &mut |_| {})?;
        Ok(())
    }

    pub fn fetch(&mut self, base: &Base, on_progress: &mut dyn FnMut(f32)) -> Result<PathBuf> {
        let reply = self.call(json!({ "job": "fetch", "base": base.id, "revision": base.revision }), &mut |v| {
            let (done, total) = (v["done"].as_f64().unwrap_or(0.0), v["total"].as_f64().unwrap_or(0.0));
            if total > 0.0 {
                on_progress((done / total).min(1.0) as f32);
            }
        })?;
        Ok(PathBuf::from(reply["path"].as_str().unwrap_or_default()))
    }

    pub fn train(&mut self, run: &mut Run, snapshot: &Path, on_progress: &mut dyn FnMut(Progress)) -> Result<()> {
        ensure!(run.method == Method::Lora && run.place == Place::ThisMac, "This run can't train on this Mac");
        run.status = Status::Running;
        run.error = None;
        let mac = crate::setup::hardware();
        let batch_size = batch_size_for(&mac);
        let grad_checkpoint = base(&run.base).is_none_or(|b| needs_grad_checkpoint(b, &mac));
        let job = json!({
            "job": "train",
            "base": run.base,
            "revision": run.revision,
            "data": snapshot,
            "hash": run.data_hash,
            "rank": run.settings.rank,
            "steps": run.settings.steps,
            "learning_rate": run.settings.learning_rate,
            "seed": run.settings.seed,
            "batch_size": batch_size,
            "grad_checkpoint": grad_checkpoint,
            "adapter": run.adapter,
            "resume": run.resume,
        });
        let mut last = Progress { steps: run.settings.steps, ..Default::default() };
        let result = self.call(job, &mut |v| {
            if let Ok(p) = serde_json::from_value::<Progress>(v.clone()) {
                last = p;
                on_progress(p);
            }
        });
        run.finished = Some(now().max(run.started));
        match result {
            Ok(_) if !run.adapter.join("adapters.safetensors").is_file() => {
                run.status = Status::Failed;
                run.error = Some("The training engine didn't save the trained weights".into());
                bail!("The training engine didn't save the trained weights")
            }
            Ok(reply) => {
                run.status = Status::Done;
                run.loss = reply["loss"].as_f64().map(|v| v as f32);
                run.valid_loss = reply["valid_loss"].as_f64().map(|v| v as f32);
                Ok(())
            }
            Err(e) => {
                run.loss = last.loss;
                run.valid_loss = last.valid_loss;
                if e.is::<Stopped>() {
                    run.status = Status::Stopped;
                } else {
                    run.status = Status::Failed;
                    run.error = Some(e.to_string());
                }
                Err(e)
            }
        }
    }

    pub fn evaluate(&mut self, run: &Run, snapshot: &Path, with_adapter: bool, max_tokens: u32, on_progress: &mut dyn FnMut(u64, u64)) -> Result<Vec<Answer>> {
        self.evaluate_some(run, snapshot, with_adapter, max_tokens, None, on_progress)
    }

    pub fn evaluate_some(&mut self, run: &Run, snapshot: &Path, with_adapter: bool, max_tokens: u32, limit: Option<u32>, on_progress: &mut dyn FnMut(u64, u64)) -> Result<Vec<Answer>> {
        let name = if with_adapter { "answers.jsonl" } else { "base-answers.jsonl" };
        let out = run.adapter.parent().map(|p| p.join(name)).context("The run has no folder")?;
        let adapter = with_adapter.then(|| run.adapter.clone());
        let reply = self.call(
            json!({ "job": "evaluate", "base": run.base, "revision": run.revision, "adapter": adapter, "data": snapshot, "hash": run.data_hash, "out": out, "max_tokens": max_tokens, "limit": limit }),
            &mut |v| on_progress(v["done"].as_u64().unwrap_or(0), v["total"].as_u64().unwrap_or(0)),
        )?;
        read_answers(Path::new(reply["answers"].as_str().unwrap_or_default()))
    }

    pub fn serve(&mut self, run: &Run, port: u16) -> Result<Endpoint> {
        self.serve_with_draft(run, port, None)
    }

    pub fn serve_with_draft(&mut self, run: &Run, port: u16, draft: Option<&Base>) -> Result<Endpoint> {
        let log = run.adapter.parent().filter(|d| !d.as_os_str().is_empty()).map(|d| d.join("server.log")).unwrap_or_else(|| std::env::temp_dir().join("slf-model-server.log"));
        note_log(&log);
        let mut req = json!({ "job": "serve", "base": run.base, "revision": run.revision, "adapter": run.adapter, "port": port, "log": log });
        if let Some(d) = draft {
            req["draft_base"] = json!(d.id);
            req["draft_revision"] = json!(d.revision);
        }
        let reply = self.call(req, &mut |_| {})?;
        self.server = reply["pid"].as_i64().map(|p| p as i32);
        let url: String = reply["url"].as_str().unwrap_or_default().into();
        crate::chat::remember_token(&url, reply["token"].as_str());
        if let Ok(mut g) = PLAIN.lock() {
            *g = reply["plain"].as_str().map(|p| (url.clone(), p.to_string()));
        }
        Ok(Endpoint { url, model: reply["model"].as_str().unwrap_or("default_model").into() })
    }

    pub fn stop(&mut self) -> Result<()> {
        self.asked.store(true, Ordering::SeqCst);
        self.call(json!({ "job": "stop" }), &mut |_| {})?;
        self.server = None;
        Ok(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        unsafe { libc::kill(self.child.id() as i32, libc::SIGCONT) };
        self.stopper().stop();
        if let Ok(mut guard) = self.input.lock() {
            guard.take();
        }
        let until = Instant::now() + Duration::from_secs(15);
        while Instant::now() < until {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.child.kill().ok();
        self.child.wait().ok();
        if let Some(pid) = self.server.filter(|p| *p > 0) {
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }
}

pub fn read_answers(path: &Path) -> Result<Vec<Answer>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("Couldn't read {}", path.display()))?;
    text.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).context("An answer line wasn't readable")).collect()
}

static SERVER_LOG: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn note_log(path: &Path) {
    if let Ok(mut g) = SERVER_LOG.lock() {
        *g = Some(path.to_path_buf());
    }
}

pub fn cause_file(data: &Path) -> PathBuf {
    data.join("model-errors.log")
}

pub fn keep_cause(data: &Path) {
    let Some(log) = SERVER_LOG.lock().ok().and_then(|g| g.clone()) else { return };
    let Ok(bytes) = std::fs::read(&log) else { return };
    let tail = String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(8000)..]).to_string();
    let when = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let path = cause_file(data);
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let kept: String = old.chars().rev().take(40000).collect::<Vec<_>>().into_iter().rev().collect();
    std::fs::write(&path, format!("{kept}\n==== model stopped at {when} ({}) ====\n{tail}\n", log.display())).ok();
}

pub fn free_port() -> Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Progress(Progress),
    Finished(Box<Run>),
}

pub struct Job {
    pub events: smol::channel::Receiver<Event>,
    stopper: Arc<Mutex<Option<Stopper>>>,
    stop_asked: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Job {
    pub fn stop(&self) {
        self.stop_asked.store(true, Ordering::SeqCst);
        if let Ok(guard) = self.stopper.lock()
            && let Some(s) = guard.as_ref()
        {
            s.stop();
        }
    }

    pub fn wait(mut self) {
        if let Some(t) = self.thread.take() {
            t.join().ok();
        }
    }
}

pub fn start(launch: Launch, root: PathBuf, mut run: Run) -> Job {
    let (tx, rx) = smol::channel::unbounded();
    let stopper: Arc<Mutex<Option<Stopper>>> = Arc::new(Mutex::new(None));
    let stop_asked = Arc::new(AtomicBool::new(false));
    let (slot, asked) = (stopper.clone(), stop_asked.clone());
    let thread = std::thread::spawn(move || {
        let outcome = (|| -> Result<()> {
            let mut worker = Worker::start(&launch)?;
            if let Ok(mut guard) = slot.lock() {
                *guard = Some(worker.stopper());
            }
            if asked.load(Ordering::SeqCst) {
                return Err(Stopped.into());
            }
            run.status = Status::Running;
            record(&root, &run)?;
            let snapshot = snapshot_dir(&root, &run.task, &run.data_hash);
            let sender = tx.clone();
            worker.train(&mut run, &snapshot, &mut |p| {
                sender.try_send(Event::Progress(p)).ok();
            })
        })();
        if let Err(e) = outcome
            && (run.status == Status::Waiting || run.status == Status::Running)
        {
            run.finished = Some(now().max(run.started));
            if e.is::<Stopped>() {
                run.status = Status::Stopped;
            } else {
                run.status = Status::Failed;
                run.error = Some(e.to_string());
            }
        }
        record(&root, &run).ok();
        tx.try_send(Event::Finished(Box::new(run))).ok();
    });
    Job { events: rx, stopper, stop_asked, thread: Some(thread) }
}

pub fn prepare_task(launch: &Launch, root: &Path, task: &str, examples: &[Example]) -> Result<Snapshot> {
    let mut worker = Worker::start(launch)?;
    worker.prepare(&snapshots_dir(root, task), examples, SPLIT_SEED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    fn mac(chip: &str, memory_gb: f32) -> Mac {
        Mac { chip: chip.into(), memory_gb, ..Default::default() }
    }

    fn scratch(name: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("slf-train-{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_python() -> PathBuf {
        if let Ok(p) = std::env::var("SLF_TEST_PYTHON") {
            return PathBuf::from(p);
        }
        let system = PathBuf::from("/usr/bin/python3");
        if system.is_file() { system } else { PathBuf::from("python3") }
    }

    fn fake(home: &Path) -> Launch {
        Launch {
            python: test_python(),
            script: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake_train_server.py"),
            home: home.to_path_buf(),
            downloads: false,
            env: Vec::new(),
            gentle: false,
        }
    }

    fn examples(n: usize) -> Vec<Example> {
        (0..n).map(|i| Example::new(&format!("call-{i}"), Some("Summarize the ticket."), &format!("Ticket {i}: the printer on floor {} is jammed.", i % 7), &format!("Printer jam, floor {}.", i % 7))).collect()
    }

    fn lines(path: &Path) -> Vec<String> {
        std::fs::read_to_string(path).unwrap().lines().map(str::to_string).collect()
    }

    #[test]
    fn a_16_gb_mac_sees_only_models_that_train_in_8_gb() {
        let m = mac("Apple M2", 16.0);
        assert_eq!(training_budget_gb(&m), 8.0);
        let list = choices(&m);
        assert!(!list.is_empty());
        assert!(list.iter().all(|b| b.training_gb() <= 8.0 && !b.too_big_for_16gb()));
        assert_eq!(recommended(&m).unwrap().id, "mlx-community/Qwen3.5-2B-4bit");
        assert!(base("mlx-community/gemma-4-e2b-it-4bit").unwrap().too_big_for_16gb());
        assert!(!list.iter().any(|b| b.id == "mlx-community/gemma-4-e2b-it-4bit"));
        let too_big: Vec<_> = BASES.iter().filter(|b| b.too_big_for_16gb()).map(|b| b.id).collect();
        assert_eq!(too_big.len(), BASES.len() - list.len());
    }

    #[test]
    fn bigger_macs_see_bigger_models_and_intel_sees_none() {
        assert_eq!(recommended(&mac("Apple M3 Max", 64.0)).unwrap().id, "mlx-community/Ministral-3-14B-Instruct-2512-4bit");
        assert_eq!(recommended(&mac("Apple M3 Ultra", 128.0)).unwrap().id, "mlx-community/gemma-4-31b-it-4bit");
        assert_eq!(choices(&mac("Apple M4 Max", 128.0)).len(), BASES.len());
        assert!(choices(&mac("Intel(R) Core(TM) i9", 64.0)).is_empty());
        assert_eq!(recommended(&mac("Apple M1", 2.0)), None);
        assert!(BASES.iter().all(|b| b.id.starts_with("mlx-community/") && b.id.contains("4bit") && b.revision.len() == 40));
        assert_eq!(base("mlx-community/Qwen3.5-9B-4bit").unwrap().label(), "Qwen 3.5 9B");
    }

    #[test]
    fn runs_say_where_and_how_they_trained() {
        let root = Path::new("/r");
        let b = base("mlx-community/Qwen3.5-2B-4bit").unwrap();
        let run = new_run(root, "Ticket summaries", b, "abc", Settings::default(), 1_000);
        assert_eq!(run, new_run(root, "Ticket summaries", b, "abc", Settings::default(), 1_000));
        assert_ne!(run.id, new_run(root, "Ticket summaries", b, "abd", Settings::default(), 1_000).id);
        assert_eq!(run.adapter, root.join("tasks").join(task_dir(root, "Ticket summaries").file_name().unwrap()).join("runs").join(&run.id).join("adapter"));
        let v = serde_json::to_value(&run).unwrap();
        assert_eq!((v["method"].as_str(), v["place"].as_str(), v["status"].as_str()), (Some("lora"), Some("this_mac"), Some("waiting")));
        assert_eq!(v["settings"], json!({ "rank": 8, "steps": 600, "learning_rate": 1e-5, "seed": 7 }));
        assert_eq!(serde_json::from_value::<Run>(v).unwrap(), run);
        assert!(task_dir(root, "Ticket summaries").ends_with(format!("ticket-summaries-{}", &hex(&sha2::Sha256::digest(b"Ticket summaries"))[..8])));
        assert_eq!(Status::Done.label(), "Trained");
        assert_eq!(Progress { step: 30, steps: 120, loss: None, valid_loss: None }.share(), 0.25);
        assert_eq!(Progress::default().share(), 0.0);
    }

    #[test]
    fn a_new_base_trains_on_the_same_data_snapshot() {
        let root = Path::new("/r");
        let first = new_run(root, "Ticket summaries", base("mlx-community/Qwen3.5-2B-4bit").unwrap(), "abc", Settings { rank: 16, steps: 200, learning_rate: 2e-5, seed: 3 }, 1_000);
        let next = carry_forward(root, &first, base("mlx-community/Qwen3.5-4B-4bit").unwrap(), 2_000);
        assert_eq!((next.task.as_str(), next.data_hash.as_str(), next.settings), (first.task.as_str(), first.data_hash.as_str(), first.settings));
        assert_eq!(next.base, "mlx-community/Qwen3.5-4B-4bit");
        assert_eq!(next.revision, "0e7ffd5c629ef7719d4cbc04069232580bfa9d9c");
        assert_ne!(next.id, first.id);
        assert_ne!(next.adapter, first.adapter);
    }

    #[test]
    fn runs_are_kept_and_updated_in_place() {
        let root = scratch("runs");
        assert!(load_runs(&root).is_empty());
        let b = base("mlx-community/Qwen3.5-2B-4bit").unwrap();
        let mut a = new_run(&root, "A", b, "h1", Settings::default(), 1);
        let other = new_run(&root, "B", b, "h2", Settings::default(), 2);
        record(&root, &a).unwrap();
        record(&root, &other).unwrap();
        a.status = Status::Done;
        a.loss = Some(0.5);
        record(&root, &a).unwrap();
        assert_eq!(load_runs(&root), vec![a.clone(), other]);
        assert_eq!(runs_for(&root, "A"), vec![a]);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn prepare_writes_chat_jsonl_with_a_frozen_test_split() {
        let home = scratch("prepare");
        let root = training_root(&home);
        let mut w = Worker::start(&fake(&home)).unwrap();
        assert_eq!(w.engine, "fake");
        let all = examples(60);
        let snap = w.prepare(&snapshots_dir(&root, "Tickets"), &all[..40], SPLIT_SEED).unwrap();
        assert_eq!(snap.dir, snapshot_dir(&root, "Tickets", &snap.hash));
        assert_eq!(snapshot_hash(&snap.dir).unwrap(), snap.hash);
        assert_eq!(snap.train + snap.valid + snap.test, 40);
        assert!(snap.test >= 1 && snap.valid >= 1 && snap.train > snap.test);
        let first = serde_json::from_str::<Value>(&lines(&snap.dir.join("train/train.jsonl"))[0]).unwrap();
        assert_eq!(first.as_object().unwrap().keys().collect::<Vec<_>>(), ["messages"]);
        assert_eq!(first["messages"].as_array().unwrap().iter().map(|m| m["role"].as_str().unwrap()).collect::<Vec<_>>(), ["system", "user", "assistant"]);
        let mut shuffled = all[..40].to_vec();
        shuffled.reverse();
        shuffled.push(all[3].clone());
        assert_eq!(w.prepare(&snapshots_dir(&root, "Tickets"), &shuffled, SPLIT_SEED).unwrap().hash, snap.hash);
        let grown = w.prepare(&snapshots_dir(&root, "Tickets"), &all, SPLIT_SEED).unwrap();
        assert_ne!(grown.hash, snap.hash);
        let test_before = lines(&snap.dir.join("test.jsonl"));
        let test_after = lines(&grown.dir.join("test.jsonl"));
        let train_after = lines(&grown.dir.join("train/train.jsonl"));
        assert!(test_before.iter().all(|l| test_after.contains(l) && !train_after.contains(l)));
        assert_ne!(w.prepare(&snapshots_dir(&root, "Tickets"), &all[..40], SPLIT_SEED + 1).unwrap().hash, snap.hash);
        drop(w);
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn prepare_refuses_bad_or_thin_data() {
        let home = scratch("thin");
        let mut w = Worker::start(&fake(&home)).unwrap();
        let dir = snapshots_dir(&home, "T");
        let few = w.prepare(&dir, &examples(9), SPLIT_SEED).unwrap_err().to_string();
        assert!(few.contains("at least 10"), "{few}");
        let mut doubled = examples(9);
        doubled.extend(examples(9));
        assert!(w.prepare(&dir, &doubled, SPLIT_SEED).unwrap_err().to_string().contains("This task has 9"));
        let mut bad = examples(12);
        bad[4].messages.pop();
        assert!(w.prepare(&dir, &bad, SPLIT_SEED).unwrap_err().to_string().contains("end with the answer"));
        let snap = w.prepare(&dir, &examples(10), SPLIT_SEED).unwrap();
        assert_eq!((snap.train + snap.valid + snap.test, snap.test >= 1, snap.valid >= 1), (10, true, true));
        assert!(w.call(json!({ "job": "dance" }), &mut |_| {}).unwrap_err().to_string().contains("Unknown job"));
        drop(w);
        std::fs::remove_dir_all(home).ok();
    }

    fn prepared(name: &str) -> (PathBuf, PathBuf, Snapshot) {
        let home = scratch(name);
        let root = training_root(&home);
        let snap = prepare_task(&fake(&home), &root, "Tickets", &examples(40)).unwrap();
        (home, root, snap)
    }

    #[test]
    fn training_streams_progress_and_records_the_run() {
        let (home, root, snap) = prepared("train");
        let settings = Settings { rank: 4, steps: 50, learning_rate: 2e-4, seed: 11 };
        let mut run = new_run(&root, "Tickets", base("mlx-community/Qwen3.5-0.8B-4bit").unwrap(), &snap.hash, settings, 5);
        let mut w = Worker::start(&fake(&home)).unwrap();
        let mut seen = Vec::new();
        w.train(&mut run, &snap.dir, &mut |p| seen.push(p)).unwrap();
        assert_eq!(run.status, Status::Done);
        assert_eq!(seen.first().unwrap().step, 0);
        assert_eq!(seen.last().unwrap().step, 50);
        assert!(seen.windows(2).all(|p| p[0].step <= p[1].step && p[1].steps == 50));
        assert_eq!(run.loss, seen.last().unwrap().loss);
        assert_eq!(run.valid_loss, seen.last().unwrap().valid_loss);
        assert!(run.loss.unwrap() < 2.0);
        assert!(run.adapter.join("adapters.safetensors").is_file());
        let config: Value = serde_json::from_slice(&std::fs::read(run.adapter.join("adapter_config.json")).unwrap()).unwrap();
        assert_eq!(config["lora_parameters"]["rank"], 4);
        assert_eq!((config["iters"].as_u64(), config["seed"].as_u64(), config["fine_tune_type"].as_str()), (Some(50), Some(11), Some("lora")));
        assert_eq!((config["learning_rate"].as_f64(), config["mask_prompt"].as_bool(), config["num_layers"].as_u64()), (Some(2e-4), Some(true), Some(16)));
        let expected_batch = snap.valid.min(batch_size_for(&crate::setup::hardware()) as u64);
        assert_eq!(config["batch_size"].as_u64(), Some(expected_batch));
        assert_eq!(PathBuf::from(config["data"].as_str().unwrap()), snap.dir.join("train"));
        record(&root, &run).unwrap();
        assert_eq!(load_runs(&root), vec![run]);
        drop(w);
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn training_refuses_changed_data_and_bad_settings() {
        let (home, root, snap) = prepared("changed");
        let b = base("mlx-community/Qwen3.5-0.8B-4bit").unwrap();
        let mut w = Worker::start(&fake(&home)).unwrap();
        let mut zero = new_run(&root, "Tickets", b, &snap.hash, Settings { steps: 0, ..Settings::default() }, 5);
        assert!(w.train(&mut zero, &snap.dir, &mut |_| {}).unwrap_err().to_string().contains("above zero"));
        assert_eq!(zero.status, Status::Failed);
        std::fs::write(snap.dir.join("test.jsonl"), "{}\n").unwrap();
        let mut run = new_run(&root, "Tickets", b, &snap.hash, Settings::default(), 5);
        let err = w.train(&mut run, &snap.dir, &mut |_| {}).unwrap_err().to_string();
        assert!(err.contains("changed since it was prepared"), "{err}");
        assert_eq!((run.status, run.error.as_deref()), (Status::Failed, Some(err.as_str())));
        assert!(!run.adapter.exists());
        drop(w);
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn a_new_base_retrains_on_the_carried_snapshot() {
        let (home, root, snap) = prepared("carry");
        let mut w = Worker::start(&fake(&home)).unwrap();
        let mut first = new_run(&root, "Tickets", base("mlx-community/Qwen3.5-0.8B-4bit").unwrap(), &snap.hash, Settings { steps: 20, ..Settings::default() }, 5);
        w.train(&mut first, &snap.dir, &mut |_| {}).unwrap();
        let mut next = carry_forward(&root, &first, base("mlx-community/Qwen3.5-2B-4bit").unwrap(), 6);
        let carried = snapshot_dir(&root, &next.task, &next.data_hash);
        assert_eq!(carried, snap.dir);
        w.train(&mut next, &carried, &mut |_| {}).unwrap();
        assert_eq!((next.status, next.data_hash.as_str()), (Status::Done, first.data_hash.as_str()));
        assert!(first.adapter.is_dir() && next.adapter.is_dir() && first.adapter != next.adapter);
        drop(w);
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn evaluation_answers_every_frozen_test_example() {
        let (home, root, snap) = prepared("eval");
        let mut w = Worker::start(&fake(&home)).unwrap();
        let mut run = new_run(&root, "Tickets", base("mlx-community/Qwen3.5-0.8B-4bit").unwrap(), &snap.hash, Settings { steps: 10, ..Settings::default() }, 5);
        w.train(&mut run, &snap.dir, &mut |_| {}).unwrap();
        let mut ticks = Vec::new();
        let tuned = w.evaluate(&run, &snap.dir, true, 64, &mut |d, t| ticks.push((d, t))).unwrap();
        assert_eq!(tuned.len() as u64, snap.test);
        assert_eq!(ticks.last(), Some(&(snap.test, snap.test)));
        assert!(tuned.iter().all(|a| a.answer.starts_with("adapter says: ") && a.messages.last().unwrap().role == "user" && !a.expected.is_empty()));
        let plain = w.evaluate(&run, &snap.dir, false, 64, &mut |_, _| {}).unwrap();
        assert!(plain.iter().all(|a| a.answer.starts_with("base says: ")));
        assert_eq!(plain.iter().map(|a| &a.expected).collect::<Vec<_>>(), tuned.iter().map(|a| &a.expected).collect::<Vec<_>>());
        assert!(run.adapter.parent().unwrap().join("answers.jsonl").is_file());
        drop(w);
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn serving_gives_an_openai_style_endpoint_until_stopped() {
        let (home, root, snap) = prepared("serve");
        let mut w = Worker::start(&fake(&home)).unwrap();
        let run = new_run(&root, "Tickets", base("mlx-community/Qwen3.5-0.8B-4bit").unwrap(), &snap.hash, Settings::default(), 5);
        let port = free_port().unwrap();
        let end = w.serve(&run, port).unwrap();
        assert_eq!(end, Endpoint { url: format!("http://127.0.0.1:{port}/v1"), model: "default_model".into() });
        let reply: Value = ureq::post(&format!("{}/chat/completions", end.url))
            .timeout(Duration::from_secs(5))
            .send_json(json!({ "model": end.model, "messages": [{ "role": "user", "content": "Ticket 9" }] }))
            .unwrap()
            .into_json()
            .unwrap();
        assert_eq!(reply["choices"][0]["message"]["content"], "Fake answer: Ticket 9");
        w.stop().unwrap();
        assert!(ureq::get(&format!("http://127.0.0.1:{port}/health")).timeout(Duration::from_secs(2)).call().is_err());
        assert!(w.call(json!({ "job": "prepare" }), &mut |_| {}).is_err());
        drop(w);
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn a_stop_sent_before_training_starts_counts_as_stopped() {
        let (home, root, snap) = prepared("early");
        let mut w = Worker::start(&fake(&home)).unwrap();
        let mut run = new_run(&root, "Tickets", base("mlx-community/Qwen3.5-0.8B-4bit").unwrap(), &snap.hash, Settings::default(), 5);
        w.stopper().stop();
        assert!(w.train(&mut run, &snap.dir, &mut |_| {}).unwrap_err().is::<Stopped>());
        assert_eq!((run.status, run.error.clone()), (Status::Stopped, None));
        assert!(w.train(&mut run, &snap.dir, &mut |_| {}).unwrap_err().is::<Stopped>());
        drop(w);
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn stopping_a_server_that_never_gets_ready_ends_it() {
        let (home, root, snap) = prepared("hang");
        let pidfile = home.join("server.pid");
        let mut launch = fake(&home);
        launch.env.push(("SLF_FAKE_HANG_PID".into(), pidfile.to_string_lossy().into()));
        let mut w = Worker::start(&launch).unwrap();
        let run = new_run(&root, "Tickets", base("mlx-community/Qwen3.5-0.8B-4bit").unwrap(), &snap.hash, Settings::default(), 5);
        let stopper = w.stopper();
        let watch = pidfile.clone();
        let poke = std::thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(20);
            while !watch.is_file() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            stopper.stop();
        });
        assert!(w.serve(&run, free_port().unwrap()).unwrap_err().is::<Stopped>());
        poke.join().unwrap();
        drop(w);
        let pid: i32 = std::fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn dropping_the_worker_stops_its_server() {
        let (home, root, snap) = prepared("drop");
        let mut w = Worker::start(&fake(&home)).unwrap();
        let run = new_run(&root, "Tickets", base("mlx-community/Qwen3.5-0.8B-4bit").unwrap(), &snap.hash, Settings::default(), 5);
        let port = free_port().unwrap();
        w.serve(&run, port).unwrap();
        drop(w);
        assert!(ureq::get(&format!("http://127.0.0.1:{port}/health")).timeout(Duration::from_secs(2)).call().is_err());
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn downloads_only_happen_when_asked_for() {
        let home = scratch("fetch");
        let b = base("mlx-community/Qwen3.5-0.8B-4bit").unwrap();
        let mut w = Worker::start(&fake(&home)).unwrap();
        assert!(w.fetch(b, &mut |_| {}).unwrap_err().to_string().contains("Downloads are turned off"));
        drop(w);
        let mut w = Worker::start(&fake(&home).with_downloads()).unwrap();
        let mut seen = Vec::new();
        assert_eq!(w.fetch(b, &mut |p| seen.push(p)).unwrap(), PathBuf::from("/fake/models/mlx-community/Qwen3.5-0.8B-4bit"));
        assert_eq!(seen.last(), Some(&1.0));
        drop(w);
        assert_eq!(fake(&home).models_dir(), home.join("models"));
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn a_background_job_reports_progress_then_the_finished_run() {
        let (home, root, snap) = prepared("job");
        let run = new_run(&root, "Tickets", base("mlx-community/Qwen3.5-0.8B-4bit").unwrap(), &snap.hash, Settings { steps: 30, ..Settings::default() }, 5);
        let job = start(fake(&home), root.clone(), run.clone());
        let mut progress = Vec::new();
        let finished = loop {
            match job.events.recv_blocking().unwrap() {
                Event::Progress(p) => progress.push(p),
                Event::Finished(r) => break *r,
            }
        };
        job.wait();
        assert_eq!(finished.status, Status::Done);
        assert_eq!(progress.last().unwrap().step, 30);
        assert_eq!(load_runs(&root), vec![finished]);
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn a_background_job_can_be_stopped_mid_training() {
        let (home, root, snap) = prepared("stop");
        let mut launch = fake(&home);
        launch.env.push(("SLF_FAKE_STEP_MS".into(), "2".into()));
        let run = new_run(&root, "Tickets", base("mlx-community/Qwen3.5-0.8B-4bit").unwrap(), &snap.hash, Settings { steps: 100_000, ..Settings::default() }, 5);
        let job = start(launch, root.clone(), run);
        let mut stopped_at = None;
        let finished = loop {
            match job.events.recv_blocking().unwrap() {
                Event::Progress(p) => {
                    if p.step > 0 && stopped_at.is_none() {
                        stopped_at = Some(p.step);
                        job.stop();
                    }
                }
                Event::Finished(r) => break *r,
            }
        };
        job.wait();
        assert_eq!(finished.status, Status::Stopped);
        assert!(finished.loss.is_some());
        assert!(finished.error.is_none());
        assert!(!finished.adapter.join("adapters.safetensors").exists());
        assert_eq!(load_runs(&root)[0].status, Status::Stopped);
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn a_job_that_cannot_start_is_recorded_as_failed() {
        let home = scratch("nostart");
        let root = training_root(&home);
        let mut launch = fake(&home);
        launch.script = home.join("missing.py");
        let run = new_run(&root, "Tickets", base("mlx-community/Qwen3.5-0.8B-4bit").unwrap(), "nohash", Settings::default(), 5);
        let job = start(launch, root.clone(), run);
        let finished = loop {
            if let Event::Finished(r) = job.events.recv_blocking().unwrap() {
                break *r;
            }
        };
        job.wait();
        assert_eq!(finished.status, Status::Failed);
        assert!(finished.error.is_some());
        assert_eq!(load_runs(&root)[0].status, Status::Failed);
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn the_engine_lives_in_the_data_folder_and_pins_mlx_lm() {
        let data = Path::new("/d");
        assert_eq!(python(data), PathBuf::from("/d/train-engine/venv/bin/python"));
        assert_eq!(training_root(data), PathBuf::from("/d/training"));
        assert!(!installed(&scratch("noengine")));
        assert!(Launch::installed(Path::new("/nowhere")).is_err());
        assert!(MLX_LM.starts_with("mlx-lm==") && MLX_LM.matches('.').count() == 2);
        assert!(script().ends_with("tools/train_server.py") && script().is_file());
        let root = scratch("uv");
        std::fs::create_dir_all(engine_dir(&root)).unwrap();
        std::fs::write(engine_dir(&root).join("uv"), b"").unwrap();
        assert_eq!(find_uv(&root.join("nohome"), &root), None);
        std::fs::write(engine_dir(&root).join("uv.version"), UV_VERSION).unwrap();
        assert_eq!(find_uv(&root.join("nohome"), &root), Some(engine_dir(&root).join("uv")));
        assert!(requirements().is_file());
        std::fs::remove_dir_all(root).ok();
    }
}
