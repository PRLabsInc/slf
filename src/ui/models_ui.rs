use gpui::{ClickEvent, Context, Entity, FontWeight, div, prelude::*, px};

use slf::models::{self, Provider, Served};
use slf::train;

use super::Slf;
use super::parts;
use super::prefs::Answer;
use super::text_input::TextInput;
use super::theme::p;

pub struct ModelsUi {
    pub add: Entity<TextInput>,
    pub key: Entity<TextInput>,
    pub key_model: Entity<TextInput>,
    pub key_url: Entity<TextInput>,
    pub provider: Provider,
    pub learn_open: bool,
    pub answer_open: bool,
    pub key_open: bool,
    pub note: Option<String>,
    pub served: Vec<Served>,
    pub saved: bool,
}

impl ModelsUi {
    pub fn new(cx: &mut Context<Slf>) -> ModelsUi {
        ModelsUi {
            add: cx.new(|cx| TextInput::new("Hugging Face link or name", 300, cx)),
            key: cx.new(|cx| TextInput::new("Paste your API key", 400, cx)),
            key_model: cx.new(|cx| TextInput::new("Model name", 120, cx)),
            key_url: cx.new(|cx| TextInput::new("https://…/v1", 300, cx)),
            provider: Provider::OpenAi,
            learn_open: super::offscreen() && std::env::var("SLF_OPEN_MODELS").is_ok_and(|v| v == "learn"),
            answer_open: super::offscreen() && std::env::var("SLF_OPEN_MODELS").is_ok_and(|v| v == "answer"),
            key_open: super::offscreen() && std::env::var("SLF_OPEN_MODELS").is_ok_and(|v| v == "answer"),
            note: None,
            served: Vec::new(),
            saved: false,
        }
    }
}

pub fn scan_in_background(data: std::path::PathBuf, extra: Vec<String>) -> smol::channel::Receiver<Vec<Served>> {
    let (tx, rx) = smol::channel::bounded(1);
    std::thread::spawn(move || {
        let store = train::engine_dir(&data).join("models");
        for f in models::detect(&slf::writing::home()) {
            models::take_in(&store, &f);
        }
        for e in extra {
            let p = std::path::Path::new(&e);
            if let Some(f) = if p.is_dir() { models::from_folder(p) } else { models::from_name(&e) } {
                models::take_in(&store, &f);
            }
        }
        tx.try_send(models::scan_servers()).ok();
    });
    rx
}

fn field(input: &Entity<TextInput>, width: f32) -> gpui::Div {
    let p = p();
    div().w(px(width)).border_1().border_color(p.field).rounded(px(8.)).px(px(10.)).py(px(6.)).child(input.clone())
}

