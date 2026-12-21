use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{AnyElement, ClickEvent, Context, FontWeight, div, prelude::*, px};

use slf::catalog::{AREAS, Catalog, Dated, Doc};
use slf::reader::{self, Cards};

use slf::insights::{self, Insights};

use super::chart::{self, Line};
use super::parts;
use super::theme::p;
use super::{Page, Slf, page_frame, things};

fn tile(big: String, label: &str, note: String) -> gpui::Div {
    let p = p();
    parts::card()
        .flex_1()
        .min_w(px(150.))
        .p(px(16.))
        .gap(px(4.))
        .child(div().text_size(px(24.)).line_height(px(30.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(big))
        .child(div().font_weight(FontWeight::MEDIUM).child(label.to_string()))
        .child(parts::small(note))
}

fn stat(big: String, label: &str) -> gpui::Div {
    let p = p();
    div().flex().items_baseline().gap(px(7.)).child(div().text_size(px(16.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(big)).child(div().text_size(px(13.)).text_color(p.soft).child(label.to_string()))
}

fn section(title: &str, note: String) -> gpui::Div {
    let p = p();
    div().flex().flex_col().gap(px(14.)).pt(px(22.)).border_t_1().border_color(p.row).child(div().flex().items_baseline().gap(px(12.)).child(div().flex_1().text_size(px(16.)).font_weight(FontWeight::MEDIUM).child(title.to_string())).child(parts::faint(note)))
}

fn habit(share: f32, text: String) -> gpui::Div {
    let p = p();
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .child(div().w(px(46.)).flex_none().text_size(px(16.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(insights::percent(share)))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(div().child(text)).child(parts::meter(share, 4.)))
}

fn chip(text: String) -> gpui::Div {
    let p = p();
    div().px(px(10.)).py(px(5.)).rounded(px(7.)).border_1().border_color(p.line).text_size(px(13.)).child(text)
}

fn axis(labels: &[&str]) -> gpui::Div {
    let mut row = div().flex().justify_between();
    for l in labels {
        row = row.child(parts::faint(l.to_string()));
    }
    row
}

fn first_day(days: &[(u64, [u32; 3])]) -> String {
    days.iter().map(|(d, _)| *d).min().map(|d| slf::apple::local_day(d * 86_400)).unwrap_or_default()
}

fn hours_takeaway(i: &Insights) -> String {
    match (insights::peak_window(&i.hours), insights::quiet_hour(&i.hours)) {
        (Some((from, to)), Some(quiet)) => format!("You write most between {} and {}, and least around {}.", insights::hour_label(from), insights::hour_label(to), insights::hour_label(quiet)),
        _ => "Nothing dated yet.".into(),
    }
}

pub struct Knows {
    pub catalog: Arc<Catalog>,
    pub cards: Cards,
    pub loaded: bool,
    pub loaded_total: usize,
    pub loading: bool,
    pub tab: usize,
    pub choosing: bool,
    pub year: Option<i32>,
    pub group: Option<String>,
    pub open: Option<String>,
    pub held: bool,
    pub tag: Option<&'static str>,
    pub series: Option<String>,
    pub query: String,
    pub indexing: bool,
    pub indexed: usize,
    pub tags: Arc<std::collections::BTreeMap<String, Vec<&'static str>>>,
    pub ahead: Arc<Vec<((i32, u32, u32), String, String, String)>>,
    pub rollups: Arc<Vec<slf::rollup::Group>>,
    pub spends: Arc<Vec<slf::spend::CurrencySummary>>,
    pub spend_currency: usize,
    pub spend_monthly: bool,
    pub running: Option<String>,
    pub error: Option<String>,
    pub stop: Arc<AtomicBool>,
    pub events: Option<Arc<Vec<slf::days::Event>>>,
    pub todos: Option<Arc<Vec<slf::days::Reminder>>>,
    pub days_busy: bool,
}

impl Knows {
    pub fn load(data: &std::path::Path) -> Knows {
        Knows { catalog: Arc::new(Catalog::default()), cards: reader::load(data), loaded: false, loaded_total: 0, loading: false, tab: 0, choosing: false, year: None, group: None, open: None, held: false, tag: None, series: None, query: String::new(), indexing: false, indexed: 0, tags: Arc::new(Default::default()), ahead: Arc::new(Vec::new()), rollups: Arc::new(Vec::new()), spends: Arc::new(Vec::new()), spend_currency: 0, spend_monthly: false, running: None, error: None, stop: Arc::new(AtomicBool::new(false)), events: None, todos: None, days_busy: false }
    }

    pub fn read(&self) -> usize {
        self.catalog.docs.iter().filter(|d| self.cards.contains_key(&d.file)).count()
    }
}

enum Step {
    Say(String),
    Cards(Box<Cards>),
    Fail(String),
    End,
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn when(d: &Doc) -> String {
    let month = d.month.and_then(|m| MONTHS.get(m as usize - 1).copied());
    match (d.dated, d.day, month) {
        (Dated::Added, _, Some(m)) => format!("Saved {m}"),
        (Dated::Added, _, None) => "Saved".into(),
        (_, Some(day), Some(m)) => format!("{day} {m}"),
        (_, None, Some(m)) => m.to_string(),
        _ => d.period.clone().unwrap_or_default(),
    }
}

fn dates_in(line: &str) -> Vec<(i32, u32, u32)> {
    let mut out = Vec::new();
    let words: Vec<&str> = line.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()).collect();
    for (i, w) in words.iter().enumerate() {
        let core = w.trim_matches(|c: char| !c.is_alphanumeric());
        let bits: Vec<&str> = core.split(['/', '-', '.']).collect();
        if bits.len() == 3 {
            let month_name = MONTHS.iter().position(|m| bits[1].to_lowercase().starts_with(&m.to_lowercase())).map(|n| n as u32 + 1);
            if let (Ok(a), Some(m), Ok(c)) = (bits[0].parse::<u32>(), bits[1].parse::<u32>().ok().or(month_name), bits[2].parse::<i32>()) {
                if bits[0].len() == 4 && (1..=12).contains(&m) && (1..=31).contains(&(c as u32)) {
                    out.push((a as i32, m, c as u32));
                } else if (1..=31).contains(&a) && (1..=12).contains(&m) && (1990..=2100).contains(&c) {
                    out.push((c, m, a));
                }
            }
        }
        if let Some(m) = MONTHS.iter().position(|m| core.len() >= 3 && core.to_lowercase().starts_with(&m.to_lowercase())).map(|n| n as u32 + 1) {
            let day = i.checked_sub(1).and_then(|k| words[k].trim_matches(|c: char| !c.is_ascii_digit()).parse::<u32>().ok()).or_else(|| words.get(i + 1).and_then(|n| n.trim_matches(|c: char| !c.is_ascii_digit()).parse::<u32>().ok())).filter(|d| (1..=31).contains(d));
            let year = words.iter().skip(i + 1).take(2).find_map(|n| n.trim_matches(|c: char| !c.is_ascii_digit()).parse::<i32>().ok().filter(|y| (1990..=2100).contains(y)));
            if let (Some(d), Some(y)) = (day, year) {
                out.push((y, m, d));
            }
        }
    }
    out
}

pub fn today() -> (i32, u32, u32) {
    let t = slf::train::now() as libc::time_t;
    let mut out: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut out) };
    (out.tm_year + 1900, out.tm_mon as u32 + 1, out.tm_mday as u32)
}

const AHEAD: [&str; 12] = ["expir", "valid", "until", "renew", "due", "period", " to ", "matur", "ends", "end date", "term", "deadline"];

pub fn reveal(file: &str) {
    std::process::Command::new("/usr/bin/open").arg("-R").arg(file).spawn().ok();
}

fn ignore_button(id: impl Into<gpui::ElementId>) -> gpui::Stateful<gpui::Div> {
    let p = p();
    div().id(id).flex_none().px(px(10.)).py(px(4.)).rounded(px(8.)).border_1().border_color(p.line).text_size(px(12.)).text_color(p.soft).cursor_pointer().hover(move |s| s.text_color(p.text).bg(p.hover)).child("Not mine")
}

impl Slf {
    pub fn leave_out_of_life(&mut self, file: String, cx: &mut Context<Self>) {
        if !self.prefs.life_ignored.contains(&file) {
            self.prefs.life_ignored.push(file);
            self.prefs.save(&self.data);
        }
        self.note_cards();
        cx.notify();
    }

    pub fn label_doc(&mut self, file: &str, cx: &mut Context<Self>) {
        let text = self.label_input.read(cx).text().split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        if text.is_empty() {
            return;
        }
        if let Some(gone) = self.prefs.doc_unlabels.get_mut(file) {
            gone.retain(|g| !g.eq_ignore_ascii_case(&text));
        }
        let list = self.prefs.doc_labels.entry(file.to_string()).or_default();
        if !list.contains(&text) {
            list.push(text);
        }
        self.prefs.save(&self.data);
        self.label_input.update(cx, |i, cx| i.set_text("", cx));
        self.note_cards();
        cx.notify();
    }

    pub fn unlabel(&mut self, file: &str, label: &str, cx: &mut Context<Self>) {
        let mine = self.prefs.doc_labels.get(file).is_some_and(|l| l.iter().any(|x| x == label));
        if let Some(list) = self.prefs.doc_labels.get_mut(file) {
            list.retain(|l| l != label);
            if list.is_empty() {
                self.prefs.doc_labels.remove(file);
            }
        }
        if !mine {
            let gone = self.prefs.doc_unlabels.entry(file.to_string()).or_default();
            if !gone.iter().any(|g| g == label) {
                gone.push(label.to_string());
            }
        }
        self.prefs.save(&self.data);
        self.note_cards();
        cx.notify();
    }

    pub fn bring_back_to_life(&mut self, cx: &mut Context<Self>) {
        self.prefs.life_ignored.clear();
        self.prefs.save(&self.data);
        self.note_cards();
        cx.notify();
    }

    pub fn note_cards(&mut self) {
        let now = today();
        let mut ahead = Vec::new();
        let ignored: std::collections::BTreeSet<&str> = self.prefs.life_ignored.iter().map(String::as_str).collect();
        let mut kept = (*self.knows.catalog).clone();
        kept.docs.retain(|d| !ignored.contains(d.file.as_str()));
        for d in &kept.docs {
            if let Some(card) = self.knows.cards.get(&d.file) {
                for line in &card.lines {
                    let low = format!(" {} ", line.to_lowercase());
                    if AHEAD.iter().any(|w| low.contains(w)) {
                        if let Some(date) = dates_in(line).into_iter().filter(|x| *x > now).max() {
                            ahead.push((date, line.clone(), d.title.clone(), d.file.clone()));
                        }
                    }
                }
            }
        }
        ahead.sort();
        ahead.dedup_by(|a, b| a.1 == b.1);
        let mut tagged: std::collections::BTreeMap<String, Vec<&'static str>> = self.knows.catalog.docs.iter().map(|d| (d.file.clone(), slf::catalog::tags(d, self.knows.cards.get(&d.file).map(|c| c.what.as_str()).unwrap_or_default()))).filter(|(_, t)| !t.is_empty()).collect();
        for (file, labels) in &self.prefs.doc_labels {
            let list = tagged.entry(file.clone()).or_default();
            for l in labels.iter().rev().filter_map(|l| slf::catalog::keep_label(l)) {
                list.retain(|t| *t != l);
                list.insert(0, l);
            }
        }
        for (file, gone) in &self.prefs.doc_unlabels {
            if let Some(list) = tagged.get_mut(file) {
                list.retain(|t| !gone.iter().any(|g| g.eq_ignore_ascii_case(t)));
            }
        }
        let tags: Arc<std::collections::BTreeMap<String, Vec<&'static str>>> = Arc::new(tagged);
        super::ask::share_docs(&self.knows.catalog, &tags);
        self.knows.tags = tags;
        self.knows.ahead = Arc::new(ahead);
        self.knows.rollups = Arc::new(slf::rollup::build(&kept, &self.knows.cards));
        self.knows.spends = Arc::new(slf::spend::build(&kept, &self.knows.cards));
        let all_read = !self.knows.catalog.docs.is_empty() && self.knows.read() >= self.knows.catalog.docs.len();
        super::model::Model::set_draft(all_read && self.knows.running.is_none());
        self.notify_upcoming();
    }

    fn notify_upcoming(&self) {
        if super::offscreen() {
            return;
        }
        let now = today();
        let stamp = format!("{}-{:02}-{:02}", now.0, now.1, now.2);
        let mark = self.data.join("notified-day");
        if std::fs::read_to_string(&mark).ok().as_deref() == Some(stamp.as_str()) {
            return;
        }
        let urgent: Vec<_> = self
            .knows
            .ahead
            .iter()
            .filter_map(|(date, line, title, _)| {
                let days = slf::rollup::days_between(now, *date);
                (days <= 14).then_some((days, line.as_str(), title.as_str()))
            })
            .collect();
        if urgent.is_empty() {
            return;
        }
        let _ = std::fs::write(&mark, &stamp);
        if urgent.len() == 1 {
            let (days, line, title) = urgent[0];
            super::notify::post(
                &format!("Coming up ({})", slf::rollup::due_label(days)),
                &format!("{title}: {line}"),
            );
        } else {
            let first = urgent[0];
            super::notify::post(
                &format!("{} renewals coming up", urgent.len()),
                &format!("{} ({}) and {} more in Life.", first.2, slf::rollup::due_label(first.0), urgent.len() - 1),
            );
        }
    }

    pub fn ensure_docs(&mut self, cx: &mut Context<Self>) {
        if self.knows.running.is_none() {
            self.knows.cards = reader::load(&self.data);
            self.note_cards();
        }
        let total = self.snap.total();
        if self.knows.loaded && !self.knows.loading && self.knows.loaded_total != total {
            self.knows.loaded = false;
        }
        if self.knows.loading || self.knows.loaded {
            return;
        }
        self.knows.loading = true;
        self.knows.loaded_total = total;
        let data = self.data.clone();
        let (tx, rx) = smol::channel::bounded::<Catalog>(1);
        std::thread::Builder::new()
            .name("slf-catalog".into())
            .spawn(move || {
                let counts: Vec<(String, usize)> = slf::writing::sources(&data).into_iter().map(|s| (s.id, s.count)).collect();
                let sig = slf::fts::sig_for_counts(&counts);
                let cat = slf::catalog::load_cached(&data, &sig).unwrap_or_else(|| {
                    let all = slf::writing::pieces_of(&data, &[slf::writing::Kind::Notes]);
                    let built = slf::catalog::build(&all, &std::env::var("HOME").unwrap_or_default());
                    slf::catalog::save_cached(&data, &sig, &built);
                    built
                });
                tx.try_send(cat).ok();
            })
            .ok();
        cx.spawn(async move |this, cx| {
            if let Ok(c) = rx.recv().await {
                this.update(cx, |app, cx| {
                    app.knows.catalog = Arc::new(c);
                    app.knows.loaded = true;
                    app.knows.loading = false;
                    app.note_cards();
                    app.ensure_index(cx);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    pub fn read_now(&mut self, cx: &mut Context<Self>) {
        if self.knows.running.is_some() || self.training.running {
            return;
        }
        if self.prefs.answer.leaves_mac() {
            self.knows.error = Some("slf reads your documents only with a model on this Mac, and never sends them to an outside service to be read. Pick a model on this Mac in Settings to read the rest.".into());
            cx.notify();
            return;
        }
        let has_external = self.prefs.answer != super::prefs::Answer::Own;
        if !has_external && !slf::llama::ready(&self.data) && !slf::train::installed(&self.data) {
            self.knows.error = Some("slf is still getting its model ready. Reading starts by itself when it is done.".into());
            cx.notify();
            return;
        }
        self.knows.running = Some("Starting your model…".into());
        self.knows.error = None;
        self.knows.stop = Arc::new(AtomicBool::new(false));
        super::model::Model::set_draft(false);
        self.model.ensure(self.data.clone(), self.prefs.base.clone());
        let (m, data, stop, catalog) = (self.model.clone(), self.data.clone(), self.knows.stop.clone(), self.knows.catalog.clone());
        let (tx, rx) = smol::channel::unbounded::<Step>();
        std::thread::Builder::new()
            .name("slf-reader".into())
            .spawn(move || {
                let (e, _) = match m.wait(std::time::Duration::from_secs(300)) {
                    Ok(ready) => ready,
                    Err(e) => {
                        tx.try_send(Step::Fail(e)).ok();
                        tx.try_send(Step::End).ok();
                        return;
                    }
                };
                tx.try_send(Step::Say("Loading document text…".into())).ok();
                let name = slf::train::plain_model(&e.url, &e.model);
                let all = slf::writing::all_pieces(&data);
                let mut text: std::collections::BTreeMap<&str, String> = std::collections::BTreeMap::new();
                for (_, pieces) in &all {
                    for piece in pieces {
                        if let Some(f) = piece.file.as_deref() {
                            let t = text.entry(f).or_default();
                            if t.len() < 6000 {
                                t.push_str(&piece.text);
                                t.push('\n');
                            }
                        }
                    }
                }
                let mut cards = reader::load(&data);
                let same: std::collections::BTreeMap<String, reader::Card> = cards.values().map(|c| (c.print.clone(), c.clone())).collect();
                let mut docs: Vec<&Doc> = catalog.docs.iter().collect();
                docs.sort_by_key(|d| reader::priority(d));
                let total = docs.len();
                let mut pending = reader::Cards::new();
                let mut by_print: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
                let mut jobs: Vec<(Doc, String, String, Vec<String>)> = Vec::new();
                let mut already = 0usize;
                for d in docs {
                    let body = text.get(d.file.as_str()).cloned().unwrap_or_default();
                    let print = slf::writing::fingerprint(&body);
                    if cards.get(&d.file).is_some_and(|c| c.print == print) {
                        already += 1;
                        continue;
                    }
                    if let Some(c) = same.get(&print) {
                        cards.insert(d.file.clone(), c.clone());
                        pending.insert(d.file.clone(), c.clone());
                        already += 1;
                        continue;
                    }
                    if let Some(&idx) = by_print.get(&print) {
                        jobs[idx].3.push(d.file.clone());
                    } else {
                        by_print.insert(print.clone(), jobs.len());
                        jobs.push((d.clone(), body, print, Vec::new()));
                    }
                }
                if !pending.is_empty() {
                    if let Ok(merged) = reader::merge_and_save(&data, &pending) {
                        cards = merged;
                        tx.try_send(Step::Cards(Box::new(cards.clone()))).ok();
                    }
                    pending.clear();
                }
                let queue = std::sync::Mutex::new(std::collections::VecDeque::from(jobs));
                struct State {
                    pending: reader::Cards,
                    done: usize,
                    fresh: usize,
                    failed: usize,
                }
                let state = std::sync::Mutex::new(State { pending, done: already, fresh: 0, failed: 0 });
                let abort = AtomicBool::new(false);
                let max_workers = reader::concurrency(slf::setup::hardware().memory_gb);
                let active_limit = std::sync::atomic::AtomicUsize::new(reader::effective_concurrency(&slf::setup::probe(&data)));
                let last_power = std::sync::Mutex::new(std::time::Instant::now());
                let ask = |turns: Vec<slf::chat::Turn>, max: u32| slf::chat::complete_batch(&e.url, &name, &turns, max);
                std::thread::scope(|s| {
                    for worker_id in 0..max_workers {
                        let (data, stop, abort, tx, queue, state, ask, active_limit, last_power) = (&data, &stop, &abort, &tx, &queue, &state, &ask, &active_limit, &last_power);
                        s.spawn(move || loop {
                            if let Ok(mut lp) = last_power.try_lock()
                                && lp.elapsed() >= std::time::Duration::from_secs(30)
                            {
                                *lp = std::time::Instant::now();
                                let lim = reader::effective_concurrency(&slf::setup::probe(&data));
                                active_limit.store(lim, Ordering::SeqCst);
                            }
                            let mut waited = 0;
                            while !stop.load(Ordering::SeqCst) && !abort.load(Ordering::SeqCst) {
                                let lim = active_limit.load(Ordering::SeqCst);
                                if lim == 0 {
                                    if worker_id == 0 {
                                        tx.try_send(Step::Say("Paused in Low Power Mode".into())).ok();
                                    }
                                    std::thread::sleep(std::time::Duration::from_secs(5));
                                    if let Ok(mut lp) = last_power.try_lock() {
                                        *lp = std::time::Instant::now();
                                        active_limit.store(reader::effective_concurrency(&slf::setup::probe(&data)), Ordering::SeqCst);
                                    }
                                    continue;
                                }
                                if worker_id >= lim {
                                    if queue.lock().map(|q| q.is_empty()).unwrap_or(true) {
                                        break;
                                    }
                                    std::thread::sleep(std::time::Duration::from_secs(2));
                                    continue;
                                }
                                if super::model::Model::is_asking() && waited < 600 {
                                    std::thread::sleep(std::time::Duration::from_millis(200));
                                    waited += 1;
                                    continue;
                                }
                                break;
                            }
                            if stop.load(Ordering::SeqCst) || abort.load(Ordering::SeqCst) {
                                break;
                            }
                            let Some((doc, body, _print, extras)) = queue.lock().ok().and_then(|mut q| q.pop_front()) else {
                                break;
                            };
                            let shown = state.lock().map(|st| (st.done + 1).min(total)).unwrap_or(total);
                            tx.try_send(Step::Say(format!("Reading {} of {}: {}", slf::writing::count(shown as u64), slf::writing::count(total as u64), slf::writing::clip(&doc.title, 50)))).ok();
                            let card = match reader::read(&doc, &body, slf::train::now(), &ask).or_else(|_| {
                                if stop.load(Ordering::SeqCst) || abort.load(Ordering::SeqCst) {
                                    return Err(anyhow::anyhow!("stopped"));
                                }
                                std::thread::sleep(std::time::Duration::from_secs(3));
                                reader::read(&doc, &body, slf::train::now(), &ask)
                            }) {
                                Ok(c) => c,
                                Err(_) if stop.load(Ordering::SeqCst) || abort.load(Ordering::SeqCst) => break,
                                Err(err) => {
                                    if let Ok(mut st) = state.lock() {
                                        st.failed += 1;
                                        if st.failed >= 3 && !abort.swap(true, Ordering::SeqCst) {
                                            tx.try_send(Step::Fail(err.to_string())).ok();
                                        }
                                    }
                                    continue;
                                }
                            };
                            let flush = if let Ok(mut st) = state.lock() {
                                st.failed = 0;
                                st.pending.insert(doc.file.clone(), card.clone());
                                st.done += 1;
                                for f in extras {
                                    st.pending.insert(f, card.clone());
                                    st.done += 1;
                                }
                                st.fresh += 1;
                                if st.fresh % 5 == 0 { Some(std::mem::take(&mut st.pending)) } else { None }
                            } else {
                                None
                            };
                            if let Some(batch) = flush
                                && let Ok(merged) = reader::merge_and_save(&data, &batch)
                            {
                                tx.try_send(Step::Cards(Box::new(merged))).ok();
                            }
                        });
                    }
                });
                let rest = state.into_inner().map(|st| st.pending).unwrap_or_default();
                if !rest.is_empty() {
                    reader::merge_and_save(&data, &rest).ok();
                }
                let final_cards = reader::prune(&data).unwrap_or_else(|_| reader::load(&data));
                tx.try_send(Step::Cards(Box::new(final_cards))).ok();
                tx.try_send(Step::End).ok();
            })
            .ok();
        cx.spawn(async move |this, cx| {
            while let Ok(step) = rx.recv().await {
                let end = matches!(step, Step::End);
                this.update(cx, |app, cx| {
                    match step {
                        Step::Say(s) => app.knows.running = Some(s),
                        Step::Cards(c) => {
                            app.knows.cards = *c;
                            app.note_cards();
                            app.ensure_index(cx);
                        }
                        Step::Fail(e) => app.knows.error = Some(format!("slf had to stop: {e}")),
                        Step::End => app.knows.running = None,
                    }
                    cx.notify();
                })
                .ok();
                if end {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub fn ahead_count(&self) -> usize {
        self.knows.ahead.len()
    }

    pub fn coming_card(&self, limit: usize, cx: &mut Context<Self>) -> gpui::Div {
        let p = p();
        let now = today();
        let ahead = self.knows.ahead.clone();
        let soon = ahead.iter().filter(|(d, ..)| slf::rollup::days_between(now, *d) <= 90).count();
        let subtitle = if soon > 0 { format!("{soon} in the next 90 days") } else { "Renewals & deadlines found in your files".into() };
        let mut coming = section("Coming up", subtitle).gap(px(12.));
        if ahead.is_empty() {
            coming = coming.child(parts::small("None found yet. They show up here as slf reads policies, passports, contracts and bills."));
        }
        for (n, (date, line, title, file)) in ahead.iter().take(limit).enumerate() {
            let file = file.clone();
            let ignore_file = file.clone();
            let ask_q = format!("Tell me the details and renewal dates for {title}");
            let days = slf::rollup::days_between(now, *date);
            let urgent = days <= 90;
            coming = coming.child(
                div()
                    .id(("ahead", n))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .when(n > 0, |x| x.pt(px(10.)).border_t_1().border_color(p.row))
                    .child(
                        div()
                            .id(("ahead-open", n))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .gap(px(14.))
                            .cursor_pointer()
                            .child(
                                div()
                                    .w(px(104.))
                                    .flex_none()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(div().font_weight(FontWeight::MEDIUM).text_color(if urgent { p.text } else { p.soft }).child(format!("{} {} {}", date.2, MONTHS[date.1 as usize - 1], date.0)))
                                    .child(parts::faint(slf::rollup::due_label(days))),
                            )
                            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.)).child(div().line_height(px(20.)).child(line.clone())).child(parts::faint(title.clone())))
                            .on_click(move |_: &ClickEvent, _, _| reveal(&file)),
                    )
                    .child(
                        div()
                            .id(("ahead-ask", n))
                            .flex_none()
                            .text_size(px(13.))
                            .text_color(p.faint)
                            .cursor_pointer()
                            .hover(move |s| s.text_color(p.accent))
                            .child("Ask")
                            .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.ask_example(&ask_q, cx))),
                    )
                    .child({
                        let file = ignore_file.clone();
                        ignore_button(("ahead-ignore", n)).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.leave_out_of_life(file.clone(), cx)))
                    }),
            );
        }
        coming
    }

    pub fn rollups_card(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let groups = self.knows.rollups.clone();
        if groups.is_empty() {
            return None;
        }
        let p = p();
        let mut row = div().flex().flex_wrap().items_baseline().gap_x(px(26.)).gap_y(px(8.));
        for (i, g) in groups.iter().enumerate() {
            let q = g.question;
            row = row.child(
                div()
                    .id(("rollup", i))
                    .flex()
                    .items_baseline()
                    .gap(px(7.))
                    .cursor_pointer()
                    .hover(move |s| s.text_color(p.accent))
                    .child(div().font_weight(FontWeight::MEDIUM).child(g.title))
                    .child(parts::faint(slf::writing::count(g.items.len() as u64)))
                    .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.ask_example(q, cx))),
            );
        }
        Some(row)
    }

    pub fn latest_card(&self, limit: usize, cx: &mut Context<Self>) -> gpui::Div {
        let p = p();
        let c = self.knows.catalog.clone();
        let mut card = parts::card().p(px(18.)).gap(px(12.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().flex_1().text_size(px(16.)).font_weight(FontWeight::MEDIUM).child("Your latest documents"))
                .child(parts::small_button(parts::quiet("all-docs", "See every year")).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Documents, cx)))),
        );
        let mut shown = 0;
        for d in c.docs.iter().filter(|d| d.dated != Dated::Added && !d.private) {
            let what = self.knows.cards.get(&d.file).map(|k| k.what.clone()).filter(|w| !w.is_empty());
            let named = match (&d.party, &d.what) {
                (Some(party), Some(kind)) => format!("{party}: {kind}"),
                _ => d.title.clone(),
            };
            let file = d.file.clone();
            card = card.child(
                div()
                    .id(("latest", shown))
                    .flex()
                    .gap(px(14.))
                    .when(shown > 0, |x| x.pt(px(10.)).border_t_1().border_color(p.row))
                    .cursor_pointer()
                    .child(div().w(px(96.)).flex_none().text_color(p.soft).child(format!("{} {}", when(d), d.year)))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.)).child(div().font_weight(FontWeight::MEDIUM).child(slf::writing::clip(&named, 80))).children(what.map(|w| div().text_color(p.soft).line_height(px(20.)).child(slf::writing::clip(&w, 150)))))
                    .on_click(move |_: &ClickEvent, _, _| reveal(&file)),
            );
            shown += 1;
            if shown == limit {
                break;
            }
        }
        if shown == 0 {
            card = card.child(parts::small(if self.knows.loaded { "No dated documents yet." } else { "Sorting your documents." }));
        }
        card
    }

    fn areas(&self) -> Vec<(&'static str, &'static str, usize)> {
        AREAS.iter().map(|(id, title)| (*id, *title, self.knows.catalog.docs.iter().filter(|d| d.area == *id).count())).filter(|(_, _, n)| *n > 0).collect()
    }

    fn reader_row(&mut self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let total = self.knows.catalog.docs.len();
        let read = self.knows.read();
        let left = total.saturating_sub(read);
        if total == 0 || (left == 0 && self.knows.running.is_none()) {
            return None;
        }
        let read_pct = if total > 0 { ((read as f64 / total as f64) * 100.0).round() as u32 } else { 0 };
        let row = div().flex().items_center().gap(px(12.));
        Some(match &self.knows.running {
            Some(line) => row
                .child(parts::small_button(parts::ghost("read-stop", "Pause")).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                    app.knows.stop.store(true, Ordering::SeqCst);
                    app.knows.held = true;
                    app.knows.running = Some("Pausing after this document".into());
                    cx.notify();
                })))
                .child(div().w(px(120.)).child(parts::meter(read as f32 / total.max(1) as f32, 4.)))
                .child(parts::soft(format!("{read_pct}% learned · {line}"))),
            None => row
                .child(if read == 0 { parts::primary("read-go", "Read my documents") } else { parts::ghost("read-go", "Resume reading") }.on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                    app.knows.held = false;
                    app.read_now(cx);
                })))
                .child(div().w(px(120.)).child(parts::meter(read as f32 / total.max(1) as f32, 4.)))
                .child(parts::small(format!("{read_pct}% learned ({} of {} Mac documents read locally).", slf::writing::count(read as u64), slf::writing::count(total as u64)))),
        })
    }

    pub fn insights_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let kinds: [(usize, &'static str, &'static str); 4] = [(1, "spending", "Spending"), (2, "writing", "Writing habits"), (3, "calendar", "Calendar"), (4, "todos", "To-dos")];
        let hidden = self.prefs.life_hidden.clone();
        let mut tab = self.knows.tab.min(4);
        if kinds.iter().any(|(n, id, _)| *n == tab && hidden.iter().any(|h| h == id)) {
            tab = 0;
        }
        let mut segs = vec![parts::segment("life-overview", "Overview", tab == 0).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
            app.knows.tab = 0;
            cx.notify();
        }))];
        for (n, id, name) in kinds {
            if hidden.iter().any(|h| h == id) {
                continue;
            }
            segs.push(parts::segment(("life-tab", n), name, tab == n).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                app.knows.tab = n;
                match n {
                    3 => app.load_days(slf::days::Kind::Calendar, false, cx),
                    4 => app.load_days(slf::days::Kind::Reminders, false, cx),
                    _ => {}
                }
                cx.notify();
            })));
        }
        let choosing = self.knows.choosing;
        let tabs = div().flex().items_center().gap(px(8.)).child(parts::segmented(segs)).child(parts::quiet("life-choose", if choosing { "Done" } else { "Choose" }).text_size(px(13.)).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
            app.knows.choosing = !app.knows.choosing;
            cx.notify();
        })));
        let chooser = choosing.then(|| {
            let mut row = div().flex().flex_wrap().items_center().gap(px(8.)).child(parts::soft("Show on this page:"));
            for (n, id, name) in kinds {
                let on = !hidden.iter().any(|h| h == id);
                row = row.child(
                    div()
                        .id(("life-kind", n))
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(7.))
                        .border_1()
                        .cursor_pointer()
                        .map(|d| if on { d.bg(p.tint_strong).border_color(p.accent).text_color(p.text) } else { d.border_color(p.line).text_color(p.soft) })
                        .child(name)
                        .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                            if on {
                                app.prefs.life_hidden.push(id.to_string());
                            } else {
                                app.prefs.life_hidden.retain(|h| h != id);
                            }
                            app.prefs.save(&app.data);
                            cx.notify();
                        })),
                );
            }
            row
        });
        let hour = slf::insights::local_hour_and_weekday(slf::train::now()).0;
        let hello = match hour {
            5..=11 => "Good morning",
            12..=16 => "Good afternoon",
            17..=23 => "Good evening",
            _ => "Up late",
        };
        let first = slf::profile::owner_name().and_then(|n| n.split_whitespace().next().map(str::to_string));
        let heading = match first {
            Some(name) => format!("{hello}, {name}"),
            None => "Your life at a glance".to_string(),
        };
        let empty = self.snap.sources.is_empty() && self.knows.catalog.docs.is_empty();
        let quick_start = empty.then(|| {
            parts::card()
                .p(px(22.))
                .gap(px(14.))
                .border_color(p.accent)
                .child(div().flex().flex_col().gap(px(4.)).child(parts::heading("Connect your files to populate Life")).child(parts::soft("Once you add a folder or Mail & Messages, slf automatically tracks upcoming renewals, organizes key accounts (vehicles, insurance, IDs, contracts), and maps your writing habits — all locally on this Mac.")))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(10.))
                        .child(parts::primary("life-add-folder", "Add a folder").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                            app.turn_on(super::reading::Spot::Folders, cx);
                        })))
                        .child(parts::ghost("life-whole-mac", "Read my whole Mac").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                            app.queue_read(super::reading::Spot::Folders, slf::sources::Pick::Folder(slf::writing::home()), cx);
                        })))
                        .child(parts::quiet("life-settings", "Connect Mail & Messages").on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Settings, cx)))),
                )
        });
        let body: Option<AnyElement> = if tab == 3 {
            Some(self.calendar_view(cx))
        } else if tab == 4 {
            Some(self.todos_view(cx))
        } else if empty {
            None
        } else if !self.knows.loaded {
            Some(parts::soft("Organizing your documents…").into_any_element())
        } else if tab == 0 {
            Some(self.about_you(cx))
        } else if tab == 1 {
            Some(self.spending_view(cx))
        } else {
            Some(self.writing_insights(cx))
        };
        let n_out = self.prefs.life_ignored.len();
        let left_out = (n_out > 0).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(parts::faint(format!("You marked {} {} as not yours, so {} left out of this page.", n_out, if n_out == 1 { "file" } else { "files" }, if n_out == 1 { "it is" } else { "they are" })))
                .child(parts::quiet("life-bring-back", "Bring back").text_size(px(13.)).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.bring_back_to_life(cx))))
        });
        let read = self.knows.read();
        let waiting_note = (!empty && self.knows.loaded)
            .then(|| {
                if self.knows.catalog.docs.is_empty() {
                    Some("slf hasn't found any documents yet. Add a folder in Settings and this page fills in by itself.")
                } else if read == 0 && self.knows.running.is_some() {
                    Some("slf is reading your documents now. This page fills in by itself as it goes; nothing for you to do.")
                } else if read == 0 {
                    Some("slf hasn't read your documents yet, so there is nothing to show. Press Read my documents to start.")
                } else {
                    None
                }
            })
            .flatten()
            .map(parts::soft);
        page_frame(
            div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .justify_between()
                        .gap(px(16.))
                        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(parts::hero(heading)).child(parts::lead("What is coming up and what keeps repeating, from your own files.")))
                        .child(tabs),
                )
                .children(chooser)
                .children(quick_start.filter(|_| tab < 3))
                .children(self.rollups_card(cx).filter(|_| tab < 3))
                .children(self.reader_row(cx).filter(|_| tab < 3))
                .children(self.knows.error.clone().map(parts::soft).filter(|_| tab < 3))
                .children(waiting_note.filter(|_| tab < 3))
                .children(body)
                .children(left_out),
        )
        .into_any_element()
    }

    pub fn load_days(&mut self, kind: slf::days::Kind, ask: bool, cx: &mut Context<Self>) {
        use slf::days::{Access, Kind};
        if self.knows.days_busy {
            return;
        }
        let access = slf::days::access(kind);
        if access == Access::Blocked || (access == Access::NotAsked && !ask) {
            return;
        }
        self.knows.days_busy = true;
        let (tx, rx) = smol::channel::bounded(1);
        std::thread::spawn(move || {
            let ok = access == Access::Allowed || slf::days::ask(kind);
            let now = slf::train::now();
            let got = match (ok, kind) {
                (false, _) => (None, None),
                (true, Kind::Calendar) => (Some(slf::days::events(now.saturating_sub(3600), now + 30 * 86400)), None),
                (true, Kind::Reminders) => (None, Some(slf::days::reminders())),
            };
            tx.try_send(got).ok();
        });
        cx.spawn(async move |this, cx| {
            let got = rx.recv().await.unwrap_or((None, None));
            this.update(cx, |app, cx| {
                app.knows.days_busy = false;
                if let Some(e) = got.0 {
                    app.knows.events = Some(Arc::new(e));
                }
                if let Some(t) = got.1 {
                    app.knows.todos = Some(Arc::new(t));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn days_gate(&self, kind: slf::days::Kind, cx: &mut Context<Self>) -> Option<AnyElement> {
        use slf::days::{Access, Kind};
        let (what, app_name, id) = match kind {
            Kind::Calendar => ("your next 30 days", "Calendar", "calendar"),
            Kind::Reminders => ("your open to-dos", "Reminders", "todos"),
        };
        match slf::days::access(kind) {
            Access::Allowed => None,
            Access::NotAsked => Some(
                parts::card()
                    .p(px(22.))
                    .gap(px(14.))
                    .child(div().flex().flex_col().gap(px(4.)).child(parts::heading(format!("Show {what} here"))).child(parts::soft(format!("slf reads {app_name} on this Mac and shows it on this page. Nothing leaves your Mac. macOS will ask you once."))))
                    .child(div().flex().child(parts::primary(("days-allow", id.len()), format!("Show my {}", if kind == Kind::Calendar { "calendar" } else { "to-dos" })).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.load_days(kind, true, cx)))))
                    .into_any_element(),
            ),
            Access::Blocked => Some(
                parts::card()
                    .p(px(22.))
                    .gap(px(14.))
                    .child(div().flex().flex_col().gap(px(4.)).child(parts::heading(format!("macOS is keeping {app_name} closed to slf"))).child(parts::soft(format!("Turn slf on under Privacy & Security, {app_name}, then come back to this page."))))
                    .child(div().flex().child(parts::primary(("days-settings", id.len()), "Open System Settings").on_click(move |_: &ClickEvent, _, _| {
                        std::process::Command::new("/usr/bin/open").arg(slf::days::settings_link(kind)).spawn().ok();
                    })))
                    .into_any_element(),
            ),
        }
    }

    fn calendar_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        if let Some(gate) = self.days_gate(slf::days::Kind::Calendar, cx) {
            return gate;
        }
        let Some(events) = self.knows.events.clone() else {
            return parts::soft("Reading your calendar…").into_any_element();
        };
        let now = today();
        let mut list = section("Calendar", format!("{} in the next 30 days", events.len())).gap(px(12.));
        if events.is_empty() {
            list = list.child(parts::small("Nothing on your calendar in the next 30 days."));
        }
        let mut last = None;
        for (n, e) in events.iter().enumerate() {
            let day = slf::days::day_key(e.start);
            let first = last != Some(day);
            last = Some(day);
            let days = slf::rollup::days_between(now, day);
            let when = if e.all_day { "All day".to_string() } else { format!("{} to {}", slf::days::clock(e.start), slf::days::clock(e.end)) };
            let mut under = when;
            if !e.place.is_empty() {
                under = format!("{under} · {}", e.place.lines().next().unwrap_or_default());
            }
            list = list.child(
                div()
                    .id(("event", n))
                    .flex()
                    .gap(px(14.))
                    .when(n > 0 && first, |x| x.pt(px(10.)).border_t_1().border_color(p.row))
                    .child(div().w(px(104.)).flex_none().flex().flex_col().gap(px(2.)).when(first, |d| d.child(div().font_weight(FontWeight::MEDIUM).child(format!("{} {} {}", day.2, MONTHS[day.1 as usize - 1], day.0))).child(parts::faint(slf::rollup::due_label(days)))))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().child(if e.title.is_empty() { "Busy".to_string() } else { e.title.clone() })).child(parts::faint(under)))
                    .child(parts::faint(e.calendar.clone())),
            );
        }
        list.into_any_element()
    }

    fn todos_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        if let Some(gate) = self.days_gate(slf::days::Kind::Reminders, cx) {
            return gate;
        }
        let Some(todos) = self.knows.todos.clone() else {
            return parts::soft("Reading your to-dos…").into_any_element();
        };
        let now = today();
        let mut list = section("To-dos", format!("{} open in Reminders", todos.len())).gap(px(12.));
        if todos.is_empty() {
            list = list.child(parts::small("No open to-dos in Reminders."));
        }
        for (n, t) in todos.iter().take(200).enumerate() {
            let (date, note, late) = match t.due {
                Some(due) => {
                    let day = slf::days::day_key(due);
                    let days = slf::rollup::days_between(now, day);
                    (format!("{} {} {}", day.2, MONTHS[day.1 as usize - 1], day.0), if days < 0 { "Overdue".to_string() } else { slf::rollup::due_label(days) }, days < 0)
                }
                None => ("No date".to_string(), String::new(), false),
            };
            list = list.child(
                div()
                    .id(("todo", n))
                    .flex()
                    .gap(px(14.))
                    .when(n > 0, |x| x.pt(px(10.)).border_t_1().border_color(p.row))
                    .child(div().w(px(104.)).flex_none().flex().flex_col().gap(px(2.)).child(div().font_weight(FontWeight::MEDIUM).text_color(if t.due.is_some() { p.text } else { p.soft }).child(date)).child(div().text_size(px(12.)).text_color(if late { p.accent } else { p.faint }).child(note)))
                    .child(div().flex_1().min_w_0().child(t.title.clone()))
                    .child(parts::faint(t.list.clone())),
            );
        }
        list.into_any_element()
    }

    pub fn documents_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.knows.catalog.clone();
        let empty = self.knows.loaded && c.docs.is_empty();
        let lead = if !self.knows.loaded {
            "Organizing your documents…".to_string()
        } else if empty {
            "Your PDFs, contracts, spreadsheets, and notes organized automatically on this Mac.".to_string()
        } else {
            format!("{} documents organized automatically on this Mac.", slf::writing::count(c.docs.len() as u64))
        };
        let p = p();
        self.find.update(cx, |i, _| i.styled(px(16.), p.text, p.faint, p.accent, p.tint_strong));
        self.label_input.update(cx, |i, _| i.styled(px(13.), p.text, p.faint, p.accent, p.tint_strong));
        let finder = (!empty).then(|| div().w_full().flex().items_center().gap(px(10.)).border_1().border_color(p.field).rounded(px(10.)).px(px(14.)).py(px(10.)).child(parts::icon("ask", 15., p.soft)).child(div().flex_1().min_w_0().child(self.find.clone())));
        let switcher = parts::segmented(vec![
            parts::segment("lib-docs", "Documents", true),
            parts::segment("lib-read", "What slf read", false).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Learned, cx))),
        ]);
        let body = if !self.knows.loaded {
            div().into_any_element()
        } else if empty {
            parts::card()
                .p(px(22.))
                .gap(px(14.))
                .child(div().flex().flex_col().gap(px(4.)).child(parts::heading("No documents added yet")).child(parts::soft("Add a folder or let slf scan your home directory. Files stay where they are — nothing is uploaded or moved.")))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(10.))
                        .child(parts::primary("lib-add-folder", "Add a folder").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                            app.turn_on(super::reading::Spot::Folders, cx);
                        })))
                        .child(parts::ghost("lib-whole-mac", "Read my whole Mac").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                            app.queue_read(super::reading::Spot::Folders, slf::sources::Pick::Folder(slf::writing::home()), cx);
                        }))),
                )
                .into_any_element()
        } else {
            self.browser(None, cx)
        };
        page_frame(
            div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .justify_between()
                        .gap(px(16.))
                        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(parts::hero("Library")).child(parts::lead(lead)))
                        .child(switcher),
                )
                .children(finder)
                .children(self.reader_row(cx))
                .children(self.knows.error.clone().map(|e| parts::card().p(px(12.)).border_color(p.accent).child(parts::soft(e))))
                .child(body),
        )
        .into_any_element()
    }

    fn spending_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let spends = self.knows.spends.clone();
        if spends.is_empty() {
            return parts::card()
                .p(px(22.))
                .gap(px(8.))
                .child(parts::heading("No spending documents found yet"))
                .child(parts::soft("As slf reads invoices, bills, insurance policies, and receipts, your expenditure graphs appear here automatically — grouped cleanly by currency."))
                .into_any_element();
        }
        let active_idx = self.knows.spend_currency.min(spends.len() - 1);
        let cur = &spends[active_idx];
        let c = cur.currency;

        let cur_bar = (spends.len() > 1).then(|| {
            let mut row = div().flex().flex_wrap().items_center().gap(px(8.));
            for (i, s) in spends.iter().enumerate() {
                let on = i == active_idx;
                row = row.child(
                    div()
                        .id(("spend-cur", i))
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(px(999.))
                        .border_1()
                        .border_color(if on { p.accent } else { p.line })
                        .when(on, |d| d.bg(p.tint))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .cursor_pointer()
                        .text_size(px(13.))
                        .text_color(if on { p.text } else { p.soft })
                        .child(format!("{} {}", s.currency.symbol(), s.currency.code()))
                        .child(div().text_size(px(12.)).text_color(p.faint).child(slf::writing::count(s.doc_count as u64)))
                        .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                            app.knows.spend_currency = i;
                            cx.notify();
                        })),
                );
            }
            row
        });

        let peak_year = cur.by_year.iter().max_by(|a, b| a.1.total_cmp(&b.1));
        let top_cat = cur.by_category.first();
        let kpis = div()
            .flex()
            .flex_wrap()
            .gap(px(12.))
            .child(tile(
                c.compact(cur.total),
                "Total tracked spend",
                if cur.deduped > 0 {
                    format!("{} unique {} {} · {} {} skipped.", slf::writing::count(cur.doc_count as u64), c.code(), if cur.doc_count == 1 { "document" } else { "documents" }, slf::writing::count(cur.deduped as u64), if cur.deduped == 1 { "duplicate" } else { "duplicates" })
                } else {
                    format!("Across {} dated {} documents.", slf::writing::count(cur.doc_count as u64), c.code())
                },
            ))
            .child(tile(
                peak_year.map(|(y, _)| y.to_string()).unwrap_or_else(|| "—".into()),
                "Highest spend year",
                peak_year.map(|(_, v)| c.format(*v)).unwrap_or_else(|| "No yearly data".into()),
            ))
            .child(tile(
                top_cat.map(|(name, _, _)| name.clone()).unwrap_or_else(|| "—".into()),
                "Top category",
                top_cat.map(|(_, v, n)| format!("{} across {n} {}", c.format(*v), if *n == 1 { "document" } else { "documents" })).unwrap_or_else(|| "No categories".into()),
            ));

        let monthly = self.knows.spend_monthly && cur.by_month.len() >= 2;
        let granularity = (cur.by_month.len() >= 2 && cur.by_year.len() >= 2).then(|| {
            parts::segmented(vec![
                parts::segment("sp-yr", "By year", !monthly).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                    app.knows.spend_monthly = false;
                    cx.notify();
                })),
                parts::segment("sp-mo", "By month", monthly).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                    app.knows.spend_monthly = true;
                    cx.notify();
                })),
            ])
        });

        let (points, labels, axis_left, axis_mid, axis_right, chart_title) = if monthly {
            let pts: Vec<f64> = cur.by_month.iter().map(|(_, _, v)| *v).collect();
            let lbls: Vec<String> = cur.by_month.iter().map(|(y, m, v)| format!("{} {y}: {}", MONTHS[*m as usize - 1], c.format(*v))).collect();
            let first = cur.by_month.first().map(|(y, m, _)| format!("{} {y}", MONTHS[*m as usize - 1])).unwrap_or_default();
            let mid = cur.by_month.get(cur.by_month.len() / 2).map(|(y, m, _)| format!("{} {y}", MONTHS[*m as usize - 1])).unwrap_or_default();
            let last = cur.by_month.last().map(|(y, m, _)| format!("{} {y}", MONTHS[*m as usize - 1])).unwrap_or_default();
            (pts, lbls, first, mid, last, format!("{} spend by month", c.code()))
        } else {
            let pts: Vec<f64> = cur.by_year.iter().map(|(_, v)| *v).collect();
            let lbls: Vec<String> = cur.by_year.iter().map(|(y, v)| format!("{y}: {}", c.format(*v))).collect();
            let first = cur.by_year.first().map(|(y, _)| y.to_string()).unwrap_or_default();
            let mid = cur.by_year.get(cur.by_year.len() / 2).map(|(y, _)| y.to_string()).unwrap_or_default();
            let last = cur.by_year.last().map(|(y, _)| y.to_string()).unwrap_or_default();
            (pts, lbls, first, mid, last, format!("{} spend by year", c.code()))
        };

        let trend_card = (points.len() >= 2).then(|| {
            parts::card()
                .p(px(18.))
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(div().flex().flex_col().gap(px(2.)).child(div().text_size(px(16.)).font_weight(FontWeight::MEDIUM).child(chart_title)).child(parts::small("Hover over the chart to inspect exact totals.")))
                        .children(granularity),
                )
                .child(chart::chart_with(vec![Line { color: p.chart_coral, points, fill: true }], 150., true, labels, &p))
                .child(div().flex().justify_between().child(parts::faint(axis_left)).child(parts::faint(axis_mid)).child(parts::faint(axis_right)))
        });

        let mut cats_card = parts::card()
            .p(px(18.))
            .gap(px(12.))
            .child(div().flex().items_center().justify_between().child(div().text_size(px(16.)).font_weight(FontWeight::MEDIUM).child("Spend by category")).child(parts::small("Click any category to ask slf")));
        let denom = cur.total.max(1.0);
        for (idx, (cat, amount, count)) in cur.by_category.iter().take(8).enumerate() {
            let share = (*amount / denom) as f32;
            let ask_q = format!("Break down my {} {} spending across documents", c.code(), cat.to_lowercase());
            cats_card = cats_card.child(
                div()
                    .id(("spend-cat", idx))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .p(px(8.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.hover))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .child(div().flex().items_center().gap(px(8.)).child(div().font_weight(FontWeight::MEDIUM).child(cat.clone())).child(parts::faint(format!("{count} {}", if *count == 1 { "document" } else { "documents" }))))
                            .child(div().flex().items_center().gap(px(8.)).child(div().font_weight(FontWeight::MEDIUM).child(c.format(*amount))).child(parts::faint(format!("{:.0}%", share * 100.0)))),
                    )
                    .child(parts::meter(share, 5.))
                    .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.ask_example(&ask_q, cx))),
            );
        }

        let mut top_card = parts::card()
            .p(px(18.))
            .gap(px(12.))
            .child(div().flex().items_center().justify_between().child(div().text_size(px(16.)).font_weight(FontWeight::MEDIUM).child("Largest expenditures")).child(parts::small("Click a row to open the file. Not mine leaves it out.")));
        for (idx, item) in cur.top_items.iter().take(10).enumerate() {
            let file = item.file.clone();
            let ask_q = format!("Explain the charges and details in {}", item.title);
            let when_str = match item.month {
                Some(m) if (1..=12).contains(&m) => format!("{} {}", MONTHS[m as usize - 1], item.year),
                _ => item.year.to_string(),
            };
            top_card = top_card.child(
                div()
                    .id(("spend-top", idx))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .when(idx > 0, |x| x.pt(px(10.)).border_t_1().border_color(p.row))
                    .child(
                        div()
                            .id(("spend-open", idx))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .cursor_pointer()
                            .child(div().w(px(74.)).flex_none().text_color(p.faint).child(when_str))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(div().font_weight(FontWeight::MEDIUM).truncate().child(item.title.clone()))
                                    .child(parts::faint(slf::writing::clip(&item.line, 96))),
                            )
                            .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(p.accent).child(c.format(item.amount)))
                            .on_click(move |_: &ClickEvent, _, _| {
                                std::process::Command::new("/usr/bin/open").arg(&file).spawn().ok();
                            }),
                    )
                    .child(
                        div()
                            .id(("spend-ask", idx))
                            .flex_none()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(p.line)
                            .text_size(px(12.))
                            .text_color(p.soft)
                            .cursor_pointer()
                            .hover(move |s| s.text_color(p.text).border_color(p.field).bg(p.hover))
                            .child("Ask")
                            .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.ask_example(&ask_q, cx))),
                    )
                    .child({
                        let file = item.file.clone();
                        ignore_button(("spend-ignore", idx)).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.leave_out_of_life(file.clone(), cx)))
                    }),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(cur_bar)
            .child(kpis)
            .children(trend_card)
            .child(cats_card)
            .child(top_card)
            .child(parts::faint("Extracted locally from your invoices, policies, and bills. Coverage limits and balances are excluded, and currencies are never mixed."))
            .into_any_element()
    }

    fn year_chart(&self, docs: &[&Doc], title: String) -> Option<gpui::Div> {
        let p = p();
        let mut per: std::collections::BTreeMap<i32, [usize; 2]> = std::collections::BTreeMap::new();
        for d in docs {
            per.entry(d.year).or_insert([0, 0])[usize::from(d.dated == Dated::Added)] += 1;
        }
        let (first, last) = (*per.keys().next()?, *per.keys().last()?);
        if last <= first {
            return None;
        }
        let span: Vec<i32> = (first..=last).collect();
        let dated: Vec<f64> = span.iter().map(|y| per.get(y).map(|v| v[0]).unwrap_or(0) as f64).collect();
        let all: Vec<f64> = span.iter().map(|y| per.get(y).map(|v| v[0] + v[1]).unwrap_or(0) as f64).collect();
        let (peak, most) = span.iter().zip(&dated).max_by(|a, b| a.1.total_cmp(b.1)).map(|(y, n)| (*y, *n as u64)).unwrap_or((last, 0));
        let labels: Vec<String> = span.iter().zip(all.iter().zip(&dated)).map(|(y, (a, d))| format!("{y}: {} documents, {} dated by name or folder", *a as u64, *d as u64)).collect();
        Some(
            parts::card()
                .p(px(16.))
                .gap(px(10.))
                .child(div().flex().items_center().gap(px(16.)).child(div().flex_1().font_weight(FontWeight::MEDIUM).child(title)).child(super::home::legend("All", p.chart_coral)).child(super::home::legend("Dated by name or folder", p.blue)))
                .child(parts::small(format!("Going by the dates in names and folders, {peak} is the fullest year, with {}. Move over the chart to read any year.", slf::writing::count(most))))
                .child(chart::chart_with(vec![Line { color: p.chart_coral, points: all, fill: true }, Line { color: p.blue, points: dated, fill: false }], 140., true, labels, &p))
                .child(axis(&[&first.to_string(), &((first + last) / 2).to_string(), &last.to_string()])),
        )
    }

    fn about_you(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let c = self.knows.catalog.clone();
        let years = slf::catalog::years(&c);
        let mut parties: std::collections::BTreeMap<&str, (i32, i32, usize)> = std::collections::BTreeMap::new();
        for d in &c.docs {
            if let Some(party) = d.party.as_deref() {
                let e = parties.entry(party).or_insert((d.year, d.year, 0));
                *e = (e.0.min(d.year), e.1.max(d.year), e.2 + 1);
            }
        }
        let span = match (years.last(), years.first()) {
            (Some(a), Some(b)) if a != b => format!("{a} to {b}"),
            (Some(a), _) => a.to_string(),
            _ => "No dates yet".into(),
        };
        let tiles = div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .gap_x(px(30.))
            .gap_y(px(8.))
            .child(stat(slf::writing::count(c.docs.len() as u64), "documents"))
            .child(stat(span, if years.len() > 1 { "covered" } else { "so far" }))
            .child(stat(slf::writing::count(parties.len() as u64), if parties.len() == 1 { "organization or person" } else { "organizations and people" }))
            .child(stat(slf::writing::count(self.snap.read() as u64), "things to search"));
        let coming = self.coming_card(8, cx);
        let areas = self.areas();
        let mut area_list = section("Where your papers sit", "Click one to open it in Library".into()).gap(px(0.));
        for (n, (id, title, count)) in areas.iter().copied().enumerate() {
            let docs: Vec<&Doc> = c.docs.iter().filter(|d| d.area == id).collect();
            let (first, last) = (docs.iter().map(|d| d.year).min().unwrap_or(0), docs.iter().map(|d| d.year).max().unwrap_or(0));
            let line = docs.iter().filter(|d| d.dated != Dated::Added).chain(docs.iter().filter(|d| d.dated == Dated::Added)).find_map(|d| self.knows.cards.get(&d.file).filter(|k| !k.what.is_empty()).map(|k| slf::writing::clip(&k.what, 110))).unwrap_or_default();
            let area_title = title.to_string();
            area_list = area_list.child(
                div()
                    .id(("area-row", n))
                    .flex()
                    .items_baseline()
                    .gap(px(14.))
                    .py(px(9.))
                    .when(n == 0, |d| d.pt(px(14.)))
                    .when(n > 0, |d| d.border_t_1().border_color(p.row))
                    .cursor_pointer()
                    .hover(move |s| s.text_color(p.accent))
                    .child(div().w(px(150.)).flex_none().font_weight(FontWeight::MEDIUM).child(title))
                    .child(div().flex_1().min_w_0().truncate().text_color(p.soft).child(line))
                    .child(parts::faint(if last > first { format!("{}, {first} to {last}", slf::writing::count(count as u64)) } else { slf::writing::count(count as u64) }))
                    .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                        app.go(Page::Documents, cx);
                        app.knows.query = area_title.clone();
                        let text = area_title.clone();
                        app.find.update(cx, |i, cx| i.set_text(&text, cx));
                        app.ensure_index(cx);
                        cx.notify();
                    })),
            );
        }
        let mut who = section("Who you signed with", "From your dated contract names".into());
        let mut ranked: Vec<(&str, (i32, i32, usize))> = parties.into_iter().collect();
        ranked.sort_by_key(|(name, (_, last, n))| (std::cmp::Reverse(*last), std::cmp::Reverse(*n), *name));
        let mut chips = div().flex().flex_wrap().gap_x(px(26.)).gap_y(px(8.));
        for (name, (from, to, n)) in ranked.iter().take(40) {
            chips = chips.child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(7.))
                    .child(div().font_weight(FontWeight::MEDIUM).child(name.to_string()))
                    .child(div().text_size(px(12.)).text_color(p.faint).child(if from == to { format!("{from}, {n}") } else { format!("{from} to {to}, {n}") })),
            );
        }
        who = who.child(if ranked.is_empty() { parts::small("No contracts named with a date and a party yet.").into_any_element() } else { chips.into_any_element() });
        let pill = |id: (&'static str, usize), label: String, note: String| div().id(id).flex().items_baseline().gap(px(7.)).cursor_pointer().hover(move |s| s.text_color(p.accent)).child(div().font_weight(FontWeight::MEDIUM).child(label)).child(div().text_size(px(12.)).text_color(p.faint).child(note));
        let mut repeats = div().flex().flex_wrap().gap_x(px(26.)).gap_y(px(8.));
        let runs = slf::catalog::runs_in(&c);
        for (n, r) in runs.iter().take(24).enumerate() {
            let span = if r.from == r.to { r.from.to_string() } else { format!("{} to {}", r.from, r.to) };
            let note = match r.rhythm {
                Some(rhythm) => format!("{}, {span}, {rhythm}", r.count),
                None => format!("{}, {span}", r.count),
            };
            let name = r.name.clone();
            repeats = repeats.child(pill(("repeat", n), r.name.clone(), note).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                app.go(Page::Documents, cx);
                app.knows.series = Some(name.clone());
                cx.notify();
            })));
        }
        let repeat_card = section("What repeats", format!("{} series, from your own file names", runs.len())).child(if runs.is_empty() { parts::small("No repeating names yet.").into_any_element() } else { repeats.into_any_element() });
        let me: Vec<String> = slf::profile::owner_name().map(|n| n.to_lowercase().split_whitespace().map(str::to_string).collect()).unwrap_or_default();
        let mut often = div().flex().flex_wrap().gap_x(px(26.)).gap_y(px(8.));
        let names = slf::catalog::names_in(&c, &me);
        for (n, (name, count, from, to)) in names.iter().enumerate() {
            let word = name.clone();
            often = often.child(pill(("name", n), name.clone(), if from == to { format!("{count}, {from}") } else { format!("{count}, {from} to {to}") }).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                app.go(Page::Documents, cx);
                app.knows.query = word.clone();
                let text = word.clone();
                app.find.update(cx, |i, cx| i.set_text(&text, cx));
                app.ensure_index(cx);
                cx.notify();
            })));
        }
        let names_card = section("Names that keep coming up", "Counted across your file names and folders".into()).child(if names.is_empty() { parts::small("Nothing recurring yet.").into_any_element() } else { often.into_any_element() });
        div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(tiles)
            .child(coming)
            .when(!areas.is_empty(), |d| d.child(area_list))
            .when(!runs.is_empty(), |d| d.child(repeat_card))
            .when(!names.is_empty(), |d| d.child(names_card))
            .when(!ranked.is_empty(), |d| d.child(who))
            .child(parts::faint("Every line comes from one of your own files, and names and numbers are checked against it before they show. slf can still misread a document, so check anything that matters."))
            .into_any_element()
    }

    fn browser(&mut self, area: Option<&'static str>, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let c = self.knows.catalog.clone();
        let tags = self.knows.tags.clone();
        let tagged = |d: &Doc, t: &str| tags.get(&d.file).is_some_and(|v| v.contains(&t));
        let inside: Vec<&Doc> = c.docs.iter().filter(|d| area.is_none_or(|a| d.area == a)).collect();
        let mut counts: Vec<(&'static str, usize)> = slf::catalog::TAGS.iter().map(|(t, _)| (*t, inside.iter().filter(|d| tagged(d, t)).count())).filter(|(_, n)| *n > 0).collect();
        counts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let tag = self.knows.tag.filter(|t| counts.iter().any(|(k, _)| k == t));
        let mut pills = div().flex().flex_wrap().items_center().gap(px(6.));
        for (n, (t, count)) in counts.iter().enumerate() {
            let (t, on) = (*t, tag == Some(*t));
            pills = pills.child(
                div()
                    .id(("tag", n))
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(999.))
                    .border_1()
                    .border_color(if on { p.accent } else { p.line })
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .text_color(if on { p.text } else { p.soft })
                    .child(t)
                    .child(div().text_size(px(12.)).text_color(p.faint).child(slf::writing::count(*count as u64)))
                    .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                        app.knows.tag = if on { None } else { Some(t) };
                        app.knows.series = None;
                        app.knows.open = None;
                        cx.notify();
                    })),
            );
        }
        let wanted: Vec<String> = if area.is_none() { self.knows.query.to_lowercase().split_whitespace().map(str::to_string).collect() } else { Vec::new() };
        let deep: std::collections::BTreeSet<String> = match (&self.ask.index, wanted.is_empty()) {
            (Some(index), false) => index.search(&self.knows.query, 60).into_iter().filter_map(|h| index.chunks[h.chunk].file.clone()).collect(),
            _ => Default::default(),
        };
        let cards = &self.knows.cards;
        let found = |d: &Doc| {
            if wanted.is_empty() {
                return true;
            }
            let k = cards.get(&d.file);
            let hay = format!("{} {} {} {} {} {} {} {}", d.title, d.top, d.trail.join(" "), d.year, d.series.as_deref().unwrap_or_default(), tags.get(&d.file).map(|t| t.join(" ")).unwrap_or_default(), k.map(|k| k.what.as_str()).unwrap_or_default(), k.map(|k| k.lines.join(" ")).unwrap_or_default()).to_lowercase();
            wanted.iter().all(|w| hay.contains(w.as_str())) || deep.contains(&d.file)
        };
        let series = self.knows.series.clone().filter(|s| inside.iter().any(|d| d.series.as_ref() == Some(s)));
        let narrowed = tag.is_some() || series.is_some() || !wanted.is_empty();
        if let Some(name) = &series {
            pills = div().flex().flex_wrap().items_center().gap(px(10.)).child(div().font_weight(FontWeight::MEDIUM).child(format!("Series: {name}"))).child(parts::small_button(parts::ghost("series-clear", "Show everything")).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                app.knows.series = None;
                app.knows.open = None;
                cx.notify();
            })));
        }
        let docs: Vec<&Doc> = inside.iter().copied().filter(|d| tag.is_none_or(|t| tagged(d, t)) && series.as_ref().is_none_or(|s| d.series.as_ref() == Some(s)) && found(d)).collect();
        let mut years: Vec<i32> = docs.iter().map(|d| d.year).collect();
        years.sort_unstable();
        years.dedup();
        years.reverse();
        let Some(newest) = years.first().copied() else {
            return div().flex().flex_col().gap(px(14.)).child(pills).child(parts::soft(if wanted.is_empty() { "No documents here yet." } else { "Nothing matches that. Try a client, a year or a word from inside the document." })).into_any_element();
        };
        let year = self.knows.year.filter(|y| years.contains(y)).unwrap_or(newest);
        let mut chips = div().flex().flex_wrap().gap(px(6.));
        for y in &years {
            let (y, on) = (*y, *y == year);
            let n = docs.iter().filter(|d| d.year == y).count();
            chips = chips.child(
                div()
                    .id(("year", y as usize))
                    .px(px(12.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if on { p.accent } else { p.line })
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .text_color(if on { p.text } else { p.soft })
                    .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(y.to_string())
                    .child(div().text_size(px(12.)).text_color(p.faint).child(slf::writing::count(n as u64)))
                    .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                        app.knows.year = Some(y);
                        app.knows.group = None;
                        app.knows.open = None;
                        cx.notify();
                    })),
            );
        }
        let mut groups: Vec<(String, Vec<&Doc>)> = Vec::new();
        for d in docs.iter().filter(|d| narrowed || d.year == year) {
            let key = if narrowed { d.year.to_string() } else { std::iter::once(d.top.as_str()).chain(d.trail.iter().map(String::as_str)).collect::<Vec<_>>().join("  ›  ") };
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, list)) => list.push(d),
                None => groups.push((key, vec![d])),
            }
        }
        if narrowed {
            groups.sort_by(|a, b| b.0.cmp(&a.0));
            for (_, list) in groups.iter_mut() {
                list.sort_by_key(|d| std::cmp::Reverse((d.month, d.day)));
            }
        } else {
            groups.sort_by_key(|(k, list)| (std::cmp::Reverse(list.iter().filter(|d| d.dated != Dated::Added).count()), std::cmp::Reverse(list.len()), k.clone()));
        }
        let chosen = self.knows.group.clone().filter(|g| groups.iter().any(|(k, _)| k == g)).or_else(|| groups.first().map(|(k, _)| k.clone()));
        let mut list = div().flex().flex_col().gap(px(10.));
        for (g, (key, members)) in groups.iter().enumerate() {
            let on = narrowed || chosen.as_deref() == Some(key.as_str());
            let read = members.iter().filter(|d| self.knows.cards.get(&d.file).is_some_and(|k| !k.what.is_empty())).count();
            let name = key.clone();
            let head = div()
                .id(("group", g))
                .flex()
                .items_center()
                .gap(px(10.))
                .cursor_pointer()
                .child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(key.clone()))
                .child(div().text_size(px(12.)).text_color(p.faint).child(if members.len() == 1 { format!("1 document, {read} read") } else { format!("{} documents, {} read", members.len(), read) }))
                .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                    app.knows.group = Some(name.clone());
                    app.knows.open = None;
                    cx.notify();
                }));
            let mut card = parts::card().p(px(16.)).gap(px(10.)).child(head);
            if on {
                let mut shown = std::collections::BTreeSet::new();
                for (n, d) in members.iter().filter(|d| shown.insert((d.title.clone(), d.year, d.month))).take(80).enumerate() {
                    let k = self.knows.cards.get(&d.file);
                    let open = self.knows.open.as_deref() == Some(d.file.as_str()) || (n == 0 && g == 0 && std::env::var("SLF_OPEN").is_ok() && std::env::var("SLF_OFFSCREEN").is_ok());
                    let what = k.map(|k| k.what.clone()).filter(|w| !w.is_empty());
                    let named = match (&d.party, &d.what) {
                        (Some(party), Some(kind)) => format!("{party}: {kind}"),
                        _ => d.title.clone(),
                    };
                    let file = d.file.clone();
                    let mut row = div()
                        .id(("doc", g * 1000 + n))
                        .flex()
                        .gap(px(14.))
                        .pt(px(10.))
                        .border_t_1()
                        .border_color(p.row)
                        .cursor_pointer()
                        .child(div().w(px(70.)).flex_none().text_color(if d.dated == Dated::Added { p.faint } else { p.soft }).child(when(d)));
                    let mut main = div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).child(div().font_weight(FontWeight::MEDIUM).child(slf::writing::clip(&named, 90)));
                    if d.private {
                        main = main.child(parts::small("Kept by name only. slf does not read inside files in credential folders."));
                    } else if let Some(w) = what {
                        main = main.child(div().text_color(p.soft).line_height(px(20.)).child(w));
                    } else if k.is_some() {
                        main = main.child(parts::small("slf could not read anything certain in this one."));
                    } else {
                        main = main.child(parts::small("Not read inside yet."));
                    }
                    let mine: Vec<&'static str> = tags.get(&d.file).cloned().unwrap_or_default();
                    let run: Option<(String, usize)> = d.series.clone().map(|s| { let n = c.docs.iter().filter(|o| o.series.as_ref() == Some(&s)).count(); (s, n) });
                    if !mine.is_empty() || run.is_some() {
                        let mut marks = div().flex().flex_wrap().gap(px(6.));
                        if let Some((name, count)) = run.clone() {
                            let to = name.clone();
                            marks = marks.child(div().id(("run", g * 1000 + n)).px(px(8.)).py(px(2.)).rounded(px(999.)).border_1().border_color(p.accent).text_size(px(12.)).text_color(p.text).cursor_pointer().child(format!("{name} · {count} in series")).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                app.knows.series = Some(to.clone());
                                app.knows.tag = None;
                                app.knows.open = None;
                                cx.notify();
                            })));
                        }
                        for (i, t) in mine.iter().enumerate() {
                            let t = *t;
                            marks = marks.child(div().id(("mark", (g * 1000 + n) * 4 + i)).px(px(8.)).py(px(2.)).rounded(px(999.)).border_1().border_color(p.line).text_size(px(12.)).text_color(p.soft).cursor_pointer().child(t).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                app.knows.tag = Some(t);
                                app.knows.series = None;
                                app.knows.open = None;
                                cx.notify();
                            })));
                        }
                        main = main.child(marks);
                    }
                    if open {
                        if let Some((name, _)) = run.clone().filter(|(s, _)| series.as_ref() != Some(s)) {
                            let mut chain: Vec<&Doc> = c.docs.iter().filter(|o| o.file != d.file && o.title != d.title && o.series.as_ref() == Some(&name)).collect();
                            chain.sort_by_key(|o| std::cmp::Reverse((o.year, o.month, o.day)));
                            let mut links = div().flex().flex_col().gap(px(4.)).child(parts::small(format!("Linked: {} more in the series {}", chain.len(), name)));
                            for (i, o) in chain.iter().take(5).enumerate() {
                                let (to, into) = (o.file.clone(), name.clone());
                                links = links.child(div().id(("chain", (g * 1000 + n) * 8 + i)).flex().gap(px(10.)).cursor_pointer().child(div().w(px(70.)).flex_none().text_color(p.faint).child(format!("{} {}", when(o), o.year))).child(div().flex_1().min_w_0().text_color(p.accent).child(slf::writing::clip(&o.title, 80))).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    app.knows.series = Some(into.clone());
                                    app.knows.tag = None;
                                    app.knows.open = Some(to.clone());
                                    cx.notify();
                                })));
                            }
                            main = main.child(links);
                        } else if let Some(first) = mine.first().copied().filter(|t| tag != Some(*t)) {
                            let mut chain: Vec<&Doc> = c.docs.iter().filter(|o| o.file != d.file && o.title != d.title && tagged(o, first)).collect();
                            chain.sort_by_key(|o| std::cmp::Reverse((o.year, o.month, o.day)));
                            if !chain.is_empty() && chain.len() <= 30 && series.is_none() {
                                let mut links = div().flex().flex_col().gap(px(4.)).child(parts::small(format!("Linked: {} more {} documents", chain.len(), first.to_lowercase())));
                                for (i, o) in chain.iter().take(5).enumerate() {
                                    let to = o.file.clone();
                                    links = links.child(div().id(("link", (g * 1000 + n) * 8 + i)).flex().gap(px(10.)).cursor_pointer().child(div().w(px(44.)).flex_none().text_color(p.faint).child(o.year.to_string())).child(div().flex_1().min_w_0().text_color(p.accent).child(slf::writing::clip(&o.title, 80))).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        app.knows.tag = Some(first);
                                        app.knows.series = None;
                                        app.knows.open = Some(to.clone());
                                        cx.notify();
                                    })));
                                }
                                main = main.child(links);
                            }
                        }
                        for line in k.map(|k| k.lines.as_slice()).unwrap_or_default() {
                            main = main.child(div().flex().gap(px(8.)).child(div().text_color(p.faint).child("·")).child(div().flex_1().min_w_0().line_height(px(20.)).child(line.clone())));
                        }
                        let own: Vec<String> = mine.iter().map(|t| t.to_string()).collect();
                        let mut labels = div().id(("labels", g * 1000 + n)).flex().flex_wrap().items_center().gap(px(8.)).on_click(|_: &ClickEvent, _, cx| cx.stop_propagation());
                        for (i, l) in own.iter().enumerate() {
                            let (f, gone) = (d.file.clone(), l.clone());
                            labels = labels.child(div().id(("unlabel", (g * 1000 + n) * 8 + i)).px(px(8.)).py(px(2.)).rounded(px(999.)).border_1().border_color(p.accent).text_size(px(12.)).cursor_pointer().child(format!("{l}  ×")).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                app.unlabel(&f, &gone, cx);
                            })));
                        }
                        let to = d.file.clone();
                        labels = labels
                            .child(div().w(px(200.)).border_1().border_color(p.field).rounded(px(8.)).px(px(10.)).py(px(5.)).child(self.label_input.clone()))
                            .child(parts::small_button(parts::ghost(("add-label", g * 1000 + n), "Add label")).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                app.label_doc(&to, cx);
                            })));
                        main = main.child(labels);
                        let show = d.file.clone();
                        main = main.child(div().flex().child(parts::small_button(parts::ghost(("show", g * 1000 + n), "Show in Finder")).on_click(move |_: &ClickEvent, _, _| reveal(&show))));
                    }
                    row = row.child(main);
                    card = card.child(row.on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                        app.knows.open = if app.knows.open.as_deref() == Some(file.as_str()) { None } else { Some(file.clone()) };
                        cx.notify();
                    })));
                }
                if members.len() > 80 {
                    card = card.child(parts::faint(format!("And {} more in this folder.", members.len() - 80)));
                }
            }
            list = list.child(card);
        }
        let title = match area {
            Some(a) => format!("{}, year by year", slf::catalog::area_title(a)),
            None => "Your documents, year by year".to_string(),
        };
        let chips = if narrowed { div() } else { chips };
        div().flex().flex_col().gap(px(14.)).children(if narrowed { None } else { self.year_chart(&docs, title) }).child(pills).child(chips).child(list).into_any_element()
    }

    fn writing_insights(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let i = self.snap.insights.clone();
        if i.count == 0 {
            return div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(parts::lead("Nothing yet. Turn on Messages or Mail and slf works out how you write, when you write and the words you use most. It all happens on this Mac."))
                    .child(div().flex().child(parts::primary("add-writing", "Add a source").on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Settings, cx)))))
            .into_any_element();
        }
        let typical = match (i.message_words, i.mail_words) {
            (Some(m), Some(e)) => (format!("{m} words"), "Your typical message", format!("Your emails run about {e} words.")),
            (Some(m), None) => (format!("{m} words"), "Your typical message", "Half your messages are shorter than this.".to_string()),
            (None, Some(e)) => (format!("{e} words"), "Your typical email", "Half your emails are shorter than this.".to_string()),
            (None, None) => ("No messages yet".to_string(), "Your typical message", "Add Mail or Messages in Settings.".to_string()),
        };
        let peak = insights::peak_window(&i.hours);
        let when_tile = match peak {
            Some((from, to)) => tile(format!("{} to {}", insights::hour_label(from), insights::hour_label(to)), "When you write most", format!("Counted from {} messages and emails.", slf::writing::count(i.dated as u64))),
            None => tile("No dates yet".into(), "When you write most", "slf needs dated writing for this.".into()),
        };
        let day_tile = match insights::busiest_day(&i.weekdays) {
            Some(day) => {
                let total: u32 = i.weekdays.iter().sum();
                let top = i.weekdays.iter().copied().max().unwrap_or(0);
                tile(day.to_string(), "Your busiest day", format!("{} of everything you sent.", insights::percent(top as f32 / total.max(1) as f32)))
            }
            None => tile("No dates yet".into(), "Your busiest day", "slf needs dated writing for this.".into()),
        };
        let (right, judged) = slf::verdict::tally(&self.snap.verdicts);
        let proof_tile = if judged > 0 {
            tile(format!("{right} of {judged}"), "Times you said slf was right", "You judge every answer on Ask and Write. slf never grades itself.".into())
        } else {
            parts::card()
                .flex_1()
                .min_w(px(150.))
                .p(px(16.))
                .gap(px(8.))
                .child(div().text_size(px(16.)).line_height(px(23.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child("Test slf yourself"))
                .child(parts::small("Ask it anything about you, then tell it if it was right."))
                .child(div().flex().child(parts::small_button(parts::primary("take-test", "Ask slf")).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Ask, cx)))))
        };
        let tiles = div().flex().flex_wrap().gap(px(12.)).child(tile(typical.0, typical.1, typical.2)).child(when_tile).child(day_tile).child(proof_tile);
        let today = slf::train::now() / 86_400;
        let lanes = super::data::series(&self.snap.days, super::data::Range::Year, today);
        let lane = |k: usize, color| Line { color, points: lanes.iter().map(|v| v[k]).collect(), fill: false };
        let busiest = lanes.iter().map(|v| v[0] + v[1] + v[2]).fold(0.0, f64::max);
        let over_time = parts::card()
            .p(px(16.))
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(div().flex_1().font_weight(FontWeight::MEDIUM).child("How much you wrote, past 12 months"))
                    .child(super::home::legend("Mail", p.blue))
                    .child(super::home::legend("Messages", p.good))
                    .child(super::home::legend("Notes and files", p.chart_coral)),
            )
            .child(parts::small(if lanes.len() > 1 { format!("Month by month. Your busiest month had {}. slf has read back to {}.", things(busiest as usize), first_day(&self.snap.days)) } else { "Nothing dated yet.".to_string() }))
            .child(if lanes.len() > 1 { chart::chart(vec![lane(0, p.blue), lane(1, p.good), lane(2, p.chart_coral)], 150., true, &p).into_any_element() } else { div().into_any_element() });
        let hours_card = parts::card()
            .p(px(16.))
            .gap(px(10.))
            .child(div().font_weight(FontWeight::MEDIUM).child("When you write, by hour"))
            .child(parts::small(hours_takeaway(&i)))
            .when(i.hours.iter().any(|h| *h as f64 > 0.0), |d| d.child(chart::chart(vec![Line { color: p.chart_coral, points: i.hours.iter().map(|h| *h as f64).collect(), fill: true }], 130., true, &p)).child(axis(&["12 am", "6 am", "12 pm", "6 pm", "11 pm"])));
        let week_card = parts::card()
            .p(px(16.))
            .gap(px(10.))
            .child(div().font_weight(FontWeight::MEDIUM).child("When you write, by day"))
            .child(parts::small(match insights::busiest_day(&i.weekdays) {
                Some(day) => format!("{day} is when you write the most."),
                None => "Nothing dated yet.".into(),
            }))
            .when(i.weekdays.iter().any(|d| *d as f64 > 0.0), |d| d.child(chart::chart(vec![Line { color: p.blue, points: i.weekdays.iter().map(|d| *d as f64).collect(), fill: true }], 130., true, &p)).child(axis(&["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"])));
        let charts = div().flex().gap(px(12.)).child(div().flex_1().min_w_0().child(hours_card)).child(div().flex_1().min_w_0().child(week_card));
        let lengths = self.snap.lengths.clone();
        let sent: f64 = lengths.iter().sum();
        let short: f64 = lengths.iter().take(5).sum();
        let length_card = parts::card()
            .p(px(16.))
            .gap(px(10.))
            .child(div().font_weight(FontWeight::MEDIUM).child("How long your messages are"))
            .child(parts::small(if sent > 0.0 { format!("{} of your messages are five words or fewer.", insights::percent((short / sent) as f32)) } else { "Add Messages in Settings to see this.".to_string() }))
            .when(sent > 0.0, |d| d.child(chart::chart(vec![Line { color: p.good, points: lengths, fill: true }], 130., true, &p)).child(axis(&["1 word", "5", "10", "15", "20 or more"])));
        let trend = slf::verdict::trend(&self.snap.verdicts);
        let right_card = parts::card().p(px(16.)).gap(px(10.)).child(div().font_weight(FontWeight::MEDIUM).child("How often slf is right")).child(parts::small(if judged > 0 {
            format!("{} right across the {} you judged. The line moves with every verdict.", insights::percent(right as f32 / judged as f32), slf::writing::count(judged as u64))
        } else {
            "Nothing judged yet. Ask slf something, then press thumbs up or thumbs down under its answer.".to_string()
        }));
        let right_card = if trend.len() > 1 {
            right_card.child(chart::chart(vec![Line { color: p.accent, points: trend, fill: true }, Line { color: p.line, points: vec![100.0, 100.0], fill: false }], 130., true, &p)).child(axis(&["First verdict", "Latest"]))
        } else {
            right_card.child(div().pt(px(4.)).flex().items_center().child(parts::small_button(parts::ghost("ask-from-chart", "Ask slf something")).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Ask, cx)))))
        };
        let charts_two = div().flex().gap(px(12.)).child(div().flex_1().min_w_0().child(length_card)).child(div().flex_1().min_w_0().child(right_card));
        let mut habits = parts::card().p(px(16.)).gap(px(14.)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().font_weight(FontWeight::MEDIUM).child("Habits slf picked up"))
                .child(parts::small(format!("Counted across {} messages and emails you sent. slf writes the same way.", slf::writing::count(i.to_people as u64)))),
        );
        if i.to_people > 0 {
            habits = habits
                .child(habit(i.lowercase, "start with a lowercase letter".into()))
                .when(i.message_words.is_some(), |d| d.child(habit(i.no_period, "of your messages end with no period".into())))
                .child(habit(i.questions, "ask a question".into()))
                .child(habit(i.exclaims, "use an exclamation mark".into()))
                .when(i.emoji > 0.0, |d| d.child(habit(i.emoji, if i.top_emoji.is_empty() { "use an emoji".to_string() } else { format!("use an emoji, mostly {}", i.top_emoji.join(" ")) })));
        } else {
            habits = habits.child(parts::soft("Add Mail or Messages in Settings and slf counts your habits here."));
        }
        let mut words = parts::card().p(px(16.)).gap(px(12.)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().font_weight(FontWeight::MEDIUM).child("Words you use most"))
                .child(parts::small("What shows up most in what you send, in order.")),
        );
        let group = |name: &str, list: &[String]| div().flex().flex_col().gap(px(6.)).child(parts::faint(name.to_string())).child(div().flex().flex_wrap().gap(px(6.)).children(list.iter().map(|w| chip(w.clone()))));
        if i.openers.is_empty() && i.words.is_empty() && i.phrases.is_empty() {
            words = words.child(parts::soft("slf needs to read a little more to find these."));
        } else {
            words = words
                .when(!i.openers.is_empty(), |d| d.child(group("You open with", &i.openers)))
                .when(!i.phrases.is_empty(), |d| d.child(group("Phrases you repeat", &i.phrases)))
                .when(!i.words.is_empty(), |d| d.child(group("Words you lean on", &i.words)));
        }
        let lower = div().flex().items_start().gap(px(12.)).child(div().flex_1().min_w_0().child(habits)).child(div().flex_1().min_w_0().child(words));
        let lead = match &self.snap.languages {
            Some(l) => format!("Worked out on this Mac from {}. {l}.", things(self.snap.total())),
            None => format!("Worked out on this Mac from {}.", things(self.snap.total())),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(parts::soft(lead))
            .child(tiles)
            .child(over_time)
            .child(charts)
            .child(charts_two)
            .child(lower)
            .child(parts::faint("Every number here is counted from your own writing. slf counted them on this Mac."))
            .into_any_element()
    }
}
