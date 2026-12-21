use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    AnyElement, App, Application, Bounds, ClickEvent, Context, FontWeight, SharedString, TitlebarOptions, Window, WindowBounds, WindowOptions, div, point,
    prelude::*, px, size,
};

use slf::writing::Access;

mod about;
mod ask;
mod bar;
mod chart;
mod data;
mod guide;
mod home;
mod insights;
mod intro;
mod learned;
mod learning;
mod logos;
mod model;
mod models_ui;
mod notify;
mod panel;
mod parts;
mod prefs;
mod reading;
mod settings;
mod text_input;
mod theme;
mod training;
mod waiting;
mod write;

use data::{Range, Snapshot};
use reading::Spot;
use training::{Live, Training};

const SANS: &str = ".SystemUIFont";

fn super_offscreen_mail() -> bool {
    offscreen() && std::env::var("SLF_MAIL_CHOOSE").is_ok()
}

gpui::actions!(slf, [Quit, NewChat, GoChat, GoLife, GoLibrary, GoSettings, GoAbout, CheckUpdates, ToggleSidebar, StopAsk, GoBack]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Home,
    Waiting,
    Ask,
    Write,
    Learned,
    Insights,
    Documents,
    Settings,
    About,
}

impl Page {
    pub const NAV: [Page; 3] = [Page::Ask, Page::Insights, Page::Documents];
    pub const ALL: [Page; 9] = [Page::Home, Page::Waiting, Page::Ask, Page::Write, Page::Insights, Page::Documents, Page::Learned, Page::Settings, Page::About];

    pub fn label(self) -> &'static str {
        match self {
            Page::Home => "Home",
            Page::Waiting => "Waiting on you",
            Page::Ask => "Chat",
            Page::Write => "Write",
            Page::Learned => "What slf read",
            Page::Insights => "Life",
            Page::Documents => "Library",
            Page::Settings => "Settings",
            Page::About => "About",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Page::Home => "home",
            Page::Waiting => "waiting",
            Page::Ask => "ask",
            Page::Write => "write",
            Page::Learned => "learned",
            Page::Insights => "insights",
            Page::Documents => "documents",
            Page::Settings => "settings",
            Page::About => "about",
        }
    }

    pub fn nav(self) -> Page {
        match self {
            Page::Home => Page::Insights,
            Page::Learned => Page::Documents,
            other => other,
        }
    }

    pub fn named(name: &str) -> Option<Page> {
        let n = name.trim().to_ascii_lowercase();
        Page::ALL.into_iter().find(|p| p.label().to_ascii_lowercase() == n || format!("{p:?}").to_ascii_lowercase() == n)
    }
}

pub struct Slf {
    pub page: Page,
    pub nav_history: Vec<Page>,
    pub recent_open: bool,
    pub recent_shut: Option<std::time::Instant>,
    pub recent_forget: Option<Option<usize>>,
    pub mail_choosing: bool,
    pub data: PathBuf,
    pub snap: Snapshot,
    pub forced: Option<bool>,
    pub range: Range,
    pub prefs: prefs::Prefs,
    pub training: Training,
    pub setup: training::Setup,
    pub reading: Option<(Spot, String)>,
    pub reading_pick: Option<slf::sources::Pick>,
    pub queue: Vec<(Spot, slf::sources::Pick)>,
    pub waiting_disk: BTreeSet<Spot>,
    pub lost_access: bool,
    pub notice: Option<String>,
    pub advanced: bool,
    pub all_languages: bool,
    #[allow(dead_code)]
    pub pick_open: bool,
    pub watching_access: bool,
    pub ask: ask::Ask,
    pub knows: insights::Knows,
    pub write: write::Write,
    pub waiting: waiting::Waiting,
    pub learned: learned::Learned,
    pub find: gpui::Entity<text_input::TextInput>,
    pub label_input: gpui::Entity<text_input::TextInput>,
    pub models: models_ui::ModelsUi,
    pub model: model::Model,
    pub updates: about::Updates,
    pub fresh: Option<slf::sources::Keeper>,
}

