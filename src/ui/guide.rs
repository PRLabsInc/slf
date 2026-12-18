use gpui::{AnyElement, ClickEvent, Context, FontWeight, div, prelude::*, px};

use super::reading::Spot;
use super::theme::p;
use super::{Page, Slf, page_frame, parts};


#[allow(dead_code)]
fn bubble(text: &str, mine: bool) -> gpui::Div {
    let p = p();
    let d = div().max_w(px(300.)).px(px(12.)).py(px(7.)).rounded(px(12.)).child(text.to_string());
    if mine { d.bg(p.tint_strong).text_color(p.text) } else { d.bg(p.hover).text_color(p.soft) }
}

#[allow(dead_code)]
fn outcome(icon: &'static str, title: &str, body: &str, example: gpui::Div) -> gpui::Div {
    let p = p();
    div()
        .flex()
        .items_center()
        .gap(px(18.))
        .py(px(16.))
        .child(div().flex_none().size(px(36.)).rounded(px(9.)).bg(p.tint).flex().items_center().justify_center().child(parts::icon(icon, 18., p.mark)))
        .child(div().w(px(260.)).flex_none().flex().flex_col().gap(px(3.)).child(div().font_weight(FontWeight::MEDIUM).child(title.to_string())).child(parts::soft(body.to_string())))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(example))
}

#[allow(dead_code)]
fn step_line(n: usize, of: usize) -> gpui::Div {
    let p = p();
    let mut bars = div().flex().gap(px(6.)).w(px(120.));
    for i in 0..of {
        bars = bars.child(div().flex_1().h(px(3.)).rounded(px(2.)).bg(if i < n { p.accent } else { p.line }));
    }
    div().flex().items_center().child(bars)
}

impl Slf {
    #[allow(dead_code)]
    pub fn mail_on(&self) -> bool {
        Spot::Mail.on(&self.snap.sources) || Spot::Messages.on(&self.snap.sources)
    }

    pub fn guided(&self) -> bool {
        !self.prefs.welcomed && self.snap.sources.is_empty() && self.knows.catalog.docs.is_empty()
    }

    #[allow(dead_code)]
    pub fn guide(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.reading.is_some() || !self.queue.is_empty();
        if !self.prefs.welcomed && self.snap.sources.is_empty() && !busy {
            return self.welcome(cx);
        }
        self.learn_from(cx)
    }

