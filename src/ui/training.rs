use std::path::PathBuf;
use std::time::Instant;
use std::sync::{Arc, Mutex};

use slf::train::{self, Launch, Progress};
use slf::voice::{self, Pipeline, Plan, Step};
use slf::writing::{self, Kind, Piece};

pub enum Live {
    Say(String),
    Fetch(f32),
    Dataset { total: usize, train: u64 },
    Train(Progress),
    Check(u64, u64),
    Done(Option<String>),
}

#[derive(Default)]
pub struct Training {
    pub line: String,
    pub progress: Option<Progress>,
    pub fetch: Option<f32>,
    pub check: Option<(u64, u64)>,
    pub total_examples: usize,
    pub train_examples: u64,
    pub losses: Vec<f64>,
    pub error: Option<String>,
    pub running: bool,
    pub stop: Option<Arc<Mutex<Option<Pipeline>>>>,
    pub began: Option<(Instant, u32)>,
    pub planned: Option<(Instant, u64)>,
}

impl Training {
    pub fn share(&self) -> f32 {
        if let Some((d, t)) = self.check.filter(|(_, t)| *t > 0) {
            return d as f32 / t as f32;
        }
        if let Some(p) = &self.progress {
            return p.share();
        }
        self.fetch.unwrap_or(0.0)
    }

    pub fn headline(&self) -> String {
        if self.check.is_some() {
            return "Checking it sounds like you".into();
        }
        if self.progress.is_some() {
            return "Learning your style".into();
        }
        if self.fetch.is_some() {
            return "Downloading the base model".into();
        }
        "Getting ready".into()
    }

    pub fn left_secs(&self) -> Option<u64> {
        if let (Some(p), Some((t0, s0))) = (&self.progress, self.began)
            && p.step > s0 + 2
        {
            let per = t0.elapsed().as_secs_f64() / (p.step - s0) as f64;
            return Some((per * p.steps.saturating_sub(p.step) as f64) as u64 + 30);
        }
        self.planned.map(|(t0, total)| total.saturating_sub(t0.elapsed().as_secs()).max(60))
    }