impl Slf {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let data = slf::store::data_dir();
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        window.on_window_should_close(cx, |_, cx| {
            if slf::train::TRAINING.load(std::sync::atomic::Ordering::SeqCst) {
                cx.hide();
                return false;
            }
            true
        });
        cx.observe_window_activation(window, |app: &mut Slf, window, cx| {
            if window.is_window_active() {
                app.came_back(cx);
            }
        })
        .detach();
        let limits = prefs::Prefs::load(&data);
        slf::setup::set_limits(limits.memory_cap_gb, limits.work_level);
        let mut app = Slf {
            page: std::env::var("SLF_PAGE").ok().and_then(|p| Page::named(&p)).unwrap_or(Page::Ask),
            nav_history: Vec::new(),
            recent_open: false,
            recent_shut: None,
            recent_forget: None,
            mail_choosing: super_offscreen_mail(),
            prefs: prefs::Prefs::load(&data),
            knows: insights::Knows::load(&data),
            ask: ask::Ask::new(&data, cx),
            data,
            snap: Snapshot::default(),
            forced: theme::chosen(&limits.look),
            range: Range::Year,
            training: Training::default(),
            setup: training::Setup::default(),
            reading: None,
            reading_pick: None,
            queue: Vec::new(),
            waiting_disk: BTreeSet::new(),
            lost_access: false,
            notice: None,
            advanced: false,
            all_languages: false,
            pick_open: false,
            watching_access: false,
            write: write::Write::new(cx),
            waiting: waiting::Waiting::new(cx),
            learned: learned::Learned::new(cx),
            label_input: {
                let input = cx.new(|cx| text_input::TextInput::new("Your own label", 40, cx));
                cx.subscribe(&input, |app: &mut Slf, _, ev: &text_input::InputEvent, cx| {
                    if let text_input::InputEvent::Submit = ev
                        && let Some(file) = app.knows.open.clone()
                    {
                        app.label_doc(&file, cx);
                    }
                })
                .detach();
                input
            },
            find: {
                let find = cx.new(|cx| text_input::TextInput::new("Find any document: a name, a client, a year, a word inside it", 200, cx));
                cx.subscribe(&find, |app: &mut Slf, _, ev: &text_input::InputEvent, cx| {
                    if let text_input::InputEvent::Changed(t) = ev {
                        app.knows.query = t.clone();
                        app.knows.open = None;
                        app.ensure_index(cx);
                        cx.notify();
                    }
                })
                .detach();
                find
            },
            models: models_ui::ModelsUi::new(cx),
            model: cx.global::<panel::Shared>().model.clone(),
            fresh: None,
            updates: about::Updates::default(),
        };
        app.ensure_docs(cx);
        let private = app.data.clone();
        cx.spawn(async move |this, cx| {
            let closed = cx.background_executor().spawn(async move { slf::sources::close_private_folders(&private) }).await;
            if closed.is_ok_and(|changed| changed) {
                this.update(cx, |app, cx| app.reload_memory(cx)).ok();
            }
        })
        .detach();
        cx.on_app_quit(|_, _| {
            about::finish_on_quit();
            async {}
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(20)).await;
                let alive = this.update(cx, |app: &mut Slf, cx| {
                    if slf::store::Settings::load(&app.data).check_on_launch {
                        app.check_updates(true, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor().timer(std::time::Duration::from_secs(6 * 60 * 60)).await;
            }
        })
        .detach();
        if !offscreen() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
                for round in 0..400u32 {
                    let started = this
                        .update(cx, |app: &mut Slf, cx| {
                            if app.knows.running.is_some() || !app.knows.loaded || app.knows.held || app.training.running {
                                return false;
                            }
                            if app.knows.read() >= app.knows.catalog.docs.len() {
                                return true;
                            }
                            app.read_now(cx);
                            if app.knows.running.is_none() {
                                app.knows.error = None;
                            }
                            false
                        })
                        .unwrap_or(true);
                    if started {
                        break;
                    }
                    cx.background_executor().timer(std::time::Duration::from_secs(if round < 10 { 60 } else { 300 })).await;
                }
            })
            .detach();
        }
        if offscreen() {
            app.knows.tab = std::env::var("SLF_TAB").ok().and_then(|t| t.parse().ok()).unwrap_or(0);
            app.knows.year = std::env::var("SLF_YEAR").ok().and_then(|t| t.parse().ok());
            app.knows.series = std::env::var("SLF_SERIES").ok();
            app.knows.query = std::env::var("SLF_FIND").unwrap_or_default();
            app.knows.tag = std::env::var("SLF_TAG").ok().and_then(|t| slf::catalog::TAGS.iter().map(|(k, _)| *k).find(|k| *k == t));
        }
        if offscreen() && std::env::var("SLF_FAKE_TRAINING").is_ok_and(|v| v == "running") {
            app.training = Training { running: true, line: "Learning your style".into(), progress: Some(slf::train::Progress { step: 252, steps: 600, loss: Some(1.9), valid_loss: None }), losses: vec![3.1, 2.7, 2.4, 2.2, 2.05, 1.97, 1.9], planned: Some((std::time::Instant::now(), 1440)), ..Default::default() };
        }
        if !offscreen() {
            let (tx, rx) = smol::channel::unbounded::<()>();
            app.fresh = Some(slf::sources::keep_fresh(app.data.clone(), move |_| {
                tx.try_send(()).ok();
            }));
            cx.spawn(async move |this, cx| {
                while rx.recv().await.is_ok() {
                    if this.update(cx, |app, cx| app.reload(cx)).is_err() {
                        return;
                    }
                }
            })
            .detach();
        }
        app.snap = data::load(&app.data, slf::train::now());
        app.tick(cx);
        if !offscreen() {
            app.resume_access(cx);
        }
        app.rescan_models(cx);
        if (!offscreen() || std::env::var("SLF_SETUP").is_ok()) && !app.can_answer() {
            if app.prefs.model_plan == "slf" {
                app.start_setup(cx);
            }
        } else if (!offscreen() || std::env::var("SLF_SETUP").is_ok())
            && app.prefs.model_plan != "own"
            && app.prefs.answer == prefs::Answer::Own
            && app.prefs.answer_model.is_none()
            && !slf::llama::ready(&app.data)
            && let Some(a) = slf::train::answer_default(&slf::setup::hardware())
            && !slf::voice::downloaded(&slf::train::engine_dir(&app.data).join("models"), a)
        {
            app.fetch_model(Some(a), cx);
        }
        if !offscreen() && app.can_answer() {
            app.model.ensure(app.data.clone(), app.prefs.base.clone());
            let m = app.model.clone();
            cx.spawn(async move |this, cx| {
                for _ in 0..40 {
                    cx.background_executor().timer(Duration::from_millis(500)).await;
                    let ready = !matches!(m.get(), model::State::Starting);
                    let _ = this.update(cx, |_, cx| cx.notify());
                    if ready {
                        break;
                    }
                }
            })
            .detach();
        }
        if offscreen()
            && let Ok(name) = std::env::var("SLF_ADD_MODEL")
        {
            app.models.add.update(cx, |i, cx| i.set_text(&name, cx));
            app.add_answer_model(cx);
        }
        if offscreen()
            && let Ok(q) = std::env::var("SLF_SHOT_ASK")
        {
            app.ask_example(&q, cx);
        }
        if offscreen() && std::env::var("SLF_READ_DOCS").is_ok() {
            app.ensure_docs(cx);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(20)).await;
                this.update(cx, |app, cx| {
                    app.knows.held = false;
                    app.read_now(cx);
                })
                .ok();
            })
            .detach();
        }
        if offscreen()
            && let Ok(file) = std::env::var("SLF_CLICKS")
        {
            cx.spawn_in(window, async move |_, cx| {
                let mut done = 0usize;
                loop {
                    cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
                    let lines: Vec<String> = std::fs::read_to_string(&file).unwrap_or_default().lines().map(str::to_string).collect();
                    for line in lines.iter().skip(done) {
                        let bits: Vec<&str> = line.splitn(2, ' ').collect();
                        let rest = bits.get(1).copied().unwrap_or_default().to_string();
                        let nums: Vec<f32> = rest.split_whitespace().filter_map(|n| n.parse().ok()).collect();
                        let at = gpui::point(px(nums.first().copied().unwrap_or(0.)), px(nums.get(1).copied().unwrap_or(0.)));
                        let verb = bits.first().copied().unwrap_or_default().to_string();
                        let (x, y): (f32, f32) = (at.x.into(), at.y.into());
                        match verb.as_str() {
                            "target" => replay::SMALL.store(rest.trim() == "panel", std::sync::atomic::Ordering::SeqCst),
                            "click" => {
                                replay::pointer(5, x, y);
                                replay::pointer(1, x, y);
                                replay::pointer(2, x, y);
                            }
                            "move" => replay::pointer(5, x, y),
                            "scroll" => replay::scroll(x, y, nums.get(2).copied().unwrap_or(0.) as i32),
                            "menu" => replay::menu(&rest),
                            _ => {
                                cx.update(|window, cx| match verb.as_str() {
                                    "type" => {
                                        for ch in rest.chars() {
                                            window.dispatch_keystroke(gpui::Keystroke { modifiers: Default::default(), key: ch.to_string(), key_char: Some(ch.to_string()) }, cx);
                                        }
                                    }
                                    "action" => match rest.as_str() {
                                        "about" => window.dispatch_action(Box::new(GoAbout), cx),
                                        "updates" => window.dispatch_action(Box::new(CheckUpdates), cx),
                                        "settings" => window.dispatch_action(Box::new(GoSettings), cx),
                                        _ => {}
                                    },
                                    "key" => {
                                        if let Ok(k) = gpui::Keystroke::parse(&rest) {
                                            window.dispatch_keystroke(k, cx);
                                        }
                                    }
                                    _ => {}
                                })
                                .ok();
                            }
                        }
                        cx.background_executor().timer(std::time::Duration::from_millis(120)).await;
                    }
                    done = lines.len();
                }
            })
            .detach();
        }
        if offscreen()
            && let Ok(file) = std::env::var("SLF_PASTE_FILE")
            && let Ok(bytes) = std::fs::read(&file)
        {
            app.ask.input.update(cx, |i, cx| i.paste_image("png", bytes, cx));
        }
        if offscreen()
            && let Ok(script) = std::env::var("SLF_INTRO_SAY")
        {
            let lines: Vec<String> = script.split('|').map(str::to_string).collect();
            cx.spawn(async move |this, cx| {
                for line in lines {
                    cx.background_executor().timer(std::time::Duration::from_secs(8)).await;
                    while this.update(cx, |app, _| app.ask.turns.last().is_some_and(|t| t.busy)).unwrap_or(false) {
                        cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                    }
                    this.update(cx, |app, cx| {
                        app.ask.input.update(cx, |i, cx| i.set_text(&line, cx));
                        app.ask_now(cx);
                    })
                    .ok();
                }
            })
            .detach();
        }
        if offscreen()
            && let Some(wait) = std::env::var("SLF_SPEAK_STOP").ok().and_then(|s| s.parse::<u64>().ok())
        {
            let send = std::env::var("SLF_SPEAK_SEND").is_ok();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(wait)).await;
                this.update(cx, |app, cx| if send { app.ask_now(cx) } else { app.toggle_mic(cx) }).ok();
            })
            .detach();
        }
        if offscreen()
            && let Ok(folder) = std::env::var("SLF_READ_FOLDER")
        {
            app.queue_read(Spot::Folders, slf::sources::Pick::Folder(std::path::PathBuf::from(folder)), cx);
        }
        if slf::setup::hardware().memory_gb >= 24.0 {
            slf::memos::warmup_cohere(&app.data);
        }
        if offscreen() && std::env::var("SLF_SPEAK_FILE").is_ok() {
            let wait = std::env::var("SLF_SPEAK_AFTER").ok().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(wait)).await;
                this.update(cx, |app, cx| app.toggle_mic(cx)).ok();
            })
            .detach();
        }
        app
    }

    fn resume_access(&mut self, cx: &mut Context<Self>) {
        let lost: Vec<Spot> = [Spot::Mail, Spot::Messages].into_iter().filter(|s| s.on(&self.snap.sources) && reading::access(*s) == Access::Missing).collect();
        self.lost_access = !lost.is_empty();
        let pending: Vec<Spot> = self.prefs.pending_access.iter().filter_map(|n| Spot::ALL.into_iter().find(|s| s.name() == n)).chain(lost.iter().copied()).collect();
        if pending.is_empty() {
            return;
        }
        for spot in pending {
            self.waiting_disk.insert(spot);
        }
        self.came_back(cx);
        if !self.waiting_disk.is_empty() && !self.lost_access {
            if self.prefs.welcomed || self.prefs.intro_step.is_empty() {
                self.page = Page::Settings;
            }
            self.watch_access(cx);
        }
    }

    fn remember_pending(&mut self) {
        let names: Vec<String> = self.waiting_disk.iter().map(|s| s.name().to_string()).collect();
        if names != self.prefs.pending_access {
            self.prefs.pending_access = names;
            self.prefs.save(&self.data);
        }
    }

    pub fn needs_accessibility(&self) -> bool {
        self.prefs.use_selection && !bar::trusted()
    }

    pub fn watch_access(&mut self, cx: &mut Context<Self>) {
        if self.watching_access {
            return;
        }
        self.watching_access = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                let more = this.update(cx, |app, cx| {
                    app.came_back(cx);
                    let more = !app.waiting_disk.is_empty() || app.needs_accessibility();
                    if !more {
                        app.watching_access = false;
                    }
                    more
                });
                if !matches!(more, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    fn granted_after_restart() -> bool {
        std::env::current_exe().ok().and_then(|exe| std::process::Command::new(exe).arg("--probe-disk").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().ok()).is_some_and(|s| s.success())
    }

    fn reopen_self(&mut self, cx: &mut Context<Self>) {
        self.remember_pending();
        let Some(bundle) = std::env::current_exe().ok().and_then(|e| e.ancestors().nth(3).map(|p| p.to_path_buf())).filter(|b| b.extension().is_some_and(|x| x == "app")) else {
            return;
        };
        let script = format!("while kill -0 {} 2>/dev/null; do sleep 0.2; done; /usr/bin/open --env SLF_REOPENED=1 \"$0\"", std::process::id());
        if std::process::Command::new("/bin/sh").arg("-c").arg(script).arg(bundle).spawn().is_ok() {
            cx.quit();
        }
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let data = self.data.clone();
        cx.spawn(async move |this, cx| {
            let now = slf::train::now();
            let snap = cx.background_executor().spawn(async move { data::load(&data, now) }).await;
            this.update(cx, |app, cx| {
                app.snap = snap;
                if app.snap.trained() && !app.training.running {
                    app.tell_ready();
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(600)).await;
                if this.update(cx, |app, cx| app.reload(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn came_back(&mut self, cx: &mut Context<Self>) {
        if self.waiting_disk.is_empty() {
            if self.notice.is_some() && self.prefs.use_selection && bar::trusted() && self.notice.as_deref().is_some_and(|n| n.contains("Accessibility")) {
                self.notice = None;
                cx.notify();
            }
            return;
        }
        let wanted: Vec<Spot> = self.waiting_disk.iter().copied().collect();
        for spot in wanted {
            if reading::access(spot) == Access::Granted {
                self.waiting_disk.remove(&spot);
        self.remember_pending();
                if let Some(pick) = reading::pick(spot, None) {
                    self.queue_read(spot, pick, cx);
                }
            }
        }
        self.remember_pending();
        if self.waiting_disk.is_empty() {
            if self.needs_accessibility() {
                cx.open_url(bar::ACCESSIBILITY_URL);
            }
        } else if self.waiting_disk.iter().any(|s| matches!(s, Spot::Mail | Spot::Messages)) && std::env::var_os("SLF_REOPENED").is_none() && Self::granted_after_restart() {
            self.reopen_self(cx);
            return;
        }
        cx.notify();
    }

    pub fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page != page {
            self.nav_history.push(self.page);
            if self.nav_history.len() > 30 {
                self.nav_history.remove(0);
            }
        }
        self.switch_page(page, cx);
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.nav_history.pop() {
            self.switch_page(prev, cx);
        }
    }

    fn switch_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page != page {
            page_scroll_to(0.);
        }
        self.page = page;
        self.notice = None;
        if matches!(page, Page::Insights | Page::Documents | Page::Home | Page::Learned) && self.knows.running.is_none() {
            self.ensure_docs(cx);
        }
        if page == Page::Documents {
            self.ensure_index(cx);
        }
        cx.notify();
    }

    pub fn queue_read(&mut self, spot: Spot, pick: slf::sources::Pick, cx: &mut Context<Self>) {
        if self.reading.as_ref().is_some_and(|(s, _)| *s == spot) || self.queue.iter().any(|(s, p)| *s == spot && *p == pick) {
            return;
        }
        self.notice = None;
        self.queue.push((spot, pick));
        self.next_read(cx);
    }

    fn next_read(&mut self, cx: &mut Context<Self>) {
        if self.reading.is_some() || self.queue.is_empty() {
            return;
        }
        let (spot, pick) = self.queue.remove(0);
        let label = reading::label(spot, &pick);
        self.reading = Some((spot, format!("{label}.")));
        self.reading_pick = Some(pick.clone());
        let rx = reading::start(self.data.clone(), spot, pick);
        cx.spawn(async move |this, cx| {
            while let Ok(r) = rx.recv().await {
                let done = matches!(r, reading::Read::Done(_));
                this.update(cx, |app, cx| {
                    match r {
                        reading::Read::Say(s) => app.reading = Some((spot, format!("{label}. {s}"))),
                        reading::Read::Done(Ok(line)) => {
                            app.reading = None;
                            app.reading_pick = None;
                            app.notice = Some(line);
                        }
                        reading::Read::Done(Err(e)) => {
                            app.reading = None;
                            app.reading_pick = None;
                            app.notice = Some(e);
                        }
                    }
                    if done {
                        app.reload(cx);
                        app.next_read(cx);
                    }
                    cx.notify();
                })
                .ok();
                if done {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn turn_on(&mut self, spot: Spot, cx: &mut Context<Self>) {
        if !spot.available() {
            return;
        }
        if spot.needs_disk() {
            match reading::access(spot) {
                Access::Granted => {}
                Access::Missing => {
                    self.waiting_disk.insert(spot);
                    self.remember_pending();
                    self.watch_access(cx);
                    self.page = Page::Settings;
                    cx.notify();
                    return;
                }
                Access::Absent => {
                    self.notice = Some(format!("{} isn't set up on this Mac, so there is nothing to read yet.", spot.name()));
                    cx.notify();
                    return;
                }
            }
        }
        let no_vault = spot == Spot::Obsidian && slf::obsidian::vaults().is_empty();
        match spot {
            Spot::Folders | Spot::ChatGpt | Spot::Claude | Spot::OtherMail | Spot::Obsidian if spot != Spot::Obsidian || no_vault => {
                let folder = matches!(spot, Spot::Folders | Spot::Obsidian);
                let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: !folder,
                    directories: folder || spot == Spot::OtherMail,
                    multiple: false,
                    prompt: Some(if spot == Spot::Obsidian { "Learn from this vault".into() } else if folder { "Learn from this folder".into() } else if spot == Spot::OtherMail { "Learn from this mail".into() } else { "Learn from this export".into() }),
                });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(paths))) = rx.await
                        && let Some(path) = paths.into_iter().next()
                    {
                        this.update(cx, |app, cx| {
                            if let Some(pick) = reading::pick(spot, Some(path)) {
                                app.queue_read(spot, pick, cx);
                            }
                        })
                        .ok();
                    }
                })
                .detach();
            }
            Spot::Obsidian => {
                for vault in slf::obsidian::vaults() {
                    self.queue_read(spot, slf::sources::Pick::Folder(vault), cx);
                }
            }
            _ => {
                if let Some(pick) = reading::pick(spot, None) {
                    self.queue_read(spot, pick, cx);
                }
            }
        }
        cx.notify();
    }

    pub fn turn_off(&mut self, spot: Spot, cx: &mut Context<Self>) {
        self.waiting_disk.remove(&spot);
        let ids = spot.ids(&self.snap.sources);
        let data = self.data.clone();
        self.knows.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        cx.spawn(async move |this, cx| {
            let said = cx
                .background_executor()
                .spawn(async move {
                    let mut last = String::new();
                    for id in ids {
                        match slf::sources::turn_off(&data, &id) {
                            Ok(s) => last = s,
                            Err(e) => last = e.to_string(),
                        }
                    }
                    last
                })
                .await;
            this.update(cx, |app, cx| {
                app.notice = (!said.is_empty()).then_some(said);
                app.reload_memory(cx);
            })
            .ok();
        })
        .detach();
    }

    fn reload_memory(&mut self, cx: &mut Context<Self>) {
        self.ask.index = None;
        self.ask.index_of.clear();
        ask::drop_shared();
        self.knows.loaded = false;
        self.ensure_docs(cx);
        self.reload(cx);
    }

    pub fn toggle(&mut self, spot: Spot, cx: &mut Context<Self>) {
        if spot.on(&self.snap.sources) || self.waiting_disk.contains(&spot) {
            self.turn_off(spot, cx);
        } else {
            self.turn_on(spot, cx);
        }
    }

    pub fn open_disk_settings(&mut self, cx: &mut Context<Self>) {
        cx.open_url(slf::writing::FULL_DISK_URL);
    }


    pub fn start_training_quietly(&mut self, cx: &mut Context<Self>) {
        if self.training.running {
            return;
        }
        notify::ask();
        self.knows.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        self.model.restart();
        let mac = slf::setup::hardware();
        let planned = self.prefs.base.as_deref().and_then(slf::train::base).filter(|b| slf::train::fits(b, &mac)).or_else(|| slf::voice::pick_base(&mac)).map(|b| {
            let steps = slf::estimate::fitted_steps(slf::store::Settings::load(&self.data).training().steps, self.snap.total());
            slf::estimate::seconds(b, &mac, logos::chars_for(&self.data, self.snap.total()), steps, slf::estimate::load(&self.data))
        });
        self.training = Training { running: true, line: "Getting ready".into(), planned: planned.map(|s| (std::time::Instant::now(), s)), ..Default::default() };
        bar::set_title(&self.training.bar_title());
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let more = this.update(cx, |app, cx| {
                    bar::set_title(&app.training.bar_title());
                    if app.training.running {
                        cx.notify();
                    }
                    app.training.running
                });
                if !matches!(more, Ok(true)) {
                    bar::set_title("");
                    return;
                }
            }
        })
        .detach();
        let (rx, slot) = training::start(self.data.clone(), self.prefs.base.clone());
        self.training.stop = Some(slot);
        cx.spawn(async move |this, cx| {
            while let Ok(l) = rx.recv().await {
                let done = matches!(l, Live::Done(_));
                this.update(cx, |app, cx| {
                    app.training.apply(l);
                    bar::set_title(&app.training.bar_title());
                    if done {
                        bar::set_title("");
                        app.reload(cx);
                    }
                    cx.notify();
                })
                .ok();
                if done {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub fn can_answer(&mut self) -> bool {
        if self.prefs.answer != prefs::Answer::Own || self.setup.ok {
            return true;
        }
        if self.setup.checked.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return false;
        }
        self.setup.checked = Some(std::time::Instant::now());
        self.setup.ok = training::can_answer(&self.data, self.prefs.base.as_deref());
        self.setup.ok
    }

    pub fn chat_waits(&mut self) -> bool {
        !self.can_answer() || (self.training.running && self.prefs.answer == prefs::Answer::Own)
    }

    pub fn start_setup(&mut self, cx: &mut Context<Self>) {
        self.fetch_model(None, cx);
    }

    pub fn fetch_model(&mut self, exact: Option<&'static slf::train::Base>, cx: &mut Context<Self>) {
        if self.setup.running || self.training.running {
            return;
        }
        let was_ok = self.setup.ok;
        self.setup = training::Setup { running: true, line: "Getting ready".into(), ok: was_ok, ..Default::default() };
        let rx = training::prepare(self.data.clone(), self.prefs.base.clone(), exact);
        cx.spawn(async move |this, cx| {
            while let Ok(l) = rx.recv().await {
                let done = matches!(l, Live::Done(_));
                this.update(cx, |app, cx| {
                    match l {
                        Live::Say(s) => {
                            if exact.is_some() {
                                app.models.note = Some(format!("Getting {s}"));
                            }
                            app.setup.line = s;
                        }
                        Live::Fetch(f) => {
                            app.setup.fetch = Some(f.clamp(0.0, 1.0));
                            if exact.is_some() {
                                app.models.note = Some(format!("Downloading {} · {}%", app.setup.line, (f * 100.0).round() as u32));
                            }
                        }
                        Live::Done(err) => {
                            app.setup.running = false;
                            app.setup.error = err;
                            app.setup.checked = None;
                            if let Some(b) = exact {
                                app.models.note = Some(match &app.setup.error {
                                    None => format!("{} is ready. Chat answers with it now.", b.label()),
                                    Some(e) => format!("{} did not download. Check that this Mac is online and that the name is right. {}", b.label(), e.lines().next().unwrap_or_default().chars().take(140).collect::<String>()),
                                });
                            }
                            if app.setup.error.is_none() && app.can_answer() {
                                app.model.switch();
                                app.model.ensure(app.data.clone(), app.prefs.base.clone());
                            }
                        }
                        _ => {}
                    }
                    cx.notify();
                })
                .ok();
                if done {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub fn stop_training(&mut self, cx: &mut Context<Self>) {
        if let Some(slot) = &self.training.stop {
            training::stop(slot);
        }
        self.training.line = "Stopping".into();
        cx.notify();
    }

    fn status(&self) -> (String, String, bool) {
        let s = &self.snap;
        if self.training.running {
            let line = match (self.training.paused(), self.training.left_secs()) {
                (false, Some(secs)) => format!("{} · {} left", self.training.step_line(), slf::estimate::label(secs)),
                _ => self.training.step_line(),
            };
            return (self.training.headline(), line, true);
        }
        if let Some(status_msg) = &self.knows.running {
            let (read, total) = (self.knows.read(), self.knows.catalog.docs.len());
            let detail = if read > 0 {
                format!("{} of {} read", slf::writing::count(read as u64), slf::writing::count(total as u64))
            } else {
                status_msg.clone()
            };
            return ("Reading files".into(), detail, true);
        }
        if let Some((_, line)) = &self.reading {
            return ("Syncing".into(), reading::shown(line), true);
        }
        let docs = self.knows.catalog.docs.len();
        if docs > 0 || s.total() > 0 {
            let summary = match (docs, s.total()) {
                (d, t) if d > 0 && t > 0 => format!("{} docs · {} messages", slf::writing::count(d as u64), slf::writing::count(t as u64)),
                (d, _) if d > 0 => format!("{} docs on this Mac", slf::writing::count(d as u64)),
                (_, t) => format!("{} items on this Mac", slf::writing::count(t as u64)),
            };
            return ("Private · Local".into(), summary, false);
        }
        ("Private · Local".into(), "Add files in Settings".into(), false)
    }

    fn topbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::p();
        let current = self.page.nav();
        let waiting = self.open_waiting().len();
        let chip = |page: Page, cx: &mut Context<Self>| {
            let on = current == page;
            div()
                .id(page.label())
                .h(px(28.))
                .px(px(12.))
                .rounded(px(14.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .text_color(if on { p.text } else { p.soft })
                .when(on, |d| d.bg(p.hover).font_weight(FontWeight::MEDIUM))
                .when(!on, |d| d.hover(move |s| s.text_color(p.text)))
                .child(page.label())
                .when(page == Page::Waiting && waiting > 0, |d| d.child(parts::badge(waiting.to_string())))
                .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                    app.recent_open = false;
                    app.go(page, cx);
                }))
        };
        let glyph = |page: Page, cx: &mut Context<Self>| {
            let on = current == page;
            div()
                .id(page.label())
                .size(px(28.))
                .rounded(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(on, |d| d.bg(p.hover))
                .hover(move |s| s.bg(p.hover))
                .child(parts::icon(page.icon(), 15., if on { p.text } else { p.soft }))
                .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                    app.recent_open = false;
                    app.go(page, cx);
                }))
        };
        let (head, line, live) = self.status();
        let share = if self.training.running {
            self.training.share()
        } else if self.knows.running.is_some() {
            self.knows.read() as f32 / self.knows.catalog.docs.len().max(1) as f32
        } else {
            0.0
        };
        let status = div()
            .id("top-status")
            .h(px(28.))
            .px(px(10.))
            .rounded(px(14.))
            .flex()
            .items_center()
            .gap(px(7.))
            .child(parts::dot(if live { p.accent } else { p.good }, 6.))
            .child(div().text_size(px(12.)).text_color(p.soft).child(if live { format!("{head} · {line}") } else { head }))
            .when(live && share > 0.0, |d| d.child(div().w(px(60.)).child(parts::meter(share, 3.))));
        let recent = (!self.ask.history.is_empty() || !self.ask.turns.is_empty()).then(|| {
            let open = self.recent_open;
            div()
                .id("top-recent")
                .h(px(28.))
                .px(px(12.))
                .rounded(px(14.))
                .flex()
                .items_center()
                .text_size(px(13.))
                .cursor_pointer()
                .text_color(if open { p.text } else { p.soft })
                .when(open, |d| d.bg(p.hover))
                .hover(move |s| s.text_color(p.text))
                .child("Recent")
                .on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                    let just_shut = app.recent_shut.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(400));
                    app.recent_open = !app.recent_open && !just_shut;
                    cx.notify();
                }))
        });
        let back = (!self.nav_history.is_empty()).then(|| {
            div()
                .id("nav-back")
                .size(px(28.))
                .rounded(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(14.))
                .text_color(p.soft)
                .cursor_pointer()
                .hover(move |s| s.bg(p.hover).text_color(p.text))
                .child("←")
                .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go_back(cx)))
        });
        div()
            .flex_none()
            .w_full()
            .h(px(48.))
            .pl(px(84.))
            .pr(px(14.))
            .flex()
            .items_center()
            .justify_between()
            .child(div().flex().items_center().gap(px(4.)).children(back).children(Page::NAV.map(|pg| chip(pg, cx).into_any_element())).children(recent))
            .child(div().flex().items_center().gap(px(4.)).child(status).child(glyph(Page::Settings, cx)).child(glyph(Page::About, cx)))
            .into_any_element()
    }

    fn recent_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.recent_open || (self.ask.history.is_empty() && self.ask.turns.is_empty()) {
            return None;
        }
        let p = theme::p();
        let mut list = parts::card()
            .id("recent-panel")
            .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                app.recent_open = false;
                app.recent_forget = None;
                app.recent_shut = Some(std::time::Instant::now());
                cx.notify();
            }))
            .occlude().absolute().top(px(46.)).left(px(84.)).w(px(320.)).max_h(px(420.)).overflow_y_scroll().p(px(6.)).gap(px(1.)).shadow(vec![gpui::BoxShadow {
            color: gpui::black().opacity(0.35),
            offset: point(px(0.), px(10.)),
            blur_radius: px(30.),
            spread_radius: px(0.),
        }]);
        let confirm = |which: Option<usize>, cx: &mut Context<Self>| {
            div()
                .px(px(10.))
                .py(px(7.))
                .flex()
                .items_center()
                .gap(px(10.))
                .text_size(px(13.))
                .child(div().flex_1().min_w_0().text_color(p.soft).child("Forget this chat?"))
                .child(parts::quiet(("recent-forget-yes", which.map_or(usize::MAX, |n| n)), "Forget").text_size(px(12.)).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                    app.recent_forget = None;
                    app.forget_chat(which, cx);
                })))
                .child(parts::quiet(("recent-forget-no", which.map_or(usize::MAX, |n| n)), "Keep").text_size(px(12.)).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                    app.recent_forget = None;
                    cx.notify();
                })))
        };
        let forget = |which: Option<usize>, cx: &mut Context<Self>| {
            div()
                .id(("recent-forget", which.map_or(usize::MAX, |n| n)))
                .flex_none()
                .text_size(px(11.))
                .text_color(p.faint)
                .cursor_pointer()
                .hover(move |s| s.text_color(p.text))
                .child("Forget")
                .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    app.recent_forget = Some(which);
                    cx.notify();
                }))
        };
        if self.recent_forget == Some(None) && !self.ask.turns.is_empty() {
            list = list.child(confirm(None, cx));
        } else if let Some(first) = self.ask.turns.first() {
            list = list.child(
                div()
                    .id("recent-now")
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.hover))
                    .child(div().flex_1().min_w_0().truncate().text_color(p.text).child(slf::writing::clip(&first.question, 38)))
                    .child(div().flex_none().text_size(px(11.)).text_color(p.faint).child("Open now"))
                    .child(forget(None, cx))
                    .on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                        app.recent_open = false;
                        app.go(Page::Ask, cx);
                    })),
            );
        }
        for (idx, th) in self.ask.history.iter().take(12).enumerate() {
            if self.recent_forget == Some(Some(idx)) {
                list = list.child(confirm(Some(idx), cx));
                continue;
            }
            list = list.child(
                div()
                    .id(("recent-chat", idx))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(p.soft)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.hover).text_color(p.text))
                    .child(div().flex_1().min_w_0().truncate().child(th.title.clone()))
                    .child(forget(Some(idx), cx))
                    .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                        app.recent_open = false;
                        app.go(Page::Ask, cx);
                        app.restore_chat(idx, cx);
                    })),
            );
        }
        Some(list.into_any_element())
    }

    #[allow(dead_code)]
    fn sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::p();
        let current = self.page.nav();
        let waiting = self.open_waiting().len();
        let slim = self.prefs.slim.unwrap_or(self.training.running);
        let item = |page: Page, cx: &mut Context<Self>| {
            let on = current == page;
            let badge = (page == Page::Waiting && waiting > 0).then(|| parts::badge(waiting.to_string()));
            div()
                .id(page.label())
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .py(px(7.))
                .rounded(px(7.))
                .cursor_pointer()
                .when(slim, |d| d.justify_center().px(px(0.)).py(px(9.)).relative())
                .text_color(if on || !Page::NAV.contains(&page) { p.text } else { p.soft })
                .when(on, |d| d.bg(p.tint))
                .when(!on, |d| d.hover(move |s| s.bg(p.hover)))
                .child(parts::icon(page.icon(), 15., if on { p.mark } else if Page::NAV.contains(&page) { p.soft } else { p.text }))
                .when(!slim, |d| d.child(div().flex_1().min_w_0().child(page.label())).children(badge))
                .when(slim && page == Page::Waiting && waiting > 0, |d| d.child(div().absolute().top(px(5.)).right(px(7.)).size(px(6.)).rounded_full().bg(p.accent)))
                .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.go(page, cx)))
        };
        let (head, line, live) = self.status();
        let share = if self.training.running {
            self.training.share()
        } else if self.knows.running.is_some() {
            self.knows.read() as f32 / self.knows.catalog.docs.len().max(1) as f32
        } else {
            0.0
        };
        let mut status = div()
            .id("sidebar-status")
            .p(px(10.))
            .rounded(px(8.))
            .when(live, |d| d.bg(p.card).border_1().border_color(p.line))
            .when(!live, |d| d.cursor_pointer().hover(move |s| s.bg(p.hover)))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().flex().items_center().gap(px(6.)).child(parts::dot(if live { p.accent } else { p.good }, 6.)).child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child(head)))
            .child(div().text_size(px(11.)).text_color(p.soft).child(line))
            .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Settings, cx)));
        if live && share > 0.0 {
            status = status.child(div().pt(px(3.)).child(parts::meter(share, 3.)));
        }
        let can_back = !self.nav_history.is_empty();
        let back_btn = (!slim && can_back).then(|| {
            div()
                .id("nav-back")
                .absolute()
                .top(px(10.))
                .right(px(42.))
                .size(px(28.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(14.))
                .text_color(p.soft)
                .cursor_pointer()
                .hover(move |s| s.bg(p.hover).text_color(p.text))
                .child("←")
                .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go_back(cx)))
        });
        let toggle = div()
            .id("sidebar-toggle")
            .absolute()
            .when(slim, |d| d.top(px(46.)).left(px(26.)))
            .when(!slim, |d| d.top(px(10.)).right(px(10.)))
            .size(px(28.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover))
            .child(parts::icon("sidebar", 15., p.soft))
            .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                app.prefs.slim = Some(!slim);
                app.prefs.save(&app.data);
                cx.notify();
            }));
        let status = if slim { div().px(px(6.)).pb(px(8.)).when(live, |d| d.child(parts::meter(share, 3.))).into_any_element() } else { status.into_any_element() };
        div()
            .relative()
            .w(px(if slim { 80. } else { 208. }))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .bg(p.side)
            .border_r_1()
            .border_color(p.line)
            .pt(px(if slim { 84. } else { 54. }))
            .px(px(if slim { 14. } else { 10. }))
            .pb(px(14.))
            .children(back_btn)
            .child(toggle)
            .children(Page::NAV.map(|pg| item(pg, cx).into_any_element()))
            .children((!slim && !self.ask.history.is_empty()).then(|| {
                let mut list = div().id("side-chats").pt(px(14.)).flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(1.)).child(div().px(px(10.)).pb(px(4.)).text_size(px(11.)).text_color(p.faint).child("Recent"));
                for (idx, th) in self.ask.history.iter().take(12).enumerate() {
                    list = list.child(
                        div()
                            .id(("side-chat", idx))
                            .px(px(10.))
                            .py(px(5.))
                            .rounded(px(7.))
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(p.soft)
                            .truncate()
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.hover).text_color(p.text))
                            .child(th.title.clone())
                            .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                                app.go(Page::Ask, cx);
                                app.restore_chat(idx, cx);
                            })),
                    );
                }
                list
            }))
            .when(slim || self.ask.history.is_empty(), |d| d.child(div().flex_1()))
            .child(status)
            .child(item(Page::Settings, cx))
            .child(item(Page::About, cx))
            .into_any_element()
    }

    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.training.running && !matches!(self.page, Page::Settings | Page::About) {
            return self.learning_screen(cx);
        }
        match self.page {
            Page::Home => self.home(window, cx),
            Page::Settings => self.settings(window, cx),
            Page::Waiting => self.waiting_page(window, cx),
            Page::Ask => self.ask_page(window, cx),
            Page::Write => self.write_page(window, cx),
            Page::Learned => self.learned_page(window, cx),
            Page::Insights => self.insights_page(cx),
            Page::Documents => self.documents_page(cx),
            Page::About => self.about_page(window, cx),
        }
    }
}