    #[allow(dead_code)]
    fn welcome(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let rows = parts::card()
            .px(px(20.))
            .child(outcome("ask", "Answers questions about your life", "Search your files, mail, and messages privately — with clickable sources.", div().flex().flex_col().gap(px(6.)).child(div().flex().justify_end().child(bubble("When does my car insurance end?", true))).child(div().flex().child(bubble("May 14. From your Kestrel Auto Policy PDF.", false)))))
            .child(div().h(px(1.)).bg(p.row))
            .child(outcome("insights", "Tracks renewals and deadlines", "Automatically files documents by year and flags upcoming expiries.", div().flex().flex_col().gap(px(6.)).child(bubble("Passport renewal · In 5 weeks", false)).child(bubble("Homeowners policy · In 2 months", false))))
            .child(div().h(px(1.)).bg(p.row))
            .child(outcome("write", "Writes like you, anywhere", "Drafts replies and notes in any app — optionally fine-tuned on your voice.", div().flex().items_center().gap(px(8.)).child(parts::kbd("⌃")).child(parts::kbd("⌥")).child(parts::kbd("Space"))));
        page_frame(
            div()
                .flex()
                .flex_col()
                .gap(px(24.))
                .max_w(px(820.))
                .child(div().flex().flex_col().gap(px(10.)).child(parts::hero("Your private AI, on this Mac")).child(div().text_size(px(16.)).line_height(px(24.)).text_color(p.soft).child("Start immediately by picking a folder of documents, or jump straight into Chat. Nothing leaves this Mac.")))
                .child(rows)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(12.))
                        .child(parts::primary("start-folder", "Add a folder").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                            app.prefs.welcomed = true;
                            app.prefs.save(&app.data);
                            app.turn_on(Spot::Folders, cx);
                            app.go(Page::Ask, cx);
                        })))
                        .child(parts::ghost("start-mail", "Connect Mail & Messages").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                            app.prefs.welcomed = true;
                            app.prefs.save(&app.data);
                            app.allow_mail(cx);
                        })))
                        .child(parts::quiet("start-skip", "Skip to Chat").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                            app.prefs.welcomed = true;
                            app.prefs.save(&app.data);
                            app.go(Page::Ask, cx);
                        }))),
                )
                .child(parts::faint("100% local on Apple Silicon. No account required.")),
        )
        .into_any_element()
    }

    #[allow(dead_code)]
    fn allow_mail(&mut self, cx: &mut Context<Self>) {
        for spot in [Spot::Mail, Spot::Messages] {
            self.turn_on(spot, cx);
        }
        if !self.waiting_disk.is_empty() {
            self.page = Page::Home;
            self.open_disk_settings(cx);
        }
        cx.notify();
    }

    #[allow(dead_code)]
    fn learn_from(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let asking = !self.waiting_disk.is_empty();
        let row = |spot: Spot, note: &str| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .py(px(12.))
                .child(super::logos::view(spot.logo(), 28.))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.)).child(div().font_weight(FontWeight::MEDIUM).child(spot.name())).child(parts::note(note.to_string())))
                .child(parts::icon("check", 16., p.mark))
        };
        let list = parts::card().px(px(16.)).child(row(Spot::Mail, "The emails you sent")).child(div().h(px(1.)).bg(p.row)).child(row(Spot::Messages, "The messages you sent"));
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .max_w(px(640.))
            .child(step_line(2, 3))
            .child(div().flex().flex_col().gap(px(8.)).child(parts::hero("What should slf learn from?")).child(parts::lead("Start with what you send most. slf only learns from what you wrote, never from what others wrote to you.")))
            .child(list);
        if asking {
            body = body.child(
                parts::card()
                    .p(px(16.))
                    .gap(px(6.))
                    .border_color(p.accent)
                    .child(div().font_weight(FontWeight::MEDIUM).child("System Settings is open at Full Disk Access"))
                    .child(parts::soft("Find slf in the list and switch it on, then come back."))
                    .child(parts::soft("slf moves on by itself as soon as it can read your mail.")),
            );
            body = body.child(div().flex().items_center().gap(px(16.)).child(parts::primary("open-again", "Open System Settings again").on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.open_disk_settings(cx)))));
        } else {
            body = body.child(div().flex().items_center().gap(px(16.)).child(parts::primary("allow", "Allow access").on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.allow_mail(cx)))));
        }
        body = body.child(
            div()
                .id("use-folder")
                .text_color(p.soft)
                .text_size(px(13.))
                .cursor_pointer()
                .hover(move |s| s.text_color(p.text))
                .child("Skip, use a folder instead")
                .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.turn_on(Spot::Folders, cx))),
        );
        page_frame(body.children(self.notice_line())).into_any_element()
    }

    #[allow(dead_code)]
    fn payoff(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let open = self.open_waiting();
        let reading = self.reading.as_ref().map(|(_, l)| super::reading::shown(l));
        let t = &self.training;
        let failed = !t.running && self.snap.last_attempt.is_some() && reading.is_none();
        let waiting_to_start = !t.running && !failed && self.snap.total() > 0 && reading.is_none() && self.queue.is_empty();
        let mac = slf::setup::hardware();
        let total = self.snap.total();
        let base = self.prefs.base.as_deref().and_then(slf::train::base).filter(|b| slf::train::fits(b, &mac)).or_else(|| slf::voice::pick_base(&mac));
        let (headline, lead) = if failed {
            ("Learning stopped before it finished".to_string(), "Nothing you wrote was lost. Start again and slf learns from the beginning.".to_string())
        } else if waiting_to_start {
            ("Ready to learn how you write".to_string(), format!("slf read {}. Learning runs here on this Mac, then slf can reply, answer and write like you.", super::things(total)))
        } else if let Some(line) = &reading {
            ("slf is reading what you sent".to_string(), line.clone())
        } else {
            ("Getting ready".to_string(), "slf is setting up. This only happens once.".to_string())
        };
        let mut body = div().flex().flex_col().gap(px(20.)).max_w(px(720.)).child(step_line(3, 3)).child(div().flex().flex_col().gap(px(8.)).child(parts::hero(headline)).child(parts::lead(lead)));
        if failed {
            let detail = self.snap.last_attempt.as_ref().and_then(|r| r.error.clone()).map(|e| e.lines().next().unwrap_or_default().chars().take(140).collect::<String>()).unwrap_or_default();
            body = body.child(
                parts::card()
                    .p(px(16.))
                    .gap(px(10.))
                    .child(div().flex().child(parts::primary("retry", "Start again").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                        app.snap.last_attempt = None;
                        app.start_training_quietly(cx);
                    }))))
                    .when(!detail.is_empty(), |d| d.child(parts::faint(format!("What went wrong: {detail}")))),
            );
        } else if waiting_to_start && let Some(b) = base {
            let best = slf::voice::pick_base(&mac).map(|b| b.id);
            let note = super::logos::model_note(b, &mac, &self.data, total, best == Some(b.id));
            let mut card = parts::card()
                .p(px(16.))
                .gap(px(14.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(super::logos::view(super::logos::for_base(b), 26.))
                        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().font_weight(FontWeight::MEDIUM).child(format!("Learns on {}", b.label()))).child(parts::soft(note)))
                        .child(parts::small_button(parts::quiet("pick-model", if self.pick_open { "Done" } else { "Change" })).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                            app.pick_open = !app.pick_open;
                            cx.notify();
                        }))),
                );
            if self.pick_open {
                let mut pick = div().flex().flex_wrap().gap(px(6.));
                for (i, c) in slf::train::choices(&mac).into_iter().enumerate() {
                    let on = c.id == b.id;
                    let id = c.id.to_string();
                    let note = super::logos::model_note(c, &mac, &self.data, total, best == Some(c.id));
                    let note = if slf::voice::downloaded(&slf::train::engine_dir(&self.data).join("models"), c) { format!("on this Mac · {note}") } else { note };
                    pick = pick.child(super::logos::model_chip(("first-model", i), super::logos::for_base(c), c.label(), note, on).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                        app.prefs.base = Some(id.clone());
                        app.prefs.save(&app.data);
                        cx.notify();
                    })));
                }
                card = card.child(parts::faint(format!("Smaller models learn faster; bigger ones sound more like you. This Mac has {:.0} GB of memory.", mac.memory_gb))).child(pick);
            }
            card = card.child(div().flex().items_center().gap(px(14.)).child(parts::primary("start-learning", "Start learning").on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.start_training_quietly(cx)))).child(parts::faint("You can keep working. It pauses while you use your Mac.")));
            body = body.child(card);
        } else if reading.is_some() {
            body = body.child(div().flex().items_center().gap(px(10.)).text_color(p.soft).child(parts::dot(p.good, 8.)).child(format!("{} so far", super::capital(&super::things(total)))));
        }
        if !open.is_empty() {
            let mut people = parts::card().overflow_hidden().child(div().px(px(16.)).py(px(12.)).border_b_1().border_color(p.row).child(parts::heading(format!("Once it knows your voice, slf drafts replies to {}", if open.len() == 1 { "this person".to_string() } else { format!("these {} people", open.len().min(3)) }))));
            for (i, w) in open.iter().take(3).enumerate() {
                let who = slf::waiting::who(w);
                people = people.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .px(px(16.))
                        .py(px(11.))
                        .when(i + 1 < open.len().min(3), |d| d.border_b_1().border_color(p.row))
                        .child(parts::avatar(&parts::initials(&who)))
                        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.)).child(div().flex().gap(px(6.)).child(div().font_weight(FontWeight::MEDIUM).child(who)).child(parts::faint(format!("{} · {}", w.source.label(), super::home::ago(w.when))))).child(div().truncate().text_color(p.soft).child(slf::writing::flat(&w.text)))),
                );
            }
            body = body.child(people);
        }
        page_frame(body.children(self.notice_line())).into_any_element()
    }

    pub fn tell_ready(&mut self) {
        let Some(run) = &self.snap.latest else { return };
        if self.prefs.told_ready == run.id || !self.snap.verdicts.is_empty() {
            return;
        }
        self.prefs.told_ready = run.id.clone();
        self.prefs.save(&self.data);
        super::notify::post("slf writes like you now", "Open slf to reply, ask or write.");
    }
}
