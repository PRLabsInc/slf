use std::collections::{BTreeMap, BTreeSet};

use gpui::{AnyElement, ClickEvent, ClipboardItem, Context, Entity, FontWeight, Window, div, prelude::*, px};

use slf::chat::{self, Action};
use slf::waiting::{self, Incoming};
use slf::writing::Kind;

use super::model::{self, Gen};
use super::parts;
use super::text_input::TextInput;
use super::theme::p;
use super::{Page, Slf, page_frame};

pub const LABELS: [&str; 3] = ["Like you usually do", "Another way", "One more way"];

pub struct Waiting {
    pub selected: Option<String>,
    pub drafts: BTreeMap<String, [String; 3]>,
    pub busy: BTreeSet<String>,
    pub picked: usize,
    pub reply: Entity<TextInput>,
    pub error: Option<String>,
    pub copied: bool,
    pub gist: Entity<TextInput>,
    pub asked: BTreeSet<String>,
}

impl Waiting {
    pub fn new(cx: &mut Context<Slf>) -> Waiting {
        Waiting { selected: None, drafts: BTreeMap::new(), busy: BTreeSet::new(), picked: 0, reply: cx.new(|cx| TextInput::new("Your reply", 4000, cx)), error: None, copied: false, gist: cx.new(|cx| TextInput::new("no, nothing from the past", 400, cx)), asked: BTreeSet::new() }
    }
}

pub fn key(w: &Incoming) -> String {
    format!("{:?}:{}:{}", w.source, w.contact, w.when)
}

pub fn style(hint: &str) -> String {
    hint.trim_start_matches("Write to them the way I usually do: ").trim_end_matches('.').to_string()
}

impl Slf {
    pub fn open_waiting(&self) -> Vec<Incoming> {
        self.snap.waiting.iter().filter(|w| !self.prefs.dismissed.contains(&key(w))).cloned().collect()
    }

    pub fn select_waiting(&mut self, k: String, cx: &mut Context<Self>) {
        self.waiting.selected = Some(k.clone());
        self.waiting.picked = 0;
        self.waiting.copied = false;
        self.waiting.error = None;
        let first = self.waiting.drafts.get(&k).map(|d| d[0].clone()).unwrap_or_default();
        self.waiting.reply.update(cx, |i, cx| i.set_text(&first, cx));
        self.waiting.gist.update(cx, |i, cx| i.set_text("", cx));
        if !self.waiting.drafts.contains_key(&k) {
            self.draft(k, None, cx);
        }
        cx.notify();
    }

    pub fn say_this(&mut self, cx: &mut Context<Self>) {
        let gist = self.waiting.gist.read(cx).text().trim().to_string();
        let Some(k) = self.waiting.selected.clone() else { return };
        if gist.is_empty() {
            return;
        }
        self.waiting.drafts.remove(&k);
        self.waiting.picked = 0;
        self.waiting.copied = false;
        self.waiting.reply.update(cx, |i, cx| i.set_text("", cx));
        self.draft(k, Some(gist), cx);
        cx.notify();
    }