pub fn things(n: usize) -> String {
    format!("{} {}", slf::writing::count(n as u64), if n == 1 { "piece of your writing and files" } else { "pieces of your writing and files" })
}

#[allow(dead_code)]
pub fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

thread_local! {
    static PAGE_SCROLL: gpui::ScrollHandle = gpui::ScrollHandle::new();
}

pub fn page_scroll_to(y: f32) {
    PAGE_SCROLL.with(|h| h.set_offset(point(px(0.), px(-y))));
}

pub fn page_frame(body: impl IntoElement) -> gpui::Stateful<gpui::Div> {
    let frame = div().id("page").flex_1().min_w_0().h_full().overflow_y_scroll();
    let frame = match shot_scroll() {
        Some(y) => {
            let handle = gpui::ScrollHandle::new();
            handle.set_offset(point(px(0.), px(-y)));
            frame.track_scroll(&handle)
        }
        None => PAGE_SCROLL.with(|h| frame.track_scroll(h)),
    };
    frame.child(div().w_full().px(px(36.)).pt(px(36.)).pb(px(28.)).flex().flex_col().gap(px(20.)).child(body))
}

impl Render for Slf {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::set(theme::is_dark(self.forced, window.appearance()));
        let began = std::time::Instant::now();
        let topbar = if self.page == Page::Ask && self.intro_on() { div().w_full().h(px(48.)).flex_none().into_any_element() } else { self.topbar(cx) };
        let recent = self.recent_panel(cx);
        let page = self.page(window, cx);
        if std::env::var("SLF_BENCH").is_ok() {
            self.bench(began.elapsed(), window, cx);
        }
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(p.back)
            .font_family(SANS)
            .text_size(px(13.))
            .line_height(gpui::relative(1.45))
            .text_color(p.text)
            .on_action(cx.listener(|app, _: &NewChat, _, cx| {
                app.go(Page::Ask, cx);
                app.clear_chat(cx);
            }))
            .on_action(cx.listener(|app, _: &GoChat, _, cx| app.go(Page::Ask, cx)))
            .on_action(cx.listener(|app, _: &GoLife, _, cx| app.go(Page::Insights, cx)))
            .on_action(cx.listener(|app, _: &GoLibrary, _, cx| app.go(Page::Documents, cx)))
            .on_action(cx.listener(|app, _: &ToggleSidebar, _, cx| {
                let slim = app.prefs.slim.unwrap_or(app.training.running);
                app.prefs.slim = Some(!slim);
                app.prefs.save(&app.data);
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &StopAsk, _, cx| {
                if app.ask.turns.last().is_some_and(|t| t.busy) {
                    app.stop_ask(cx);
                }
            }))
            .on_action(cx.listener(|app, _: &GoBack, _, cx| app.go_back(cx)))
            .child(topbar)
            .child(div().w_full().flex_1().min_h_0().flex().child(page))
            .children(recent)
    }
}

