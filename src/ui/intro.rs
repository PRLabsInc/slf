use gpui::{ClickEvent, Context, FontWeight, div, prelude::*, px};

use super::ask::Intro;
use super::reading::Spot;
use super::theme::p;
use super::{Page, Slf};

enum Piece {
    Text(String),
    Soft(String),
    Pick(&'static str, usize, &'static str),
    Logo(super::logos::Logo),
}

fn noted(s: &str) -> Vec<Piece> {
    let mut out: Vec<Piece> = super::logos::in_text(s).map(Piece::Logo).into_iter().collect();
    out.push(text(s));
    out
}

fn text(s: &str) -> Piece {
    Piece::Text(s.to_string())
}

impl Slf {
    pub fn intro_on(&self) -> bool {
        self.ask.intro != Intro::Off && self.ask.turns.is_empty()
    }

    pub fn intro_asks(&self) -> bool {
        self.intro_on() && self.ask.intro != Intro::Found
    }

    pub fn intro_begin(&mut self, cx: &mut Context<Self>) {
        if self.ask.intro_seen {
            return;
        }
        let forced = if super::offscreen() { std::env::var("SLF_INTRO").ok() } else { None };
        let resume = if forced.is_none() && !self.prefs.welcomed && self.ask.turns.is_empty() {
            match self.prefs.intro_step.as_str() {
                "mail" => Some(Intro::Mail),
                "access" => Some(Intro::Access),
                _ => None,
            }
        } else {
            None
        };
        if let Some(stage) = resume {
            self.ask.intro_seen = true;
            self.ask.intro = stage;
            self.ask.intro_back = true;
            self.ask.intro_said = Some(if stage == Intro::Access { "Yes, do that" } else if self.prefs.intro_home { "Start with my documents" } else { "Just one folder" }.into());
            if self.prefs.intro_home && !Spot::Folders.on(&self.snap.sources) && self.reading.is_none() && self.queue.is_empty() {
                self.queue_read(Spot::Folders, slf::sources::Pick::Folder(slf::writing::home()), cx);
            }
            if self.chat_waits() && !self.setup.running && self.setup.error.is_none() && !self.training.running && self.prefs.model_plan == "slf" {
                self.start_setup(cx);
            }
            return;
        }
        let stage = match forced.as_deref() {
            Some("hello") => Intro::Hello,
            Some("mail") => Intro::Mail,
            Some("access") => Intro::Access,
            Some("found") => Intro::Found,
            Some("model") => Intro::Model,
            Some("own") => Intro::Own,
            _ if self.guided() && self.ask.turns.is_empty() => {
                if self.prefs.model_plan != "slf" && self.prefs.answer == super::prefs::Answer::Own && !self.can_answer() {
                    if self.prefs.model_plan == "own" { Intro::Own } else { Intro::Model }
                } else {
                    Intro::Hello
                }
            }
            _ => {
                self.ask.intro_seen = true;
                return;
            }
        };
        self.ask.intro_seen = true;
        self.ask.intro = stage;
        if stage == Intro::Found {
            self.ask.intro_ack = "No problem.";
            self.ask.intro_said = Some("Not now".into());
            if self.knows.running.is_none() {
                self.ensure_docs(cx);
            }
        }
        if stage == Intro::Mail {
            self.ask.intro_said = Some("Start with my documents".into());
        }
        if stage == Intro::Own && forced.is_none() {
            self.intro_watch(cx);
        }
        if forced.is_none() && self.prefs.model_plan == "slf" && self.chat_waits() && !self.setup.running && self.setup.error.is_none() && !self.training.running {
            self.start_setup(cx);
        }
    }