impl Slf {
    pub fn rescan_models(&mut self, cx: &mut Context<Self>) {
        let rx = scan_in_background(self.data.clone(), self.prefs.extra_models.clone());
        cx.spawn(async move |this, cx| {
            if let Ok(served) = rx.recv().await {
                this.update(cx, |app, cx| {
                    app.models.served = served;
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    fn add_model(&mut self, cx: &mut Context<Self>) {
        let text = self.models.add.read(cx).text().trim().to_string();
        if text.is_empty() {
            return;
        }
        let path = std::path::Path::new(&text);
        let found = if path.is_dir() { models::from_folder(path) } else { models::from_name(&text) };
        match found {
            Some(f) => {
                let store = train::engine_dir(&self.data).join("models");
                let base = models::take_in(&store, &f);
                if !self.prefs.extra_models.contains(&text) {
                    self.prefs.extra_models.push(text);
                }
                self.prefs.base = Some(base.id.to_string());
                self.prefs.save(&self.data);
                self.models.add.update(cx, |i, cx| i.set_text("", cx));
                self.models.note = Some(if f.path.is_some() { format!("{} is on this Mac. slf learns on it next time, no download.", base.label()) } else { format!("slf downloads {} the next time it learns.", base.label()) });
            }
            None => self.models.note = Some(if path.is_dir() { "That folder doesn't hold a text model slf can learn on. It needs config.json, a tokenizer and .safetensors weights.".into() } else { "Type a Hugging Face name like mlx-community/Model-Name, or a folder on this Mac.".into() }),
        }
        cx.notify();
    }

    fn answer_with(&mut self, base: &'static train::Base, cx: &mut Context<Self>) {
        let mac = slf::setup::hardware();
        if base.download_gb > mac.memory_gb * 0.7 {
            self.models.note = Some(format!("{} needs about {:.0} GB and this Mac has {:.0} GB of memory, so it would not run well here. Pick a smaller one.", base.label(), base.download_gb, mac.memory_gb));
            cx.notify();
            return;
        }
        self.prefs.answer_model = Some(base.id.to_string());
        self.prefs.answer = Answer::Own;
        self.prefs.splash_first = false;
        self.prefs.save(&self.data);
        let store = train::engine_dir(&self.data).join("models");
        if train::installed(&self.data) && slf::voice::downloaded(&store, base) {
            self.models.note = Some(format!("Chat answers with {} now.", base.label()));
            self.model.switch();
            self.model.ensure(self.data.clone(), self.prefs.base.clone());
        } else if self.setup.running || self.training.running {
            self.models.note = Some(format!("slf is busy with another download. {} starts when you add it again after that.", base.label()));
        } else {
            self.models.note = Some(format!("Getting {} · {:.1} GB", base.label(), base.download_gb));
            self.fetch_model(Some(base), cx);
        }
        cx.notify();
    }

    pub fn add_answer_model(&mut self, cx: &mut Context<Self>) {
        let text = self.models.add.read(cx).text().trim().to_string();
        if text.is_empty() {
            return;
        }
        let path = std::path::Path::new(&text);
        if path.is_file() || text.to_lowercase().ends_with(".gguf") {
            self.models.note = Some("That is a single GGUF file. Open it in LM Studio or Ollama and it shows up in this list by itself; slf runs MLX model folders directly.".into());
            cx.notify();
            return;
        }
        let found = if path.is_dir() { models::from_folder(path) } else { models::from_name(&text) };
        match found {
            Some(f) => {
                let store = train::engine_dir(&self.data).join("models");
                let base = models::take_in(&store, &f);
                if !self.prefs.extra_models.contains(&text) {
                    self.prefs.extra_models.push(text);
                }
                self.models.add.update(cx, |i, cx| i.set_text("", cx));
                self.answer_with(base, cx);
            }
            None => {
                self.models.note = Some(if path.is_dir() { "That folder doesn't hold a model slf can run. It needs config.json, a tokenizer and .safetensors weights.".into() } else { "Paste a Hugging Face link or a name like mlx-community/Model-Name, or choose a model folder on this Mac.".into() });
                cx.notify();
            }
        }
    }

    fn pick_answer_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Use this model".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                this.update(cx, |app, cx| {
                    let text = dir.to_string_lossy().to_string();
                    app.models.add.update(cx, |i, cx| i.set_text(&text, cx));
                    app.add_answer_model(cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Use this model".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                this.update(cx, |app, cx| {
                    let text = dir.to_string_lossy().to_string();
                    app.models.add.update(cx, |i, cx| i.set_text(&text, cx));
                    app.add_model(cx);
                })
                .ok();
            }
        })
        .detach();
    }

    pub fn set_answer(&mut self, answer: Answer, cx: &mut Context<Self>) {
        let label = answer.label();
        self.prefs.splash_first = matches!(&answer, Answer::Served { app, .. } if app == slf::models::SPLASH);
        self.prefs.answer = answer;
        self.prefs.save(&self.data);
        self.model.switch();
        self.model.ensure(self.data.clone(), self.prefs.base.clone());
        self.models.note = Some(format!("Switched to {label} — connecting…"));
        let m = self.model.clone();
        cx.spawn(async move |this, cx| {
            for _ in 0..40 {
                cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                let state = m.get();
                let done = !matches!(state, super::model::State::Starting);
                let _ = this.update(cx, |app, cx| {
                    match &state {
                        super::model::State::Ready(..) => app.models.note = Some(format!("{label} is ready.")),
                        super::model::State::Failed(e) => app.models.note = Some(format!("Couldn't start {label}: {e}")),
                        _ => {}
                    }
                    cx.notify();
                });
                if done {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn save_key(&mut self, cx: &mut Context<Self>) {
        let provider = self.models.provider;
        let key = self.models.key.read(cx).text().trim().to_string();
        let model = self.models.key_model.read(cx).text().trim().to_string();
        let url = if provider == Provider::Other { self.models.key_url.read(cx).text().trim().trim_end_matches('/').to_string() } else { provider.url().to_string() };
        if model.is_empty() || url.is_empty() || (!url.starts_with("https://") && !url.starts_with("http://127.0.0.1") && !url.starts_with("http://localhost")) {
            self.models.note = Some("Add the model name and an https address.".into());
            cx.notify();
            return;
        }
        let have = models::load_key(provider.account()).is_some();
        if !key.is_empty() && !models::save_key(provider.account(), &key) {
            self.models.note = Some("macOS didn't save the key to your Keychain. Try again.".into());
            cx.notify();
            return;
        }
        let local = url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost");
        if key.is_empty() && !have && !local {
            self.models.note = Some(format!("Paste your {} key first.", provider.name()));
            cx.notify();
            return;
        }
        self.models.key.update(cx, |i, cx| i.set_text("", cx));
        self.models.key_open = false;
        self.models.note = Some(format!("Saved in your Keychain. Drafts and answers now come from {model} at {}.", provider.name()));
        self.set_answer(Answer::Key { provider, url, model }, cx);
    }

    pub fn models_card(&mut self, learn: bool, cx: &mut Context<Self>) -> gpui::Div {
        let p = p();
        for input in [&self.models.add, &self.models.key, &self.models.key_model, &self.models.key_url] {
            input.update(cx, |i, _| i.styled(px(13.), p.text, p.faint, p.accent, p.tint_strong));
        }
        let mac = slf::setup::hardware();
        let base = self.prefs.base.as_deref().and_then(train::base).filter(|b| train::fits(b, &mac)).or_else(|| slf::voice::pick_base(&mac));
        let store = train::engine_dir(&self.data).join("models");
        let row = |last: bool| div().flex().items_center().gap(px(12.)).px(px(14.)).py(px(12.)).when(!last, |d| d.border_b_1().border_color(p.row));
        let label = |name: &str, note: String| div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().font_weight(FontWeight::MEDIUM).child(name.to_string())).child(div().flex().items_start().gap(px(6.)).children(super::logos::in_text(&note).map(|l| div().flex_none().pt(px(2.)).child(super::logos::view(l, 14.)))).child(div().flex_1().min_w_0().child(parts::note(note))));
        let learn_line = match base {
            Some(b) if slf::voice::downloaded(&store, b) => format!("{} · on this Mac", b.label()),
            Some(b) => format!("{} · {:.1} GB download", b.label(), b.download_gb),
            None => "This Mac doesn't have enough memory to train a model".into(),
        };
        let mut card = parts::card().overflow_hidden();
        if learn {
        card = card.child(row(!self.models.learn_open).child(label("The model slf trains on your writing", learn_line)).child(parts::small_button(parts::ghost("change-learn", if self.models.learn_open { "Done" } else { "Change" })).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
            app.models.learn_open = !app.models.learn_open;
            cx.notify();
        }))));
        if self.models.learn_open {
            let chosen = base.map(|b| b.id);
            let best = slf::voice::pick_base(&mac).map(|b| b.id);
            let total = self.snap.total();
            let mut choices = train::choices(&mac);
            choices.sort_by_key(|b| best != Some(b.id));
            let count = choices.len();
            let mut pick = div().flex().flex_col();
            for (i, b) in choices.into_iter().enumerate() {
                let on = chosen == Some(b.id);
                let id = b.id.to_string();
                let size = if slf::voice::downloaded(&store, b) { "on this Mac".to_string() } else { format!("{:.1} GB", b.download_gb) };
                let note = format!("{size} · {}", super::logos::model_note(b, &mac, &self.data, total, best == Some(b.id)));
                let item = div()
                    .id(("model", i))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(14.))
                    .py(px(10.))
                    .when(i + 1 < count, |d| d.border_b_1().border_color(p.row))
                    .when(on, |d| d.bg(p.tint))
                    .when(!on, |d| d.hover(move |s| s.bg(p.hover)))
                    .cursor_pointer()
                    .child(super::logos::view(super::logos::for_base(b), 18.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().font_weight(FontWeight::MEDIUM).text_color(p.text).child(b.label()))
                            .child(parts::note(note)),
                    )
                    .when(on, |d| d.child(parts::icon("check", 14., p.accent)))
                    .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                        app.prefs.base = Some(id.clone());
                        app.prefs.save(&app.data);
                        app.models.note = Some(format!("Voice training model set to {}.", b.label()));
                        cx.notify();
                    }));
                pick = pick.child(item);
            }
            card = card.child(pick).child(
                div()
                    .px(px(14.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(p.row)
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(parts::note("Models already on this Mac, from Hugging Face or LM Studio, show up here with no download."))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex_1().min_w_0().child(field(&self.models.add, 260.)))
                            .child(parts::small_button(parts::ghost("add-model", "Add")).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.add_model(cx))))
                            .child(parts::small_button(parts::ghost("pick-model", "Choose folder")).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.pick_folder(cx)))),
                    ),
            );
        }
        }
        if learn {
            return card;
        }
        let answer = self.prefs.answer.clone();
        let answer_note = match &answer {
            Answer::Own => match self.model.get() {
                super::model::State::Ready(e, _) if slf::models::is_splash(&e.url) => format!("Reading and answering with {} in Splash right now, the fastest engine on this Mac. Your writing style comes from the model above. Nothing leaves.", e.model),
                super::model::State::Ready(e, _) => match slf::train::BASES.iter().find(|b| b.id.rsplit('/').next().is_some_and(|tail| e.model.contains(tail))) {
                    Some(b) => format!("Reading and answering with {} right now, the largest model on this Mac. Your writing style comes from the model above. Nothing leaves.", b.name),
                    None => "Runs on this Mac. Nothing leaves.".to_string(),
                },
                _ => "Reads and answers with the largest model on this Mac; your writing style comes from the model above. Nothing leaves.".to_string(),
            },
            Answer::Served { .. } if answer.leaves_mac() => "This model runs outside this Mac. Your drafts and questions go to it, with the passages slf found for them. slf still reads and learns only on this Mac.".to_string(),
            Answer::Served { app, .. } => format!("Runs in {app} on this Mac. Nothing leaves."),
            Answer::Key { provider, .. } => format!("Your drafts and questions go to {}, with the passages slf found for them. slf still reads and learns only on this Mac.", provider.name()),
        };
        card = card.child(row(!self.models.answer_open).child(label("Chat & reading model", format!("{} · {answer_note}", answer.label()))).child(parts::small_button(parts::ghost("change-answer", if self.models.answer_open { "Done" } else { "Change" })).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
            app.models.answer_open = !app.models.answer_open;
            app.models.key_open = false;
            if app.models.answer_open {
                app.rescan_models(cx);
            }
            cx.notify();
        }))));
        if self.models.answer_open {
            use super::logos::{self, Logo};
            let mac = slf::setup::hardware();
            let own_base = self.prefs.answer_model.as_deref().and_then(|id| train::BASES.iter().chain(train::extra()).find(|b| b.id == id)).or_else(|| slf::voice::answer_base(&store, &mac)).or_else(|| self.planned_model());
            let own_text = match own_base {
                Some(b) => format!("Recommended for you · {} · thinks with {}", Answer::Own.label(), b.name),
                None => format!("Recommended for you · {}", Answer::Own.label()),
            };
            let own_logo = own_base.map(logos::for_base).unwrap_or(Logo::Edits);
            let mut options: Vec<(Logo, String, Answer)> = vec![(own_logo, own_text, Answer::Own)];
            for s in &self.models.served {
                let a = Answer::Served { app: s.app.clone(), url: s.url.clone(), model: s.model.clone() };
                let text = a.label();
                options.push((logos::for_model_name(&s.model, &s.app), text, a));
            }
            if let Answer::Key { provider, model, .. } = &answer {
                options.push((provider_logo(*provider, model), answer.label(), answer.clone()));
            }
            let mut chips: Vec<gpui::Stateful<gpui::Div>> = Vec::new();
            for (i, (logo, text, value)) in options.into_iter().enumerate() {
                let on = value == answer;
                chips.push(logos::chip(("answer", i), logo, text, on).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.set_answer(value.clone(), cx))));
            }
            let key_on = self.models.key_open;
            chips.push(div().id("answer-key").flex().items_center().px(px(10.)).py(px(5.)).rounded(px(7.)).border_1().cursor_pointer().child("Use your API key").map(|d| if key_on { d.bg(p.tint_strong).border_color(p.accent).text_color(p.text) } else { d.border_color(p.line).text_color(p.soft).hover(move |s| s.text_color(p.text)) }).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                app.models.key_open = !app.models.key_open;
                app.models.saved = models::load_key(app.models.provider.account()).is_some();
                cx.notify();
            })));
            let mut body = div().px(px(14.)).py(px(12.)).flex().flex_col().gap(px(10.)).child(div().flex().flex_wrap().gap(px(6.)).children(chips));
            let chosen = self.prefs.answer_model.clone();
            let mut mine = div().flex().flex_wrap().gap(px(6.));
            let mut any = false;
            for (i, b) in train::BASES.iter().chain(train::extra()).filter(|b| slf::voice::downloaded(&store, b)).enumerate() {
                any = true;
                let on = answer == Answer::Own && chosen.as_deref() == Some(b.id);
                mine = mine.child(logos::model_chip(("own-model", i), logos::for_base(b), b.label(), format!("{:.1} GB · on this Mac", b.download_gb), on).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.answer_with(b, cx))));
            }
            if any {
                body = body.child(parts::small("Models on this Mac")).child(mine);
            }
            body = body.child(parts::small("Add any model")).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(field(&self.models.add, 260.)))
                    .child(parts::small_button(parts::primary("add-answer-model", "Add")).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.add_answer_model(cx))))
                    .child(parts::small_button(parts::ghost("pick-answer-model", "Choose folder")).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.pick_answer_folder(cx)))),
            );
            body = body.child(parts::note("Paste any Hugging Face link or name of a model made for Macs (MLX), or choose a model folder. slf downloads it and Chat answers with it. Models in Ollama or LM Studio show up above by themselves."));
            if self.models.key_open {
                let mut providers = div().flex().flex_wrap().gap(px(6.));
                for (i, pr) in Provider::ALL.into_iter().enumerate() {
                    let on = self.models.provider == pr;
                    providers = providers.child(super::logos::chip(("provider", i), provider_logo(pr, ""), pr.name().to_string(), on).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                        app.models.provider = pr;
                        app.models.saved = models::load_key(pr.account()).is_some();
                        cx.notify();
                    })));
                }
                let saved = self.models.saved;
                body = body
                    .child(providers)
                    .when(self.models.provider == Provider::Other, |d| d.child(field(&self.models.key_url, 360.)))
                    .child(div().flex().flex_wrap().gap(px(8.)).items_center().child(field(&self.models.key_model, 200.)).child(field(&self.models.key, 300.)).child(parts::small_button(parts::primary("save-key", "Save")).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.save_key(cx)))))
                    .child(parts::note(if saved { "A key is already in your Keychain. Leave the key empty to keep it." } else { "The key goes to your macOS Keychain, never to a file. Drafts and questions go to that service, with the passages slf found for them. slf still reads and learns only on this Mac." }));
            }
            card = card.child(body);
        }
        if let Some(n) = self.models.note.clone() {
            card = card.child(div().px(px(14.)).py(px(10.)).border_t_1().border_color(p.row).flex().items_center().gap(px(8.)).children(super::logos::in_text(&n).map(|l| super::logos::view(l, 16.))).child(parts::note(n)));
        }
        card
    }
}

fn provider_logo(provider: Provider, model: &str) -> super::logos::Logo {
    use super::logos::Logo;
    match provider {
        Provider::OpenAi => Logo::OpenAi,
        Provider::Anthropic => Logo::Anthropic,
        Provider::OpenRouter => Logo::OpenRouter,
        Provider::Other => super::logos::for_model_name(model, ""),
    }
}