thread_local! {
    static BENCH: std::cell::RefCell<(usize, u32, Vec<f64>, Vec<f64>, Option<std::time::Instant>)> = const { std::cell::RefCell::new((0, 0, Vec::new(), Vec::new(), None)) };
}

impl Slf {
    fn bench(&mut self, took: std::time::Duration, window: &mut Window, cx: &mut Context<Self>) {
        let next = BENCH.with(|b| {
            let mut b = b.borrow_mut();
            b.1 += 1;
            let gap = b.4.map(|t| t.elapsed().as_secs_f64() * 1000.0);
            b.4 = Some(std::time::Instant::now());
            if b.1 > 3 {
                b.2.push(took.as_secs_f64() * 1000.0);
                b.3.extend(gap);
            }
            if b.1 < 40 {
                return Some(b.0);
            }
            let mut ms = std::mem::take(&mut b.2);
            ms.sort_by(f64::total_cmp);
            let mid = ms.get(ms.len() / 2).copied().unwrap_or(0.0);
            let worst = ms.last().copied().unwrap_or(0.0);
            let mut gaps = std::mem::take(&mut b.3);
            gaps.sort_by(f64::total_cmp);
            let frame = gaps.get(gaps.len() / 2).copied().unwrap_or(0.0);
            let slowest = gaps.last().copied().unwrap_or(0.0);
            eprintln!("bench {:?} build {mid:.2} ms (worst {worst:.2}) frame {frame:.1} ms (worst {slowest:.1})", self.page);
            b.0 += 1;
            b.1 = 0;
            (b.0 < Page::ALL.len()).then_some(b.0)
        });
        match next {
            Some(i) => {
                self.page = Page::ALL[i];
                window.request_animation_frame();
            }
            None => cx.quit(),
        }
    }
}