    pub fn planned_model(&self) -> Option<&'static slf::train::Base> {
        let mac = slf::setup::hardware();
        slf::train::answer_default(&mac).or_else(|| slf::voice::pick_base(&mac))
    }

    fn intro_watch(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
                let go = this
                    .update(cx, |app, cx| {
                        if app.ask.intro != Intro::Own {
                            return false;
                        }
                        app.rescan_models(cx);
                        app.intro_adopt(cx);
                        app.setup.checked = None;
                        if app.can_answer() {
                            app.ask.intro_note = Some(format!("I found {} on this Mac, so I'll think with that.", app.active_model_label().0));
                            app.ask.intro = Intro::Hello;
                            app.model.ensure(app.data.clone(), app.prefs.base.clone());
                        }
                        cx.notify();
                        app.ask.intro == Intro::Own
                    })
                    .unwrap_or(false);
                if !go {
                    break;
                }
            }
        })
        .detach();
    }

    fn intro_adopt(&mut self, cx: &mut Context<Self>) {
        if slf::train::installed(&self.data) || self.setup.running || self.setup.error.is_some() || self.training.running {
            return;
        }
        let mac = slf::setup::hardware();
        let found = slf::models::detect(&slf::writing::home()).into_iter().filter(|f| f.path.is_some() && f.gb <= mac.memory_gb * 0.7).max_by(|a, b| a.gb.total_cmp(&b.gb));
        if let Some(f) = found {
            let base = slf::models::take_in(&slf::train::engine_dir(&self.data).join("models"), &f);
            self.prefs.base = Some(base.id.to_string());
            self.prefs.answer_model = Some(base.id.to_string());
            self.prefs.save(&self.data);
            self.ask.intro_note = Some(format!("I found {} on this Mac. Setting myself up to use it.", base.label()));
            self.fetch_model(Some(base), cx);
        }
    }

    fn intro_download(&mut self, said: &str, cx: &mut Context<Self>) {
        self.prefs.model_plan = "slf".into();
        self.prefs.save(&self.data);
        self.ask.intro_said = Some(said.into());
        self.ask.intro_note = Some("Downloading it now. You can watch it at the bottom, and it only happens once.".into());
        self.ask.intro = Intro::Hello;
        self.setup.error = None;
        self.start_setup(cx);
    }

    pub fn use_served(&mut self, s: slf::models::Served, cx: &mut Context<Self>) {
        self.prefs.model_plan = "own".into();
        self.set_answer(super::prefs::Answer::Served { app: s.app, url: s.url, model: s.model }, cx);
    }

    pub fn open_ollama(&mut self, cx: &mut Context<Self>) {
        std::process::Command::new("/usr/bin/open").args(["-g", "-a", "Ollama"]).spawn().ok();
        self.ask.waking = true;
        let (data, extra) = (self.data.clone(), self.prefs.extra_models.clone());
        cx.spawn(async move |this, cx| {
            for _ in 0..30 {
                cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
                let Ok(found) = super::models_ui::scan_in_background(data.clone(), extra.clone()).recv().await else { continue };
                let best = slf::models::best(&found.iter().filter(|s| s.app == "Ollama").cloned().collect::<Vec<_>>());
                let done = this
                    .update(cx, |app, cx| {
                        app.models.served = found;
                        if let Some(s) = best {
                            app.ask.waking = false;
                            app.use_served(s, cx);
                        }
                        cx.notify();
                        !app.ask.waking
                    })
                    .unwrap_or(true);
                if done {
                    return;
                }
            }
            this.update(cx, |app, cx| {
                app.ask.waking = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn intro_use_running(&mut self, cx: &mut Context<Self>) {
        let Some(s) = slf::models::best(&self.models.served) else {
            self.ask.voice_status = Some("I can't see a model running on this Mac right now.".into());
            return;
        };
        self.prefs.model_plan = "own".into();
        self.ask.intro_said = Some("Use the one already running".into());
        self.ask.intro_note = Some(format!("I'll think with {} in {}, which is already running on this Mac.", s.model, s.app));
        self.set_answer(super::prefs::Answer::Served { app: s.app, url: s.url, model: s.model }, cx);
        self.ask.intro = Intro::Hello;
    }

    pub fn intro_tick(&mut self, cx: &mut Context<Self>) {
        if self.ask.intro == Intro::Access && self.waiting_disk.is_empty() && !(super::offscreen() && std::env::var("SLF_INTRO").is_ok()) {
            self.ask.intro_ack = if self.ask.intro_back { "Welcome back. I can read your mail and messages now, so I've picked up where we left off." } else { "Thank you, I can read them now." };
            self.intro_found(cx);
        }
        if self.ask.intro != Intro::Off && !self.ask.turns.is_empty() {
            self.ask.intro = Intro::Off;
        }
    }

    fn intro_found(&mut self, cx: &mut Context<Self>) {
        self.ask.intro = Intro::Found;
        self.prefs.welcomed = true;
        self.prefs.intro_step.clear();
        self.prefs.save(&self.data);
        if self.knows.running.is_none() {
            self.ensure_docs(cx);
        }
    }

    pub fn intro_pick(&mut self, n: usize, cx: &mut Context<Self>) {
        self.ask.voice_status = None;
        match (self.ask.intro, n) {
            (Intro::Model, 0) => self.intro_download("Get the recommended one", cx),
            (Intro::Own, 1) => self.intro_download("Download your pick after all", cx),
            (Intro::Model, 1) => {
                self.prefs.model_plan = "own".into();
                self.prefs.save(&self.data);
                self.ask.intro_said = Some("I'll pick my own".into());
                self.ask.intro = Intro::Own;
                self.intro_watch(cx);
            }
            (Intro::Model, _) | (Intro::Own, 2) => self.intro_use_running(cx),
            (Intro::Own, _) => self.page = Page::Settings,
            (Intro::Hello, 0) => {
                self.ask.intro_said = Some("Start with my documents".into());
                self.queue_read(Spot::Folders, slf::sources::Pick::Folder(slf::writing::home()), cx);
                self.ask.intro = Intro::Mail;
                self.prefs.intro_home = true;
                self.prefs.intro_step = "mail".into();
                self.prefs.save(&self.data);
            }
            (Intro::Hello, _) => {
                self.ask.intro_said = Some("Just one folder".into());
                self.turn_on(Spot::Folders, cx);
                self.ask.intro = Intro::Mail;
                self.prefs.intro_step = "mail".into();
                self.prefs.save(&self.data);
            }
            (Intro::Mail, 0) => {
                self.ask.intro_said = Some("Yes, do that".into());
                for spot in [Spot::Mail, Spot::Messages] {
                    self.turn_on(spot, cx);
                }
                self.page = Page::Ask;
                if self.waiting_disk.is_empty() {
                    self.ask.intro_ack = "Thank you.";
                    self.intro_found(cx);
                } else {
                    self.open_disk_settings(cx);
                    self.ask.intro = Intro::Access;
                    self.prefs.intro_step = "access".into();
                    self.prefs.save(&self.data);
                }
            }
            (Intro::Mail, _) => {
                self.ask.intro_said = Some("Not now".into());
                self.ask.intro_ack = "No problem.";
                self.intro_found(cx);
            }
            (Intro::Access, 0) => self.open_disk_settings(cx),
            (Intro::Access, _) => {
                self.ask.intro_said = Some("Skip for now".into());
                self.ask.intro_ack = "No problem, you can switch it on later.";
                self.intro_found(cx);
            }
            (Intro::Found, _) => {
                if let Some(q) = self.intro_finding().map(|(_, _, q)| q) {
                    self.ask_example(&q, cx);
                }
            }
            (Intro::Off, _) => {}
        }
        cx.notify();
    }

    pub fn intro_answer(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.intro_asks() {
            return false;
        }
        let said = self.ask.input.read(cx).text().trim().to_lowercase();
        if said.is_empty() {
            return true;
        }
        let has = |words: &[&str]| said.split(|c: char| !c.is_alphanumeric()).any(|w| words.contains(&w));
        let n = if self.ask.intro == Intro::Model {
            if has(&["own", "pick", "choose", "wait", "another", "different", "bigger", "mine", "myself", "no", "not", "later"]) {
                Some(1)
            } else if has(&["running", "use", "that"]) {
                Some(2)
            } else if has(&["yes", "sure", "ok", "okay", "yep", "yeah", "download", "install", "please", "do", "yours", "recommended", "recommend"]) {
                Some(0)
            } else {
                None
            }
        } else if self.ask.intro == Intro::Own {
            if has(&["settings", "open"]) {
                Some(0)
            } else if has(&["running"]) {
                Some(2)
            } else if has(&["download", "install", "yes", "sure", "ok", "okay", "after", "recommended", "recommend"]) {
                Some(1)
            } else {
                None
            }
        } else if self.ask.intro == Intro::Hello {
            if has(&["folder"]) {
                Some(1)
            } else if has(&["documents", "document", "docs", "everything", "all", "yes", "mac", "files", "first"]) {
                Some(0)
            } else {
                None
            }
        } else if has(&["no", "not", "later", "skip", "nope", "don't", "dont"]) {
            Some(1)
        } else if has(&["yes", "sure", "ok", "okay", "do", "yep", "yeah", "again", "open", "please"]) {
            Some(0)
        } else {
            None
        };
        self.ask.input.update(cx, |i, cx| i.set_text("", cx));
        match n {
            Some(n) => self.intro_pick(n, cx),
            None => {
                self.ask.voice_status = Some("Say or type one of the underlined answers.".into());
                cx.notify();
            }
        }
        true
    }

    fn intro_finding(&self) -> Option<(String, String, String)> {
        let now = super::insights::today();
        self.knows.ahead.iter().find(|(d, ..)| slf::rollup::days_between(now, *d) >= 0).map(|(date, line, title, _)| {
            let due = slf::rollup::due_label(slf::rollup::days_between(now, *date)).to_lowercase();
            let name = title.replace(['_', '-'], " ");
            (format!("{} has a date coming up {due}.", slf::writing::clip(&name, 48)), format!("{name}\n{line}"), format!("Tell me the details and renewal dates for {title}"))
        })
    }

    pub fn intro_view(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let p = p();
        let (read, docs) = (self.knows.read(), self.knows.catalog.docs.len());
        let reading = self.reading.as_ref().map(|(_, l)| super::reading::shown(l));
        let mut card: Option<String> = None;
        let running = self.models.served.first().cloned();
        let mut return_paras: Option<Vec<Vec<Piece>>> = None;
        let paras: Vec<Vec<Piece>> = match self.ask.intro {
            Intro::Model => {
                let mac = slf::setup::hardware();
                let plan = match self.planned_model() {
                    Some(b) => vec![Piece::Soft(format!("This Mac has {:.0} GB of memory, so I'd get", mac.memory_gb)), Piece::Logo(super::logos::for_base(b)), Piece::Soft(format!("{}, a {:.1} GB download.", b.label(), b.download_gb))],
                    None => vec![Piece::Soft("I'd download a small one that fits this Mac.".to_string())],
                };
                let hi = vec![text("Hi, I'm slf. I live on this Mac, and nothing you show me ever leaves it.")];
                if let Some(s) = &running {
                    let mut found = Vec::new();
                    if let Some(b) = self.planned_model() {
                        found.push(text("Recommended for you:"));
                        found.push(Piece::Logo(super::logos::for_base(b)));
                        found.push(text(&format!("{}, a {:.1} GB download that fits this Mac's {:.0} GB of memory.", b.label(), b.download_gb, mac.memory_gb)));
                    }
                    found.push(Piece::Soft("I also found".into()));
                    found.push(Piece::Logo(super::logos::for_model_name(&s.model, &s.app)));
                    found.push(Piece::Soft(format!("{} running in", s.model)));
                    found.push(Piece::Logo(if s.app == "Ollama" { super::logos::Logo::Ollama } else { super::logos::for_model_name("", &s.app) }));
                    found.push(Piece::Soft(format!("{} on this Mac.", s.app)));
                    return_paras = Some(vec![hi, found, vec![Piece::Pick("Get the recommended one", 0, ","), Piece::Pick("use the one that's running", 2, ","), text("or"), Piece::Pick("I'll pick my own", 1, "?")]]);
                    Vec::new()
                } else {
                    let mut looked = vec![text("I looked, and there's no AI model on this Mac for me to think with yet.")];
                    looked.extend(plan);
                    vec![hi, looked, vec![Piece::Pick("Get the recommended one", 0, ","), text("or"), Piece::Pick("I'll pick my own", 1, "?")]]
                }
            }
            Intro::Own => {
                let first = match (&self.ask.intro_note, &self.setup.error) {
                    (_, Some(e)) => vec![text("That didn't work."), Piece::Soft(e.lines().next().unwrap_or_default().chars().take(140).collect())],
                    (Some(n), _) if self.setup.running => noted(n),
                    _ => vec![text("Sure. Download any model you like the way you usually do, or choose one in Settings."), Piece::Soft("I'm watching this Mac and I'll pick it up the moment it lands.".into())],
                };
                let mut picks = vec![Piece::Pick("Open Settings", 0, ","), text("or"), Piece::Pick("download my pick after all", 1, if running.is_some() { "," } else { "." })];
                if running.is_some() {
                    picks.push(text("or"));
                    picks.push(Piece::Pick("use the one already running", 2, "."));
                }
                vec![first, picks]
            }
            Intro::Hello | Intro::Off => vec![
                match self.ask.intro_note.as_deref() {
                    Some(n) => noted(n),
                    None => vec![text("Hi, I'm slf. I live on this Mac, and nothing you show me ever leaves it.")],
                },
                vec![text("What should I read first:"), Piece::Pick("your documents", 0, ","), text("or"), Piece::Pick("just one folder", 1, "?")],
            ],
            Intro::Mail => {
                let first = match (reading, docs) {
                    (Some(_), _) => vec![text("Reading now."), Piece::Soft("If macOS asks whether I may open a folder, allow the ones you want me to read.".into())],
                    (None, d) if d > 0 => vec![text("Reading them now."), Piece::Soft(format!("{} of {} so far.", slf::writing::count(read as u64), slf::writing::count(d as u64)))],
                    _ => vec![text("Good, I'll start there.")],
                };
                vec![first, vec![text("I can also learn how you write, from the mail and messages you sent. macOS will ask you once."), Piece::Pick("Yes, do that", 0, ""), text("or"), Piece::Pick("not now", 1, "?")]]
            }
            Intro::Access if self.ask.intro_back => vec![
                vec![text("Welcome back. I still can't read your mail and messages, so Full Disk Access isn't on for slf yet.")],
                vec![text("Everything else you chose is still going."), Piece::Pick("Open it again", 0, ""), text("or"), Piece::Pick("skip for now", 1, ".")],
            ],
            Intro::Access => vec![
                vec![text("System Settings is open at Full Disk Access. Find slf in the list and switch it on."), Piece::Soft("macOS will ask to quit and reopen slf. That's fine, I'll pick up right here.".into())],
                vec![text("I'll carry on by myself as soon as I can read them."), Piece::Pick("Open it again", 0, ""), text("or"), Piece::Pick("skip for now", 1, ".")],
            ],
            Intro::Found => {
                let ack = self.ask.intro_ack;
                match self.intro_finding() {
                    Some((line, proof, _)) => {
                        card = Some(proof);
                        vec![vec![text(ack), text("I've found something already:"), text(&line)], vec![Piece::Pick("Ask me about it", 0, ","), text("or about anything else in your files.")]]
                    }
                    None if docs > 0 => vec![vec![text(ack), text(&format!("I've read {} of {} documents so far.", slf::writing::count(read as u64), slf::writing::count(docs as u64)))], vec![text("Ask me about anything in them.")]],
                    None => vec![vec![text(ack), text("I'm reading now, and I'll keep going while you use your Mac.")], vec![text("Ask me anything, or drop a file here and ask about that.")]],
                }
            }
        };
        let paras = return_paras.take().unwrap_or(paras);
        let mut col = div().w_full().flex().flex_col().gap(px(26.)).pb(px(8.));
        if let Some(said) = &self.ask.intro_said {
            col = col.child(div().text_size(px(14.)).text_color(p.faint).child(said.clone()));
        }
        let mut pick_id = 0usize;
        for para in paras {
            let mut row = div().flex_none().flex().flex_wrap().gap_x(px(6.)).text_size(px(22.)).line_height(px(32.)).font_weight(FontWeight::MEDIUM).text_color(p.text);
            for piece in para {
                match piece {
                    Piece::Text(s) => {
                        for w in s.split_whitespace() {
                            row = row.child(div().flex_none().child(w.to_string()));
                        }
                    }
                    Piece::Soft(s) => {
                        for w in s.split_whitespace() {
                            row = row.child(div().flex_none().text_color(p.faint).child(w.to_string()));
                        }
                    }
                    Piece::Logo(l) => {
                        row = row.child(div().flex_none().h(px(32.)).flex().items_center().child(super::logos::view(l, 22.)));
                    }
                    Piece::Pick(label, n, tail) => {
                        pick_id += 1;
                        row = row.child(
                            div().flex_none().flex().child(
                                div()
                                    .id(("intro-pick", pick_id))
                                    .border_b_2()
                                    .border_color(p.accent)
                                    .cursor_pointer()
                                    .hover(move |s| s.text_color(p.accent))
                                    .child(label)
                                    .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.intro_pick(n, cx))),
                            )
                            .child(tail),
                        );
                    }
                }
            }
            col = col.child(row);
        }
        if let Some(proof) = card {
            let (title, line) = proof.split_once('\n').unwrap_or((&proof, ""));
            col = col.child(
                div()
                    .flex_none()
                    .w(px(260.))
                    .p(px(12.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(p.line)
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(slf::writing::clip(title, 60)))
                    .child(div().text_size(px(12.)).line_height(px(17.)).text_color(p.soft).child(slf::writing::clip(line, 110))),
            );
        }
        col
    }

    pub fn progress_row(&mut self) -> Option<gpui::Div> {
        let p = p();
        let waking = self.chat_waits() && self.setup.running;
        let said = self.reading.as_ref().and_then(|(_, line)| line.split_once(". ").map(|(_, rest)| rest.trim_end_matches('.').to_string())).unwrap_or_default();
        let counted = said.split_once(", ").and_then(|(_, tail)| tail.split_once(" of ")).and_then(|(a, b)| Some((a.replace(',', "").trim().parse::<f32>().ok()?, b.replace(',', "").trim().parse::<f32>().ok()?))).filter(|(_, b)| *b > 0.0);
        let finding = (self.reading.is_some() && counted.is_none()) || !self.queue.is_empty();
        let (read, docs) = (self.knows.read(), self.knows.catalog.docs.len());
        let learning = self.knows.running.is_some() || counted.is_some();
        if !waking && !finding && !learning {
            return None;
        }
        let awake = !self.chat_waits();
        let found = (docs > 0 || counted.is_some()) && !finding;
        let (share, detail) = if let Some((a, b)) = counted {
            {
                let capped = b as usize == slf::writing::MAX_NOTE_FILES;
                let of = if capped { format!("your {} newest files", slf::writing::count(b as u64)) } else { slf::writing::count(b as u64) };
                (Some(a / b), format!("{} of {of} · {}%", slf::writing::count(a as u64), (a / b * 100.0).round() as u32))
            }
        } else if learning && docs > 0 {
            let share = read as f32 / docs as f32;
            (Some(share), format!("{} of {} read · {}%", slf::writing::count(read as u64), slf::writing::count(docs as u64), (share * 100.0).round() as u32))
        } else if let (true, Some(f)) = (waking, self.setup.fetch) {
            (Some(f), format!("{} · {}%", self.setup.line, (f * 100.0).round() as u32))
        } else if self.reading.is_some() {
            (None, said.split_once(", ").map(|(_, tail)| tail.to_string()).unwrap_or(said.clone()))
        } else {
            (None, String::new())
        };
        let step = |name: &'static str, done: bool, now: bool| {
            div().flex().items_center().gap(px(5.)).text_color(if now { p.text } else { p.faint }).when(done, |d| d.child(super::parts::icon("check", 11., p.faint))).child(name)
        };
        let trail = div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(step("Waking up", awake, waking))
            .child(step("Finding your files", found, finding))
            .child(step("Reading them", false, learning))
            .child(step("Ready", false, false));
        Some(
            div()
                .w_full()
                .max_w(px(780.))
                .px(px(14.))
                .pb(px(4.))
                .flex()
                .flex_col()
                .gap(px(7.))
                .text_size(px(12.))
                .child(div().flex().items_center().justify_between().child(trail).child(div().flex().items_center().gap(px(6.)).text_color(p.soft).children(super::logos::in_text(&detail).map(|l| super::logos::view(l, 14.))).child(detail)))
                .child(div().w_full().h(px(2.)).rounded(px(1.)).bg(p.line).child(div().h_full().rounded(px(1.)).bg(p.accent).w(gpui::relative(share.unwrap_or(0.04).clamp(0.04, 1.0))))),
        )
    }
}
