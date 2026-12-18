use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slf::chat::{self, Turn};
use slf::train::{self, Endpoint, Launch, Worker};
use slf::voice;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Off,
    Starting,
    Ready(Endpoint, bool),
    Failed(String),
}

#[derive(Clone, Default)]
pub struct Model {
    pub state: Arc<Mutex<State>>,
    stop: Arc<Mutex<Option<smol::channel::Sender<()>>>>,
    last: Arc<Mutex<Option<(PathBuf, Option<String>)>>>,
}

static ASKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WANT_DRAFT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DRAFT_BROKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl Model {
    pub fn get(&self) -> State {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn set(&self, s: State) {
        if let Ok(mut g) = self.state.lock() {
            *g = s;
        }
    }

    pub fn asking(on: bool) {
        ASKING.store(on, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn is_asking() -> bool {
        ASKING.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn set_draft(on: bool) {
        WANT_DRAFT.store(on, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn want_draft() -> bool {
        WANT_DRAFT.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn revive(&self) -> bool {
        let Some((data, base)) = self.last.lock().ok().and_then(|g| g.clone()) else { return false };
        if super::prefs::Prefs::load(&data).answer != super::prefs::Answer::Own {
            return false;
        }
        slf::train::keep_cause(&data);
        DRAFT_BROKE.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Ok(g) = self.stop.lock()
            && let Some(tx) = g.as_ref()
        {
            tx.try_send(()).ok();
        }
        let until = Instant::now() + Duration::from_secs(25);
        while matches!(self.get(), State::Ready(..) | State::Starting) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
        self.set(State::Off);
        self.ensure(data, base);
        true
    }

    pub fn ensure(&self, data: PathBuf, base_id: Option<String>) {
        if let Ok(mut g) = self.last.lock() {
            *g = Some((data.clone(), base_id.clone()));
        }
        let prefs = super::prefs::Prefs::load(&data);
        for e in &prefs.extra_models {
            let p = std::path::Path::new(e);
            if let Some(f) = if p.is_dir() { slf::models::from_folder(p) } else { slf::models::from_name(e) } {
                train::register(slf::models::to_base(&f));
            }
        }
        let chosen = prefs.answer_model.clone();
        let splash_first = prefs.splash_first && chosen.is_none();
        let answer = prefs.answer;
        if answer == super::prefs::Answer::Own
            && matches!(self.get(), State::Ready(ref e, _) if slf::models::is_splash(&e.url))
            && !slf::models::splash_up()
        {
            self.set(State::Off);
        }
        if answer != super::prefs::Answer::Own {
            if matches!(self.get(), State::Ready(..) | State::Starting) {
                return;
            }
            self.set(State::Starting);
            let me = self.clone();
            std::thread::spawn(move || {
                let state = match answer {
                    super::prefs::Answer::Served { url, model, .. } => {
                        chat::remember_token(&url, None);
                        State::Ready(Endpoint { url, model }, false)
                    }
                    super::prefs::Answer::Key { provider, url, model } => match slf::models::load_key(provider.account()) {
                        Some(key) => {
                            chat::remember_token(&url, Some(&key));
                            State::Ready(Endpoint { url, model }, false)
                        }
                        None => State::Failed(format!("Your {} key isn't in the Keychain anymore. Add it again in Settings.", provider.name())),
                    },
                    super::prefs::Answer::Own => State::Off,
                };
                me.set(state);
            });
            return;
        }
        if matches!(self.get(), State::Starting | State::Ready(..)) || slf::train::TRAINING.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        self.set(State::Starting);
        let (tx, rx) = smol::channel::bounded::<()>(1);
        if let Ok(mut g) = self.stop.lock() {
            *g = Some(tx);
        }
        let me = self.clone();
        #[allow(dead_code)]
        enum Backend {
            Native(slf::llama::Server),
            Mlx(Worker),
        }
        std::thread::spawn(move || {
            if splash_first
                && let Some(s) = slf::models::scan_servers().into_iter().find(|s| s.app == slf::models::SPLASH)
            {
                chat::remember_token(&s.url, None);
                me.set(State::Ready(Endpoint { url: s.url, model: s.model }, false));
                return;
            }
            let started = (|| -> anyhow::Result<(Backend, Endpoint, bool)> {
                let mac = slf::setup::probe(&data);
                let picked = chosen.as_deref().and_then(train::base).filter(|b| train::installed(&data) && voice::downloaded(&train::engine_dir(&data).join("models"), b));
                let prefer_mlx = picked.is_some() || std::env::var("SLF_ENGINE").is_ok_and(|v| v.eq_ignore_ascii_case("mlx"));
                if !prefer_mlx
                    && let (Some(bin), Some(gguf)) = (slf::llama::binary(&data), slf::llama::find_local_gguf(&data, &mac))
                {
                    let log = data.join("llama/server.log");
                    train::note_log(&log);
                    let srv = slf::llama::Server::start(&bin, &gguf, train::free_port()?, mac.memory_gb, Some(&log))?;
                    let ep = srv.endpoint.clone();
                    return Ok((Backend::Native(srv), ep, true));
                }
                anyhow::ensure!(train::installed(&data), "slf is still getting its model ready. It finishes by itself; try again in a few minutes.");
                let launch = Launch::installed(&data)?;
                let root = train::training_root(&data);
                let big = voice::answer_base(&launch.models_dir(), &mac);
                let (run, trained) = match (voice::latest(&root), big) {
                    _ if picked.is_some() => (voice::plain_run(&root, picked.unwrap_or(&train::BASES[0])), true),
                    (Some(r), Some(b)) if train::base(&r.base).is_none_or(|rb| b.download_gb > rb.download_gb) => (voice::plain_run(&root, b), true),
                    (None, Some(b)) => (voice::plain_run(&root, b), true),
                    (Some(r), _) => (r, true),
                    (None, None) => {
                        let base = base_id.as_deref().and_then(train::base).filter(|b| voice::downloaded(&launch.models_dir(), b)).or_else(|| voice::pick_base(&mac).filter(|b| voice::downloaded(&launch.models_dir(), b))).ok_or_else(|| anyhow::anyhow!("Train slf once to set up the model on this Mac"))?;
                        (voice::plain_run(&root, base), false)
                    }
                };
                let draft = if Model::want_draft() && !DRAFT_BROKE.load(std::sync::atomic::Ordering::SeqCst) && mac.memory_gb >= 24.0 && std::env::var("SLF_NO_DRAFT").is_err() {
                    train::draft_for(&run.base).filter(|d| {
                        voice::downloaded(&launch.models_dir(), d)
                            && train::base(&run.base).is_some_and(|main| main.download_gb + d.download_gb + 1.5 <= mac.model_memory_gb())
                    })
                } else {
                    None
                };
                let mut worker = Worker::start(&launch)?;
                let endpoint = worker.serve_with_draft(&run, train::free_port()?, draft)?;
                Ok((Backend::Mlx(worker), endpoint, trained))
            })();
            match started {
                Ok((backend, endpoint, trained)) => {
                    me.set(State::Ready(endpoint.clone(), trained));
                    smol::block_on(rx.recv()).ok();
                    drop(backend);
                    if matches!(me.get(), State::Ready(ref e, _) if *e == endpoint) {
                        me.set(State::Off);
                    }
                }
                Err(e) => me.set(State::Failed(e.to_string())),
            }
        });
    }

    pub fn switch(&self) {
        if let Ok(g) = self.stop.lock()
            && let Some(tx) = g.as_ref()
        {
            tx.try_send(()).ok();
        }
        self.set(State::Off);
    }

    pub fn restart(&self) {
        if let Ok(g) = self.stop.lock()
            && let Some(tx) = g.as_ref()
        {
            tx.try_send(()).ok();
        }
        if let State::Failed(_) = self.get() {
            self.set(State::Off);
        }
    }

    pub fn wait(&self, limit: Duration) -> Result<(Endpoint, bool), String> {
        let until = Instant::now() + limit;
        loop {
            match self.get() {
                State::Ready(e, t) => return Ok((e, t)),
                State::Failed(e) => return Err(e),
                State::Off => return Err("Your model isn't running".into()),
                State::Starting if Instant::now() > until => return Err("Your model took too long to start".into()),
                State::Starting => std::thread::sleep(Duration::from_millis(250)),
            }
        }
    }
}

pub enum Gen {
    Piece(usize, String),
    Done(usize, Result<String, String>),
}

pub fn generate(model: &Model, turns: Vec<Turn>, versions: Vec<usize>, max_tokens: u32) -> smol::channel::Receiver<Gen> {
    generate_as(model, turns, versions, max_tokens, false)
}

pub fn generate_plain(model: &Model, turns: Vec<Turn>, max_tokens: u32) -> smol::channel::Receiver<Gen> {
    generate_as(model, turns, vec![0], max_tokens, true)
}

fn generate_as(model: &Model, turns: Vec<Turn>, versions: Vec<usize>, max_tokens: u32, plain: bool) -> smol::channel::Receiver<Gen> {
    let (tx, rx) = smol::channel::unbounded();
    let model = model.clone();
    std::thread::spawn(move || {
        let mut ready = model.wait(Duration::from_secs(240));
        for v in versions {
            let theirs = turns.iter().rev().find(|t| t.role == "user").map(|t| t.content.clone()).unwrap_or_default();
            let mut out = Err(String::new());
            for attempt in 0..3 {
                let (e, _) = match &ready {
                    Ok(r) => r.clone(),
                    Err(e) => {
                        out = Err(e.clone());
                        break;
                    }
                };
                let name = if plain { slf::train::plain_model(&e.url, &e.model) } else { e.model.clone() };
                let t = tx.clone();
                let mut text = String::new();
                out = chat::stream(&e.url, &name, &turns, v + attempt * 3, max_tokens, &mut |piece| {
                    text.push_str(piece);
                    t.try_send(Gen::Piece(v, chat::clean(&text))).ok();
                })
                .map(|s| chat::clean(&s))
                .map_err(|e| e.to_string());
                if out.is_err() && attempt == 0 {
                    if model.revive() {
                        ready = model.wait(Duration::from_secs(240));
                    } else {
                        std::thread::sleep(Duration::from_millis(600));
                    }
                    continue;
                }
                if plain || !out.as_ref().is_ok_and(|s| chat::copies(s, &theirs)) {
                    break;
                }
            }
            tx.try_send(Gen::Done(v, out)).ok();
        }
    });
    rx
}