fn shot_scroll() -> Option<f32> {
    if !offscreen() {
        return None;
    }
    std::env::var("SLF_SHOT_SCROLL").ok().and_then(|y| y.parse::<f32>().ok())
}

pub fn offscreen() -> bool {
    std::env::var("SLF_OFFSCREEN").is_ok()
}

pub fn quiet() -> bool {
    offscreen() || std::env::var("SLF_QUIET").is_ok()
}

mod replay {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::{NSArray, NSPoint, NSRect};

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreateScrollWheelEvent2(source: *const std::ffi::c_void, units: u32, wheels: u32, wheel1: i32, wheel2: i32, wheel3: i32) -> *mut std::ffi::c_void;
        fn CGEventSetLocation(event: *mut std::ffi::c_void, at: NSPoint);
        fn CFRelease(item: *const std::ffi::c_void);
    }

    pub static SMALL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    fn window() -> Option<(Retained<AnyObject>, NSRect)> {
        unsafe {
            let app: Option<Retained<AnyObject>> = msg_send![AnyClass::get(c"NSApplication")?, sharedApplication];
            let windows: Option<Retained<NSArray<AnyObject>>> = msg_send![&*app?, windows];
            let mut best: Option<(Retained<AnyObject>, NSRect)> = None;
            for w in windows?.iter() {
                let frame: NSRect = msg_send![&*w, frame];
                let area = frame.size.width * frame.size.height;
                if area < 10_000. {
                    continue;
                }
                let small = SMALL.load(std::sync::atomic::Ordering::SeqCst);
                if best.as_ref().is_none_or(|(_, f)| if small { area < f.size.width * f.size.height } else { area > f.size.width * f.size.height }) {
                    best = Some((w, frame));
                }
            }
            best
        }
    }

    fn canvas(w: &AnyObject) -> Option<Retained<AnyObject>> {
        unsafe {
            let content: Option<Retained<AnyObject>> = msg_send![w, contentView];
            let kids: Option<Retained<NSArray<AnyObject>>> = msg_send![&*content?, subviews];
            let wanted = AnyClass::get(c"GPUIView")?;
            kids?.iter().find(|v| {
                let is: bool = msg_send![&**v, isKindOfClass: wanted];
                is
            })
        }
    }

    fn content_height(w: &AnyObject) -> f64 {
        unsafe {
            let view: Option<Retained<AnyObject>> = msg_send![w, contentView];
            view.map(|v| {
                let frame: NSRect = msg_send![&*v, frame];
                frame.size.height
            })
            .unwrap_or(0.)
        }
    }

    pub fn pointer(kind: usize, x: f32, y: f32) {
        let Some((w, _)) = window() else { return };
        let Some(cls) = AnyClass::get(c"NSEvent") else { return };
        unsafe {
            let number: isize = msg_send![&*w, windowNumber];
            let at = NSPoint::new(x as f64, content_height(&w) - y as f64);
            let none: *const AnyObject = std::ptr::null();
            let event: Option<Retained<AnyObject>> = msg_send![cls, mouseEventWithType: kind, location: at, modifierFlags: 0usize, timestamp: 0f64, windowNumber: number, context: none, eventNumber: 0isize, clickCount: 1isize, pressure: 1f32];
            let view = canvas(&w);
            if let (Some(event), Some(view)) = (event, view) {
                match kind {
                    1 => {
                        let _: () = msg_send![&*view, mouseDown: &*event];
                    }
                    2 => {
                        let _: () = msg_send![&*view, mouseUp: &*event];
                    }
                    _ => {
                        let _: () = msg_send![&*view, mouseMoved: &*event];
                    }
                }
            }
            if let Ok(log) = std::env::var("SLF_CLICKS_LOG") {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
                    writeln!(f, "pointer {kind} {x} {y} window {number} height {}", content_height(&w)).ok();
                }
            }
        }
    }

    pub fn menu(press: &str) {
        let Ok(log) = std::env::var("SLF_CLICKS_LOG") else { return };
        let mut lines = Vec::new();
        unsafe {
            let Some(cls) = AnyClass::get(c"NSApplication") else { return };
            let app: Option<Retained<AnyObject>> = msg_send![cls, sharedApplication];
            let Some(app) = app else { return };
            let main: Option<Retained<AnyObject>> = msg_send![&*app, mainMenu];
            let Some(main) = main else {
                std::fs::write(&log, "no menu").ok();
                return;
            };
            let tops: isize = msg_send![&*main, numberOfItems];
            for t in 0..tops {
                let top: Option<Retained<AnyObject>> = msg_send![&*main, itemAtIndex: t];
                let sub: Option<Retained<AnyObject>> = top.and_then(|i| msg_send![&*i, submenu]);
                let Some(sub) = sub else { continue };
                let _: () = msg_send![&*sub, update];
                let n: isize = msg_send![&*sub, numberOfItems];
                for i in 0..n {
                    let item: Option<Retained<AnyObject>> = msg_send![&*sub, itemAtIndex: i];
                    let Some(item) = item else { continue };
                    let title: Option<Retained<objc2_foundation::NSString>> = msg_send![&*item, title];
                    let title = title.map(|s| s.to_string()).unwrap_or_default();
                    if !press.is_empty() && title == press {
                        let _: () = msg_send![&*sub, performActionForItemAtIndex: i];
                    }
                    let on: bool = msg_send![&*item, isEnabled];
                    lines.push(format!("menu {t}: {} {}", if title.is_empty() { "(divider)" } else { &title }, if on { "on" } else { "off" }));
                }
            }
        }
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
            writeln!(f, "{}", lines.join("\n")).ok();
        }
    }

    pub fn scroll(x: f32, y: f32, dy: i32) {
        let Some((w, _)) = window() else { return };
        let Some(cls) = AnyClass::get(c"NSEvent") else { return };
        unsafe {
            let screen: Option<Retained<AnyObject>> = AnyClass::get(c"NSScreen").and_then(|c| {
                let all: Option<Retained<NSArray<AnyObject>>> = msg_send![c, screens];
                all.and_then(|a| a.iter().next())
            });
            let Some(screen) = screen else { return };
            let frame: NSRect = msg_send![&*screen, frame];
            let raw = CGEventCreateScrollWheelEvent2(std::ptr::null(), 0, 1, dy, 0, 0);
            if raw.is_null() {
                return;
            }
            CGEventSetLocation(raw, NSPoint::new(x as f64, frame.size.height - (content_height(&w) - y as f64)));
            let event: Option<Retained<AnyObject>> = msg_send![cls, eventWithCGEvent: raw];
            CFRelease(raw);
            let view = canvas(&w);
            if let (Some(event), Some(view)) = (event, view) {
                let _: () = msg_send![&*view, scrollWheel: &*event];
            }
        }
    }
}