    fn draft(&mut self, k: String, gist: Option<String>, cx: &mut Context<Self>) {
        let Some(w) = self.snap.waiting.iter().find(|w| key(w) == k).cloned() else { return };
        if !slf::train::installed(&self.data) || self.waiting.busy.contains(&k) {
            return;
        }
        let pieces: Vec<slf::writing::Piece> = slf::writing::pieces_of(&self.data, &[Kind::Mail, Kind::Messages]).into_iter().flat_map(|(_, p)| p).collect();
        if gist.is_none() && (self.prefs.answer.leaves_mac() || slf::reply::needs_you(&w.text, &slf::reply::facts(&pieces, &w.text))) {
            self.waiting.asked.insert(k);
            return;
        }
        self.waiting.asked.remove(&k);
        self.waiting.error = None;
        self.waiting.busy.insert(k.clone());
        self.model.ensure(self.data.clone(), self.prefs.base.clone());
        let rx = model::generate(&self.model, slf::reply::turns(&pieces, w.name.as_deref(), &waiting::who(&w), &w.text, gist.as_deref()), vec![0, 1, 2], 300);
        cx.spawn(async move |this, cx| {
            while let Ok(g) = rx.recv().await {
                let last = matches!(g, Gen::Done(2, _));
                this.update(cx, |app, cx| {
                    let slot = app.waiting.drafts.entry(k.clone()).or_default();
                    let (v, text, err) = match g {
                        Gen::Piece(v, s) => (v, Some(s), None),
                        Gen::Done(v, Ok(s)) => (v, Some(s), None),
                        Gen::Done(v, Err(e)) => (v, None, Some(e)),
                    };
                    if let Some(t) = text {
                        slot[v] = t.clone();
                        if v == app.waiting.picked && app.waiting.selected.as_deref() == Some(&k) {
                            app.waiting.reply.update(cx, |i, cx| i.set_text(&t, cx));
                        }
                    }
                    if let Some(e) = err {
                        app.waiting.error = Some(e);
                    }
                    if last {
                        app.waiting.busy.remove(&k);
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
    }

    #[allow(dead_code)]
    pub fn drafted(&self, w: &Incoming) -> bool {
        self.waiting.drafts.get(&key(w)).is_some_and(|d| !d[0].is_empty()) && !self.waiting.busy.contains(&key(w))
    }

    pub fn waiting_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let people = self.open_waiting();
        if people.is_empty() {
            let on = self.snap.sources.iter().any(|s| matches!(s.kind, Kind::Mail | Kind::Messages));
            let why = if on { "Nobody in Mail or Messages is waiting for a reply from you." } else { "Turn on Mail or Messages and slf shows who is waiting for a reply, with drafts in your voice." };
            return page_frame(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(div().flex().flex_col().gap(px(6.)).child(parts::title(if on { "You're all caught up" } else { "Nobody is waiting on you" })).child(parts::lead(why)))
                    .when(!on, |d| d.child(div().flex().child(parts::primary("to-settings", "Open Settings").on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Settings, cx)))))),
            )
            .into_any_element();
        }
        if self.waiting.selected.as_ref().is_none_or(|k| !people.iter().any(|w| &key(w) == k)) {
            let k = key(&people[0]);
            self.select_waiting(k, cx);
        }
        let sel = self.waiting.selected.clone().unwrap_or_default();
        let mut list = div().id("people").w(px(300.)).flex_none().h_full().overflow_y_scroll().border_r_1().border_color(p.line).flex().flex_col().child(
            div().px(px(20.)).pt(px(40.)).pb(px(14.)).flex().flex_col().gap(px(4.)).child(div().text_size(px(24.)).line_height(px(28.)).font_weight(FontWeight::MEDIUM).child(waiting::headline(people.len()))).child(parts::soft("Among people you write to most, newest first")),
        );
        for w in &people {
            let k = key(w);
            let on = k == sel;
            let k2 = k.clone();
            list = list.child(
                div()
                    .id(gpui::SharedString::from(k.clone()))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .px(px(20.))
                    .py(px(11.))
                    .border_t_1()
                    .border_color(p.row)
                    .cursor_pointer()
                    .when(on, |d| d.bg(p.tint).border_l_2().border_color(p.accent))
                    .when(!on, |d| d.hover(move |s| s.bg(p.hover)))
                    .child(div().flex().justify_between().child(div().font_weight(FontWeight::MEDIUM).child(waiting::who(w))).child(div().text_size(px(12.)).text_color(p.faint).child(format!("{} · {}", w.source.label(), super::home::ago(w.when)))))
                    .child(div().text_color(p.soft).truncate().child(waiting::summary(&w.text)))
                    .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.select_waiting(k2.clone(), cx))),
            );
        }
        let w = people.iter().find(|w| key(w) == sel).cloned().unwrap_or_else(|| people[0].clone());
        let who = waiting::who(&w);
        let tone = self.snap.tones.get(&w.contact).map(|h| format!("{} · you write to {} {}", w.source.label(), who, style(h))).unwrap_or_else(|| w.source.label().to_string());
        let bubble = |text: String, mine: bool| {
            div().flex().when(mine, |d| d.justify_end()).child(div().max_w(gpui::relative(0.8)).bg(if mine { p.mine } else { p.theirs }).rounded(px(14.)).px(px(13.)).py(px(9.)).child(text))
        };
        let mut thread = div().flex().flex_col().gap(px(8.));
        if let Some((text, when)) = self.snap.last_sent.get(&w.contact)
            && *when < w.when
        {
            thread = thread.child(bubble(slf::writing::clip(text, 280), true));
        }
        thread = thread.child(bubble(slf::writing::clip(&w.text, 600), false));
        let drafts = self.waiting.drafts.get(&sel).cloned().unwrap_or_default();
        let busy = self.waiting.busy.contains(&sel);
        let engine = slf::train::installed(&self.data);
        let mut cards = div().flex().gap(px(10.));
        for (v, label) in LABELS.iter().enumerate() {
            let on = self.waiting.picked == v;
            let text = drafts[v].clone();
            let body = if text.is_empty() { if busy { "Writing…".to_string() } else { String::new() } } else { text.clone() };
            cards = cards.child(
                div()
                    .id(("draft", v))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .p(px(12.))
                    .rounded(px(10.))
                    .bg(p.card)
                    .border_1()
                    .border_color(if on { p.accent } else { p.line })
                    .cursor_pointer()
                    .child(div().text_size(px(12.)).text_color(p.soft).child(*label))
                    .child(div().line_height(px(19.)).child(body))
                    .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                        app.waiting.picked = v;
                        app.waiting.copied = false;
                        let t = text.clone();
                        app.waiting.reply.update(cx, |i, cx| i.set_text(&t, cx));
                        cx.notify();
                    })),
            );
        }
        self.waiting.reply.update(cx, |i, _| i.styled(px(14.), p.text, p.faint, p.accent, p.tint_strong));
        let open_label = if w.source == Kind::Mail { "Open in Mail" } else { "Open in Messages" };
        let contact = w.contact.clone();
        let src = w.source;
        let k_dismiss = sel.clone();
        let mut detail = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().flex().flex_col().gap(px(4.)).child(div().text_size(px(20.)).font_weight(FontWeight::MEDIUM).child(who.clone())).child(parts::soft(tone)))
            .child(thread);
        let asked = self.waiting.asked.contains(&sel);
        self.waiting.gist.update(cx, |i, _| i.styled(px(14.), p.text, p.faint, p.accent, p.tint_strong));
        let gist_row = |primary: bool, cx: &mut Context<Self>| {
            let button = if primary { parts::primary("say-this", "Write it my way") } else { parts::ghost("say-this", "Rewrite") };
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().flex_1().min_w_0().bg(p.card).border_1().border_color(p.field).rounded(px(10.)).px(px(14.)).py(px(9.)).child(self.waiting.gist.clone()))
                .child(button.on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.say_this(cx))))
        };
        if engine && asked {
            detail = detail
                .child(
                    div()
                        .mt(px(4.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(div().font_weight(FontWeight::MEDIUM).child(format!("Only you know the answer to this one")))
                        .child(parts::soft("slf found nothing about it in your messages, so it won't guess. Say it in a few words and slf writes it the way you text.")),
                )
                .child(gist_row(true, cx));
        } else if engine {
            detail = detail.child(div().mt(px(4.)).child(parts::small("Three replies in your voice. Pick one, change anything."))).child(cards).child(parts::small("Want it to say something else? Tell slf in a few words.")).child(gist_row(false, cx));
        } else if self.snap.trained() {
            detail = detail.child(parts::soft("slf can't start your model on this Mac right now, so there are no drafts. You can still write your reply here."));
        } else {
            detail = detail.child(parts::soft("slf drafts replies here once it has learned your voice. You can write your reply now."));
        }
        detail = detail.child(parts::small("Your reply")).child(div().min_h(px(70.)).bg(p.card).border_1().border_color(p.field).rounded(px(10.)).px(px(14.)).py(px(12.)).child(self.waiting.reply.clone()));
        if let Some(e) = &self.waiting.error {
            detail = detail.child(parts::small(format!("slf couldn't draft a reply: {e}")));
        }
        detail = detail.child(
            div()
                .flex()
                .gap(px(10.))
                .items_center()
                .child(if asked { parts::ghost("copy-reply", if self.waiting.copied { "Copied" } else { "Copy reply" }) } else { parts::primary("copy-reply", if self.waiting.copied { "Copied" } else { "Copy reply" }) }.on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.copy_reply(cx))))
                .child(parts::ghost("open-app", open_label).on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                    let url = if src == Kind::Mail { format!("mailto:{contact}") } else { format!("sms:{contact}") };
                    cx.open_url(&url);
                })))
                .child(parts::quiet("not-needed", "Not needed").on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                    app.prefs.dismissed.push(k_dismiss.clone());
                    app.prefs.save(&app.data);
                    app.waiting.selected = None;
                    cx.notify();
                })))
                .child(div().flex_1())
                .child(parts::faint("Your edits teach slf")),
        );
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .child(list)
            .child(div().id("detail").flex_1().min_w_0().h_full().overflow_y_scroll().px(px(36.)).pt(px(40.)).pb(px(28.)).child(detail))
            .into_any_element()
    }

    pub fn copy_reply(&mut self, cx: &mut Context<Self>) {
        let text = self.waiting.reply.read(cx).text().to_string();
        if text.trim().is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        self.waiting.copied = true;
        if let Some(k) = &self.waiting.selected
            && let Some(w) = self.snap.waiting.iter().find(|w| &key(w) == k)
            && let Some(d) = self.waiting.drafts.get(k)
            && !d[self.waiting.picked].is_empty()
        {
            slf::voice::record_edit(&self.data, &chat::prompt(Action::ReplyAsMe, &w.text), &d[self.waiting.picked], &text, slf::train::now()).ok();
        }
        cx.notify();
    }
}
