use gpui::{AnyElement, ClickEvent, ClipboardItem, Context, Entity, FontWeight, Window, anchored, deferred, div, point, prelude::*, px};

use slf::chat::{self, Action, Turn};

use super::model::{self, Gen};
use super::parts;
use super::text_input::{InputEvent, TextInput};
use super::theme::p;
use super::Slf;

pub const LABELS: [&str; 3] = ["Like you usually write", "A looser take", "A freer take"];

pub struct Write {
    pub input: Entity<TextInput>,
    pub rewrite: bool,
    pub versions: [String; 3],
    pub busy: [bool; 3],
    pub error: Option<String>,
    pub picked: usize,
    pub copied: Option<usize>,
    pub prompt: String,
    pub to: Option<String>,
    pub lang: Option<String>,
    pub menu: Option<Menu>,
    pub judged: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    To,
    In,
}

pub fn tone_word(hint: &str) -> &'static str {
    if hint.contains("casual") { "casual tone" } else { "work tone" }
}

impl Write {
    pub fn new(cx: &mut Context<Slf>) -> Write {
        let input = cx.new(|cx| TextInput::new("A few words about what to say, or paste a draft", 4000, cx));
        cx.subscribe(&input, |app: &mut Slf, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Submit) {
                app.write_now(cx);
            }
        })
        .detach();
        Write { input, rewrite: false, versions: Default::default(), busy: [false; 3], error: None, picked: 0, copied: None, prompt: String::new(), to: None, lang: None, menu: None, judged: None }
    }
}

impl Slf {
    pub fn judge_writing(&mut self, right: bool, cx: &mut Context<Self>) {
        if self.write.judged.is_none() {
            self.write.judged = Some(right);
            slf::verdict::record(&self.data, "write", right, slf::train::now()).ok();
            self.snap.verdicts = slf::verdict::load(&self.data);
        }
        cx.notify();
    }