    pub fn paused(&self) -> bool {
        self.progress.is_some() && slf::train::MAKING_ROOM.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn percent(&self) -> u32 {
        (self.share().clamp(0.0, 1.0) * 100.0).round() as u32
    }

    pub fn learned_examples(&self) -> usize {
        if self.total_examples == 0 {
            return 0;
        }
        if self.check.is_some() {
            return self.total_examples;
        }
        if let Some(p) = &self.progress {
            return ((p.share() * self.total_examples as f32).round() as usize).min(self.total_examples);
        }
        0
    }

    pub fn bar_title(&self) -> String {
        if !self.running {
            return String::new();
        }
        let pct = self.percent();
        if self.paused() {
            return format!("{pct}% · paused");
        }
        match self.left_secs() {
            Some(s) => {
                let m = s.div_ceil(60).max(1);
                let eta = if m < 60 { format!("{m}m") } else { format!("{}h {}m", m / 60, m % 60) };
                format!("{pct}% · {eta}")
            }
            None if self.progress.is_some() || self.fetch.is_some() || self.check.is_some() => format!("{pct}%"),
            None => "…".into(),
        }
    }

    pub fn step_line(&self) -> String {
        let pct = self.percent();
        if self.progress.is_some() && slf::train::MAKING_ROOM.load(std::sync::atomic::Ordering::SeqCst) {
            return format!("{pct}% · Paused while you use your Mac");
        }
        if let Some((d, t)) = self.check {
            return format!("{pct}% · Checking reply {d} of {t}");
        }
        if let Some(p) = &self.progress {
            if self.total_examples > 0 {
                return format!(
                    "{pct}% · {} of {} from your Mac · step {} of {}",
                    writing::count(self.learned_examples() as u64),
                    writing::count(self.total_examples as u64),
                    p.step,
                    p.steps
                );
            }
            return format!("{pct}% · Step {} of {}", p.step, p.steps);
        }
        if let Some(f) = self.fetch {
            return format!("{}%", (f * 100.0).round() as u32);
        }
        self.line.clone()
    }

    pub fn apply(&mut self, live: Live) {
        match live {
            Live::Say(s) => self.line = s,
            Live::Fetch(f) => self.fetch = Some(f.clamp(0.0, 1.0)),
            Live::Dataset { total, train } => {
                self.total_examples = total;
                self.train_examples = train;
            }
            Live::Train(p) => {
                if let Some(l) = p.loss
                    && self.progress.as_ref().is_none_or(|old| old.step != p.step || old.loss != p.loss)
                {
                    self.losses.push(l as f64);
                }
                if self.began.is_none() {
                    self.began = Some((Instant::now(), p.step));
                }
                self.progress = Some(p);
            }
            Live::Check(d, t) => self.check = Some((d, t)),
            Live::Done(err) => {
                self.running = false;
                self.error = err;
                self.stop = None;
            }
        }
    }
}

#[derive(Default)]
pub struct Setup {
    pub running: bool,
    pub line: String,
    pub fetch: Option<f32>,
    pub error: Option<String>,
    pub ok: bool,
    pub checked: Option<Instant>,
}

pub fn can_answer(data: &std::path::Path, base_id: Option<&str>) -> bool {
    if slf::llama::ready(data) {
        return true;
    }
    if !train::installed(data) {
        return false;
    }
    let mac = slf::setup::hardware();
    let models = train::engine_dir(data).join("models");
    voice::answer_base(&models, &mac).is_some()
        || voice::latest(&train::training_root(data)).is_some()
        || base_id.and_then(train::base).is_some_and(|b| voice::downloaded(&models, b))
        || voice::pick_base(&mac).is_some_and(|b| voice::downloaded(&models, b))
}

pub fn prepare(data: PathBuf, base_id: Option<String>, exact: Option<&'static train::Base>) -> smol::channel::Receiver<Live> {
    let (tx, rx) = smol::channel::unbounded();
    std::thread::spawn(move || {
        let send = |l: Live| {
            tx.try_send(l).ok();
        };
        let result = (|| -> anyhow::Result<()> {
            if !train::installed(&data) {
                send(Live::Say("Installing what slf needs to think on this Mac".into()));
                train::install(&data, &|s| send(Live::Say(s)))?;
            }
            if exact.is_none() && can_answer(&data, base_id.as_deref()) {
                return Ok(());
            }
            let mac = slf::setup::probe(&data);
            let launch = Launch::installed(&data)?;
            let chosen = base_id.as_deref().and_then(train::base).filter(|b| train::fits(b, &mac));
            let best = voice::pick_base(&mac);
            let base = match (exact, chosen, best) {
                (Some(e), _, _) => e,
                _ if train::answer_default(&mac).is_some() => train::answer_default(&mac).unwrap_or(&train::ANSWER),
                (None, Some(c), Some(b)) if c.download_gb >= b.download_gb => c,
                (None, c, b) => b.or(c).ok_or_else(|| anyhow::anyhow!("This Mac doesn't have enough memory to run a model"))?,
            };
            if voice::downloaded(&launch.models_dir(), base) {
                return Ok(());
            }
            send(Live::Say(format!("{} · {:.1} GB", base.label(), base.download_gb)));
            send(Live::Fetch(0.0));
            let mut worker = train::Worker::start(&launch.with_downloads())?;
            worker.fetch(base, &mut |p| send(Live::Fetch(p)))?;
            Ok(())
        })();
        send(Live::Done(result.err().map(|e| e.to_string())));
    });
    rx
}

pub fn examples(data: &std::path::Path) -> Vec<slf::train::Example> {
    let all = writing::all_pieces(data);
    let pairs: Vec<(Kind, Vec<Piece>)> = all.into_iter().map(|(s, p)| (s.kind, p)).collect();
    voice::examples(&pairs, &voice::edits(data), &voice::forgotten(data))
}

pub fn start(data: PathBuf, base_id: Option<String>) -> (smol::channel::Receiver<Live>, Arc<Mutex<Option<Pipeline>>>) {
    let (tx, rx) = smol::channel::unbounded();
    let slot: Arc<Mutex<Option<Pipeline>>> = Arc::new(Mutex::new(None));
    let held = slot.clone();
    train::TRAINING.store(true, std::sync::atomic::Ordering::SeqCst);
    train::RIGHT_AWAY.store(true, std::sync::atomic::Ordering::SeqCst);
    std::thread::spawn(move || {
        let send = |l: Live| {
            tx.try_send(l).ok();
        };
        let result = (|| -> anyhow::Result<()> {
            if !train::installed(&data) {
                train::install(&data, &|s| send(Live::Say(s)))?;
            }
            let mac = slf::setup::probe(&data);
            let base = base_id.as_deref().and_then(train::base).filter(|b| train::fits(b, &mac)).or_else(|| voice::pick_base(&mac)).ok_or_else(|| anyhow::anyhow!("This Mac doesn't have enough memory to train a model"))?;
            let mut launch = Launch::installed(&data)?.gentle();
            if !voice::downloaded(&launch.models_dir(), base) {
                launch = launch.with_downloads();
            }
            let root = train::training_root(&data);
            train::PAUSED_ONCE.store(false, std::sync::atomic::Ordering::SeqCst);
            let all = examples(&data);
            let chars = slf::estimate::chars_per_example(&all);
            let mut first: Option<(Instant, u32)> = None;
            let mut last_step = 0u32;
            let plan = Plan { examples: all, base, settings: slf::store::Settings::load(&data).training(), parent: voice::latest(&root).map(|r| r.id) };
            let pipeline = voice::start(launch, root, plan, Box::new(|say: &dyn Fn(String)| {
                slf::ollama::free_memory(say);
            }));
            let events = pipeline.events.clone();
            if let Ok(mut g) = held.lock() {
                *g = Some(pipeline);
            }
            while let Ok(step) = smol::block_on(events.recv()) {
                match step {
                    Step::Say(s) => send(Live::Say(s)),
                    Step::Fetch(f) => send(Live::Fetch(f)),
                    Step::Dataset { total, train, .. } => send(Live::Dataset { total, train }),
                    Step::Train(p) => {
                        if first.is_none() {
                            first = Some((Instant::now(), p.step));
                        }
                        last_step = p.step;
                        send(Live::Train(p))
                    }
                    Step::Check { done, total } => send(Live::Check(done, total)),
                    Step::Finished(o) => {
                        if let Some(e) = o.error {
                            anyhow::bail!(e);
                        }
                        if let Some((t0, s0)) = first
                            && last_step > s0 + 5
                            && !train::PAUSED_ONCE.load(std::sync::atomic::Ordering::SeqCst)
                        {
                            slf::estimate::record(&data, base, chars, t0.elapsed().as_secs_f64() / (last_step - s0) as f64);
                        }
                        break;
                    }
                }
            }
            Ok(())
        })();
        if let Ok(mut g) = held.lock()
            && let Some(p) = g.take()
        {
            p.wait();
        }
        train::TRAINING.store(false, std::sync::atomic::Ordering::SeqCst);
        send(Live::Done(result.err().map(|e| e.to_string())));
    });
    (rx, slot)
}

pub fn stop(slot: &Arc<Mutex<Option<Pipeline>>>) {
    if let Ok(g) = slot.lock()
        && let Some(p) = g.as_ref()
    {
        p.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn training_lines_follow_the_phase() {
        let mut t = Training { running: true, ..Default::default() };
        assert_eq!(t.headline(), "Getting ready");
        t.apply(Live::Fetch(0.5));
        assert_eq!(t.step_line(), "50%");
        t.apply(Live::Train(Progress { step: 252, steps: 600, loss: Some(2.0), valid_loss: None }));
        t.apply(Live::Train(Progress { step: 252, steps: 600, loss: Some(2.0), valid_loss: None }));
        assert_eq!(t.losses, vec![2.0]);
        assert_eq!(t.step_line(), "Step 252 of 600");
        assert_eq!(t.headline(), "Learning your style");
        t.apply(Live::Check(2, 10));
        assert!((t.share() - 0.2).abs() < 1e-6);
        t.apply(Live::Done(None));
        assert!(!t.running);
    }
}