fn accessory() {
    unsafe {
        if let Some(cls) = objc2::runtime::AnyClass::get(c"NSApplication") {
            let app: *mut objc2::runtime::AnyObject = objc2::msg_send![cls, sharedApplication];
            if !app.is_null() {
                let _: bool = objc2::msg_send![app, setActivationPolicy: 1isize];
            }
        }
    }
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowLevelForKey(key: i32) -> i32;
}

pub fn park() {
    if !offscreen() {
        return;
    }
    unsafe {
        let Some(cls) = objc2::runtime::AnyClass::get(c"NSApplication") else { return };
        let app: *mut objc2::runtime::AnyObject = objc2::msg_send![cls, sharedApplication];
        if app.is_null() {
            return;
        }
        let windows: *mut objc2::runtime::AnyObject = objc2::msg_send![app, windows];
        let n: usize = objc2::msg_send![windows, count];
        for i in 0..n {
            let w: *mut objc2::runtime::AnyObject = objc2::msg_send![windows, objectAtIndex: i];
            let _: () = objc2::msg_send![w, setFrameOrigin: objc2_foundation::NSPoint::new(-6000.0, 0.0)];
            let _: () = objc2::msg_send![w, setLevel: (CGWindowLevelForKey(2) - 1) as isize];
            let _: () = objc2::msg_send![w, setIgnoresMouseEvents: true];
        }
    }
}