    pub fn write_now(&mut self, cx: &mut Context<Self>) {
        let text = self.write.input.read(cx).text().trim().to_string();
        if text.is_empty() || self.write.busy.iter().any(|b| *b) {
            return;
        }
        if !self.write.rewrite && chat::asks(&text) {
            self.write.input.update(cx, |i, cx| i.set_text("", cx));
            self.ask_example(&text, cx);
            return;
        }
        if !slf::train::installed(&self.data) {
            self.write.error = Some("Train slf once first. Then it writes like you, right here on this Mac.".into());
            cx.notify();
            return;
        }
        let action = if self.write.rewrite { Action::Rewrite } else { Action::WriteLikeMe };
        self.write.prompt = chat::prompt(action, &text);
        self.write.versions = Default::default();
        self.write.busy = [true; 3];
        self.write.error = None;
        self.write.copied = None;
        self.write.judged = None;
        self.model.ensure(self.data.clone(), self.prefs.base.clone());
        let lang = self.write.lang.clone().or_else(|| self.prefs.language.clone()).or_else(|| slf::apple::language(&text));
        let tone = self.write.to.as_ref().and_then(|c| self.snap.people.iter().find(|(p, _)| p == c)).map(|(_, h)| h.clone());
        let pieces: Vec<slf::writing::Piece> = slf::writing::pieces_of(&self.data, &[slf::writing::Kind::Mail, slf::writing::Kind::Messages]).into_iter().flat_map(|(_, p)| p).collect();
        let mut system = slf::voice::system_for(lang.as_deref(), tone.as_deref());
        if let Some(style) = slf::reply::style_block(&pieces) {
            system.push_str("\n\n");
            system.push_str(&style);
        }
        let turns = vec![Turn::new("system", &system), Turn::new("user", &self.write.prompt)];
        let rx = model::generate(&self.model, turns, vec![0, 1, 2], 500);
        cx.spawn(async move |this, cx| {
            while let Ok(g) = rx.recv().await {
                let last = matches!(g, Gen::Done(2, _));
                this.update(cx, |app, cx| {
                    match g {
                        Gen::Piece(v, s) => app.write.versions[v] = s,
                        Gen::Done(v, Ok(s)) => {
                            app.write.versions[v] = s;
                            app.write.busy[v] = false;
                        }
                        Gen::Done(v, Err(e)) => {
                            app.write.busy[v] = false;
                            app.write.error = Some(e);
                        }
                    }
                    cx.notify();
                })
                .ok();
                if last {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub fn copy_version(&mut self, v: usize, cx: &mut Context<Self>) {
        let text = self.write.versions[v].clone();
        if text.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        self.write.picked = v;
        self.write.copied = Some(v);
        if v != 0 {
            slf::voice::record_edit(&self.data, &self.write.prompt, &self.write.versions[0], &text, slf::train::now()).ok();
        }
        cx.notify();
    }

    fn person_name(&self, contact: &str) -> String {
        self.snap.waiting.iter().find(|w| w.contact == contact).and_then(|w| w.name.clone()).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| contact.to_string())
    }

    pub fn write_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        self.write.input.update(cx, |i, _| i.styled(px(14.), p.text, p.faint, p.accent, p.tint_strong));
        let rewrite = self.write.rewrite;
        let mode = parts::segmented(vec![
            parts::segment("w-like", "Write it like me", !rewrite).px(px(12.)).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                app.write.rewrite = false;
                cx.notify();
            })),
            parts::segment("w-re", "Rewrite my draft", rewrite).px(px(12.)).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                app.write.rewrite = true;
                cx.notify();
            })),
        ]);
        let head = div()
            .flex()
            .justify_between()
            .items_end()
            .gap(px(16.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(parts::title("Write like me")).child(parts::lead("Give slf a few words or paste a draft. It writes it the way you would.")))
            .child(div().flex_none().child(mode));
        let field = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(parts::small(if rewrite { "Your draft" } else { "What should it say?" }))
            .child(div().min_h(px(64.)).bg(p.card).border_1().border_color(p.field).rounded(px(10.)).px(px(14.)).py(px(12.)).child(self.write.input.clone()));
        let to_label = match &self.write.to {
            Some(c) => {
                let hint = self.snap.people.iter().find(|(p, _)| p == c).map(|(_, h)| tone_word(h)).unwrap_or("your tone");
                format!("{} · {hint}", self.person_name(c))
            }
            None => "Anyone".to_string(),
        };
        let typed = typed_language(self.write.input.read(cx).text());
        let fixed = self.write.lang.clone().or_else(|| self.prefs.language.clone());
        let in_label = match fixed.as_deref().or(typed.as_deref()).and_then(slf::apple::language_name) {
            Some(n) if fixed.is_some() => n.to_string(),
            Some(n) => format!("{n} · same as yours"),
            None => "Same as yours".to_string(),
        };
        let menu = self.write.menu;
        let chip = |id: &'static str, label: String, which: Menu, cx: &mut Context<Self>| {
            div()
                .id(id)
                .flex_none()
                .border_1()
                .border_color(if menu == Some(which) { p.accent } else { p.field })
                .rounded(px(8.))
                .px(px(12.))
                .py(px(6.))
                .cursor_pointer()
                .hover(move |s| s.bg(p.hover))
                .child(label)
                .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                    app.write.menu = if app.write.menu == Some(which) { None } else { Some(which) };
                    cx.notify();
                }))
        };
        let mut options: Vec<(String, Option<String>)> = Vec::new();
        match menu {
            Some(Menu::To) => {
                options.push(("Anyone".into(), None));
                for (c, h) in &self.snap.people {
                    options.push((format!("{} · {}", self.person_name(c), tone_word(h)), Some(c.clone())));
                }
            }
            Some(Menu::In) => {
                options.push(("Same as yours".into(), None));
                for c in super::settings::language_order(&self.snap.langs) {
                    if let Some(n) = slf::apple::language_name(&c) {
                        options.push((n.to_string(), Some(c)));
                    }
                }
            }
            None => {}
        }
        let popup = menu.map(|which| {
            let mut list = div().id("menu-list").w(px(280.)).max_h(px(320.)).overflow_y_scroll().flex().flex_col().py(px(4.)).bg(p.card).border_1().border_color(p.line).rounded(px(10.)).shadow_lg().overflow_hidden();
            if which == Menu::To && self.snap.people.is_empty() {
                list = list.child(div().px(px(12.)).py(px(8.)).text_color(p.soft).child("slf learns how you write to each person once Mail or Messages are on."));
            }
            for (n, (label, value)) in options.into_iter().enumerate() {
                let on = match which {
                    Menu::To => self.write.to == value,
                    Menu::In => self.write.lang == value,
                };
                list = list.child(
                    div()
                        .id(("opt", n))
                        .px(px(12.))
                        .py(px(7.))
                        .mx(px(4.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .when(on, |d| d.bg(p.tint))
                        .hover(move |s| s.bg(p.hover))
                        .truncate()
                        .child(label)
                        .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                            match which {
                                Menu::To => app.write.to = value.clone(),
                                Menu::In => app.write.lang = value.clone(),
                            }
                            app.write.menu = None;
                            cx.notify();
                        })),
                );
            }
            deferred(anchored().offset(point(px(0.), px(36.))).child(list)).with_priority(1)
        });
        let busy = self.write.busy.iter().any(|b| *b);
        let (pop_to, pop_in) = match menu {
            Some(Menu::To) => (popup, None),
            Some(Menu::In) => (None, popup),
            None => (None, None),
        };
        let row = div()
            .flex()
            .gap(px(10.))
            .items_center()
            .child(div().flex_none().text_color(p.soft).child("To"))
            .child(div().flex_none().child(chip("w-to", to_label, Menu::To, cx)).children(pop_to))
            .child(div().flex_none().text_color(p.soft).child("In"))
            .child(div().flex_none().child(chip("w-in", in_label, Menu::In, cx)).children(pop_in))
            .child(div().flex_1())
            .child(div().flex_none().child(parts::primary("write-go", if busy { "Writing…" } else { "Write 3 versions" }).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.write_now(cx)))));
        let started = busy || self.write.versions.iter().any(|v| !v.is_empty());
        let mut cards = div().flex().gap(px(12.)).items_start();
        for v in 0..3 {
            let on = self.write.picked == v && !self.write.versions[v].is_empty();
            let text = &self.write.versions[v];
            let body = if text.is_empty() {
                if self.write.busy[v] { "Writing…".to_string() } else { String::new() }
            } else {
                text.clone()
            };
            let label = if self.write.copied == Some(v) { "Copied" } else if v == self.write.picked { "Copy" } else { "Use this one" };
            let button = if v == self.write.picked { parts::primary(("copy", v), label) } else { parts::ghost(("copy", v), label) };
            cards = cards.child(
                div()
                    .flex_1()
                    .flex_basis(px(0.))
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .p(px(16.))
                    .rounded(px(12.))
                    .bg(p.card)
                    .border_1()
                    .border_color(if on { p.accent } else { p.line })
                    .child(div().text_size(px(12.)).text_color(p.soft).child(LABELS[v]))
                    .child(div().text_size(px(14.)).line_height(px(21.)).text_color(if text.is_empty() { p.soft } else { p.text }).children(body.split('\n').map(|l| div().min_h(px(10.)).child(l.to_string())).collect::<Vec<_>>()))
                    .when(!text.is_empty() && !self.write.busy[v], |d| d.child(div().flex().child(parts::small_button(button).font_weight(FontWeight::MEDIUM).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.copy_version(v, cx)))))),
            );
        }
        let all_done = started && !busy && self.write.versions.iter().any(|v| !v.is_empty());
        let judge = all_done.then(|| match self.write.judged {
            Some(yes) => div().flex().items_center().gap(px(8.)).child(parts::icon("check", 13., p.good)).child(parts::small(if yes { "You said this sounds like you. It counts on Insights." } else { "You said this doesn't sound like you. It counts on Insights." })),
            None => div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(parts::small("Does this sound like you?"))
                .child(parts::small_button(parts::ghost("sounds-yes", "Sounds like me")).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.judge_writing(true, cx))))
                .child(parts::small_button(parts::ghost("sounds-no", "Not me")).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.judge_writing(false, cx)))),
        });
        let foot = match &self.write.error {
            Some(e) => Some(parts::small(e.clone())),
            None if started => Some(parts::faint("slf learns from the version you copy when it isn't the first one.")),
            None => None,
        };
        super::page_frame(
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(head)
                .child(field)
                .child(row)
                .when(started, |d| d.child(cards))
                .children(judge)
                .children(foot),
        )
        .into_any_element()
    }
}

thread_local! {
    static TYPED: std::cell::RefCell<(String, Option<String>)> = const { std::cell::RefCell::new((String::new(), None)) };
}

fn typed_language(text: &str) -> Option<String> {
    TYPED.with(|t| {
        let mut t = t.borrow_mut();
        if t.0 != text {
            *t = (text.to_string(), slf::apple::language(text));
        }
        t.1.clone()
    })
}
