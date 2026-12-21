use gpui::{AnyElement, ClickEvent, Context, FontWeight, Window, div, prelude::*, px};

use slf::update::{self, State};

use super::parts;
use super::theme::p;
use super::{Slf, page_frame};

#[derive(Clone, Debug, Default)]
pub struct Updates {
    pub state: Option<State>,
    pub checked: Option<u64>,
    pub busy: bool,
    pub error: Option<String>,
}

static STAGED: std::sync::Mutex<Option<(u64, std::path::PathBuf)>> = std::sync::Mutex::new(None);

fn stage_ready(build: u64, app: &std::path::Path) {
    let Ok(mut held) = STAGED.lock() else { return };
    if held.as_ref().is_some_and(|(b, path)| *b == build && path.exists()) {
        return;
    }
    *held = update::build().and_then(|mine| update::stage_now(app, mine).ok()).map(|path| (build, path));
}

pub fn take_staged() -> Option<std::path::PathBuf> {
    STAGED.lock().ok()?.take().map(|(_, path)| path).filter(|path| path.exists())
}

pub fn finish_on_quit() {
    if let (Some(staged), Some(app)) = (take_staged(), update::bundle()) {
        let _ = update::hand_over(&staged, &app, std::process::id(), false);
    }
}

impl Slf {
    pub fn check_updates(&mut self, fetch: bool, cx: &mut Context<Self>) {
        if self.updates.busy {
            return;
        }
        self.updates.busy = true;
        let auto = fetch && slf::store::Settings::load(&self.data).check_on_launch;
        cx.spawn(async move |this, cx| {
            let (state, err) = cx
                .background_executor()
                .spawn(async move {
                    let err = if fetch { update::build().and_then(|build| update::fetch(build).err()) } else { None };
                    let state = update::check();
                    if auto && let (State::Ready(r), Some(app)) = (&state, update::bundle()) {
                        stage_ready(r.build, &app);
                    }
                    (state, err)
                })
                .await;
            this.update(cx, |app, cx| {
                app.updates = Updates { state: Some(state), checked: Some(slf::train::now()), busy: false, error: err };
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub fn about_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        if self.updates.state.is_none() && !self.updates.busy {
            self.check_updates(false, cx);
        }
        let u = &self.updates;
        let (up_head, up_note) = match &u.state {
            None => ("Checking for updates".to_string(), String::new()),
            Some(State::Latest) => ("You have the latest version".to_string(), String::new()),
            Some(State::Ready(r)) => (format!("slf {} (build {}) is ready", r.version, r.build), "Restart slf to use it.".to_string()),
            Some(State::Off(why)) => ("Updates are off for this copy".to_string(), why.to_string()),
            Some(State::Broken(why)) => ("The last update couldn't be used".to_string(), why.clone()),
        };
        let checked = match (u.checked, &u.error) {
            (_, Some(e)) => format!("Couldn't check just now: {e}"),
            (Some(t), None) => format!("Checked {}.", slf::apple::local_moment(t)),
            (None, None) => String::new(),
        };
        let ready = matches!(u.state, Some(State::Ready(_)));
        let settings = slf::store::Settings::load(&self.data);
        let auto = settings.check_on_launch;
        let status = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(16.))
            .py(px(14.))
            .border_b_1()
            .border_color(p.row)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(div().font_weight(FontWeight::MEDIUM).child(up_head))
                    .child(parts::soft(if up_note.is_empty() { "slf asks prlabs for a new version a few times a day and only takes ones signed by prlabs. Nothing about you or your writing is sent.".to_string() } else { up_note }))
                    .when(!checked.is_empty(), |d| d.child(parts::faint(checked))),
            )
            .child(if ready {
                parts::primary("restart", "Restart to update").on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                    take_staged();
                    if let Some(app) = update::bundle()
                        && let Some(mine) = update::build()
                        && update::install(&update::feed(), &app, mine, std::process::id()).is_ok()
                    {
                        cx.quit();
                    }
                }))
            } else {
                parts::ghost("check-now", if u.busy { "Checking…" } else { "Check now" }).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.check_updates(true, cx)))
            });
        let auto_row = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(16.))
            .py(px(12.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.)).child(div().font_weight(FontWeight::MEDIUM).child("Update automatically")).child(parts::soft(if auto {
                "slf looks for a new version by itself and gets it ready in the background."
            } else {
                "slf only looks for a new version when you click Check now."
            })))
            .child(parts::toggle("auto", auto).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                let mut s = slf::store::Settings::load(&app.data);
                s.check_on_launch = !s.check_on_launch;
                s.save(&app.data).ok();
                cx.notify();
            })));
        let updates = parts::card().overflow_hidden().child(status).child(auto_row);
        let leaves = parts::card()
            .px(px(16.))
            .py(px(14.))
            .gap(px(3.))
            .map(|d| if self.prefs.answer.leaves_mac() {
                d.child(div().font_weight(FontWeight::MEDIUM).child(format!("What you ask goes to {}", self.prefs.answer.label())))
                    .child(parts::soft("You chose this service in Settings. With each question or draft, slf sends it your words, your name, the earlier messages in that chat, anything you attach, and the passages, facts and calendar entries slf found for it. For drafts, it also sends the message you are answering and examples of your past messages. Your documents are still read only on this Mac. prlabs, Inc. gets only a check for a new version."))
            } else {
                d.child(div().font_weight(FontWeight::MEDIUM).child("Only update checks and downloads"))
                    .child(parts::soft("No account, no analytics, no crash reports. slf checks for a new version, downloads the models and tools it runs, and opens a web link when you paste one. Your writing, your model and your questions stay on this Mac."))
            });
        let build = update::build().map(|b| b.to_string()).unwrap_or_else(|| "Development".into());
        let fact = |name: &str, value: String, last: bool| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(16.))
                .py(px(11.))
                .when(!last, |d| d.border_b_1().border_color(p.row))
                .child(div().flex_1().text_color(p.soft).child(name.to_string()))
                .child(div().child(value))
        };
        let model_fact = |name: &str, logo: super::logos::Logo, value: &str| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(16.))
                .py(px(11.))
                .border_b_1()
                .border_color(p.row)
                .child(div().flex_1().text_color(p.soft).child(name.to_string()))
                .child(div().flex().items_center().gap(px(7.)).child(super::logos::view(logo, 16.)).child(value.to_string()))
        };
        let (answers_name, answers_local) = self.active_model_label();
        let answers = format!("{answers_name}, {}", if answers_local { "on this Mac" } else { "through your API key" });
        let answers_logo = self.active_model_logo();
        let facts = parts::card()
            .overflow_hidden()
            .child(fact("Name", "slf".into(), false))
            .child(fact("Version", format!("slf {}, a product of prlabs, Inc.", update::version()), false))
            .child(fact("Build", build, false))
            .child(fact("Built", update::built().to_string(), false))
            .child(model_fact("Answers", answers_logo, &answers))
            .child(model_fact("Voice", super::logos::Logo::Cohere, "Cohere Transcribe 2 by Cohere Labs, on this Mac"))
            .child(
                div().flex().items_center().gap(px(12.)).px(px(16.)).py(px(11.)).child(div().flex_1().text_color(p.soft).child("Made by")).child(
                    div().id("made-by").cursor_pointer().text_color(p.accent).hover(|s| s.underline()).child("prlabs, Inc.").on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.open_url("https://prlabs.si"))),
                ),
            );
        page_frame(
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(6.))
                        .mb(px(6.))
                        .child(gpui::svg().path("slf/logo.svg").w(px(92.)).h(px(72.)).flex_none().text_color(p.mark))
                        .child(div().text_size(px(16.)).font_weight(FontWeight::MEDIUM).child(format!("slf {}", update::version())))
                        .child(parts::soft("Your own AI, trained on you."))
                        .child(
                            div().flex().gap(px(4.)).child(parts::soft("A product of")).child(
                                div().id("product-of").cursor_pointer().text_size(px(13.)).text_color(p.accent).hover(|s| s.underline()).child("prlabs, Inc.").on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.open_url("https://prlabs.si"))),
                            ),
                        ),
                )
                .child(div().mt(px(4.)).child(parts::heading("Updates")))
                .child(updates)
                .child(div().mt(px(4.)).child(parts::heading("What leaves this Mac")))
                .child(leaves)
                .child(div().mt(px(4.)).child(parts::heading("About this version")))
                .child(facts)
                .child(div().mt(px(12.)).child(parts::faint("© 2026 prlabs, Inc. Apache License 2.0."))),
        )
        .into_any_element()
    }
}