pub fn run() {
    let quiet = quiet();
    let hidden = offscreen();
    Application::new().with_assets(theme::Assets).run(move |cx: &mut App| {
        if hidden {
            accessory();
        }
        let tall = if hidden { std::env::var("SLF_SHOT_HEIGHT").ok().and_then(|h| h.parse::<f32>().ok()).unwrap_or(760.) } else { 760. };
        let mut bounds = Bounds::centered(None, size(px(1120.), px(tall)), cx);
        if hidden {
            bounds.origin = point(px(-4000.), px(0.));
        }
        cx.set_global(panel::Shared { data: slf::store::data_dir(), model: model::Model::default(), panel: None, main: None, forced: theme::chosen(&prefs::Prefs::load(&slf::store::data_dir()).look) });
        let main = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some(SharedString::from("slf")), appears_transparent: true, traffic_light_position: Some(point(px(16.), px(16.))) }),
                window_min_size: Some(size(px(960.), px(640.))),
                focus: !quiet,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Slf::new(window, cx)),
        );
        if let Ok(h) = main {
            cx.global_mut::<panel::Shared>().main = Some(h.into());
            cx.on_action(move |_: &GoAbout, cx: &mut App| {
                cx.defer(move |cx| {
                    h.update(cx, |app, _, cx| app.go(Page::About, cx)).ok();
                });
            });
            cx.on_action(move |_: &GoSettings, cx: &mut App| {
                cx.defer(move |cx| {
                    h.update(cx, |app, _, cx| app.go(Page::Settings, cx)).ok();
                });
            });
            cx.on_action(move |_: &CheckUpdates, cx: &mut App| {
                cx.defer(move |cx| {
                    h.update(cx, |app, _, cx| {
                        app.go(Page::About, cx);
                        app.check_updates(true, cx);
                    })
                    .ok();
                });
            });
        }
        park();
        cx.on_window_closed(|cx| {
            let main = cx.global::<panel::Shared>().main;
            if main.is_none_or(|m| !cx.windows().contains(&m)) {
                cx.quit();
            }
        })
        .detach();
        if !hidden {
            panel::listen(cx);
        }
        if std::env::var("SLF_PANEL").is_ok() {
            panel::toggle(false, cx);
        }
        if hidden {
            cx.spawn(async move |cx: &mut gpui::AsyncApp| {
                for _ in 0..20 {
                    cx.background_executor().timer(Duration::from_millis(100)).await;
                    park();
                }
            })
            .detach();
        }
        cx.on_action(|_: &Quit, cx: &mut App| cx.quit());
        cx.bind_keys([
            gpui::KeyBinding::new("cmd-q", Quit, None),
            gpui::KeyBinding::new("cmd-n", NewChat, None),
            gpui::KeyBinding::new("cmd-1", GoChat, None),
            gpui::KeyBinding::new("cmd-2", GoLife, None),
            gpui::KeyBinding::new("cmd-3", GoLibrary, None),
            gpui::KeyBinding::new("cmd-,", GoSettings, None),
            gpui::KeyBinding::new("cmd-b", ToggleSidebar, None),
            gpui::KeyBinding::new("escape", StopAsk, None),
            gpui::KeyBinding::new("cmd-[", GoBack, None),
        ]);
        text_input::bind_keys(cx);
        if !hidden || std::env::var("SLF_CLICKS").is_ok() {
            cx.set_menus(vec![gpui::Menu {
                name: "slf".into(),
                items: vec![
                    gpui::MenuItem::action("About slf", GoAbout),
                    gpui::MenuItem::action("Check for Updates…", CheckUpdates),
                    gpui::MenuItem::separator(),
                    gpui::MenuItem::action("Settings…", GoSettings),
                    gpui::MenuItem::separator(),
                    gpui::MenuItem::action("Quit slf", Quit),
                ],
            }]);
        }
        if !quiet {
            cx.activate(true);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_a_label_and_can_be_named() {
        for page in Page::ALL {
            assert!(!page.label().is_empty());
            assert_eq!(Page::named(&page.label().to_lowercase()), Some(page));
        }
        assert_eq!(Page::named("learned"), Some(Page::Learned));
        assert_eq!(Page::named("watch"), None);
    }

    #[test]
    fn counts_read_naturally() {
        assert_eq!(things(1), "1 piece of your writing and files");
        assert_eq!(capital("abc"), "Abc");
        assert_eq!(capital(""), "");
    }
}
