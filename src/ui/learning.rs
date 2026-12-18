use gpui::{AnyElement, ClickEvent, Context, FontWeight, div, prelude::*, px};

use slf::insights;

use super::chart::{self, Line};
use super::theme::p;
use super::{Page, Slf, parts};

impl Slf {
    pub fn learning_screen(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let t = &self.training;
        let now = slf::train::RIGHT_AWAY.load(std::sync::atomic::Ordering::SeqCst);
        let again = self.snap.trained();
        let open = self.open_waiting();
        let names: Vec<String> = open.iter().take(2).map(slf::waiting::who).collect();
        let reply_line = match names.len() {
            0 => "Draft replies in your words".to_string(),
            1 => format!("Draft your reply to {}", names[0]),
            _ if open.len() > 2 => format!("Draft replies to {}, {} and {} more", names[0], names[1], open.len() - 2),
            _ => format!("Draft replies to {} and {}", names[0], names[1]),
        };
        let row = |icon: &'static str, text: String| div().flex().items_center().gap(px(12.)).child(div().flex_none().size(px(28.)).rounded(px(7.)).bg(p.tint).flex().items_center().justify_center().child(parts::icon(icon, 14., p.mark))).child(div().flex_1().min_w_0().child(text));
        let unlocks = parts::card()
            .p(px(16.))
            .gap(px(12.))
            .child(parts::heading(if again { "When it's done, slf will" } else { "When it's done, slf can" }))
            .child(row("waiting", reply_line))
            .child(row("ask", "Answer questions like \u{201c}Who wrote to me last?\u{201d}".to_string()))
            .child(row("write", "Write like you in any app with ⌃ ⌥ Space".to_string()));
        let i = &self.snap.insights;
        let mut found: Vec<gpui::Div> = Vec::new();
        let fact = |icon: &'static str, big: String, small: String| {
            div()
                .flex()
                .items_start()
                .gap(px(12.))
                .child(div().flex_none().size(px(28.)).rounded(px(7.)).bg(p.tint).flex().items_center().justify_center().child(parts::icon(icon, 14., p.mark)))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().font_weight(FontWeight::MEDIUM).child(big)).child(parts::small(small)))
        };
        if self.snap.total() > 0 {
            found.push(fact("learned", format!("It read {}", super::things(self.snap.total())), if self.snap.from_line.is_empty() { "All on this Mac.".into() } else { format!("{}. All on this Mac.", self.snap.from_line) }));
        }
        if let Some((name, _)) = self.snap.top_to.first() {
            let rest: Vec<String> = self.snap.top_to.iter().skip(1).take(2).map(|(n, _)| n.clone()).collect();
            found.push(fact("waiting", format!("You write to {name} the most"), if rest.is_empty() { "More than anyone else.".to_string() } else { format!("More than anyone else. Then {}.", rest.join(" and ")) }));
        }
        if let Some((from, to)) = insights::peak_window(&i.hours) {
            found.push(
                fact("insights", format!("You write most between {} and {}", insights::hour_label(from), insights::hour_label(to)), match insights::busiest_day(&i.weekdays) {
                    Some(day) => format!("{day} is your busiest day."),
                    None => "Across every day of the week.".into(),
                })
                .child(div().flex_none().w(px(120.)).child(chart::chart(vec![Line { color: p.chart_coral, points: i.hours.iter().map(|h| *h as f64).collect(), fill: true }], 36., false, &p))),
            );
        }
        if let Some(w) = i.message_words {
            found.push(fact("write", format!("Your typical message is {w} words"), format!("{} end with no period. {} ask a question.", insights::percent(i.no_period), insights::percent(i.questions))));
        }
        if !i.phrases.is_empty() {
            found.push(fact("ask", format!("You keep saying \u{201c}{}\u{201d}", i.phrases[0]), if i.phrases.len() > 1 { format!("Also: {}.", i.phrases.iter().skip(1).take(4).cloned().collect::<Vec<_>>().join(", ")) } else { "It shows up again and again in what you send.".into() }));
        }
        if !i.top_emoji.is_empty() {
            found.push(fact("check", format!("Your emoji: {}", i.top_emoji.join(" ")), format!("In {} of what you send.", insights::percent(i.emoji))));
        }
        let names: Vec<String> = self.snap.top_to.iter().flat_map(|(n, _)| n.split_whitespace().map(|w| w.to_lowercase()).collect::<Vec<_>>()).collect();
        let words: Vec<String> = i.words.iter().filter(|w| !names.contains(w)).take(5).cloned().collect();
        if !i.openers.is_empty() {
            found.push(fact("write", format!("You often open with \u{201c}{}\u{201d}", if i.openers[0] == "i" { "I".to_string() } else { i.openers[0].clone() }), if words.is_empty() { String::new() } else { format!("Words you lean on: {}.", words.join(", ")) }));
        }
        let total_found = found.len();
        let shown = ((3.0 + t.share() * 1.7 * total_found as f32).ceil() as usize).min(total_found);
        let mut findings = parts::card().p(px(16.)).gap(px(14.)).child(parts::heading("What slf has found about you so far"));
        for f in found.into_iter().take(shown) {
            findings = findings.child(f);
        }
        if shown < total_found {
            findings = findings.child(parts::faint(format!("{} more coming as it learns.", total_found - shown)));
        } else if total_found > 0 {
            findings = findings.child(parts::faint("Counted from your own messages. Nothing left this Mac. See all of it on Insights when learning is done."));
        }
        let pct = t.percent();
        let big = if t.paused() {
            format!("{pct}% learned · Paused while you use your Mac")
        } else if let Some(f) = t.fetch.filter(|_| t.progress.is_none()) {
            format!("Downloading the model · {}%", (f * 100.0).round() as u32)
        } else if t.check.is_some() {
            format!("100% learned · Checking ({pct}%)")
        } else if t.progress.is_some() {
            match t.left_secs() {
                Some(s) => format!("{pct}% learned · {} left", slf::estimate::label(s)),
                None => format!("{pct}% learned"),
            }
        } else {
            match t.left_secs() {
                Some(s) => format!("{} left", slf::estimate::label(s)),
                None => t.headline(),
            }
        };
        div()
            .id("learning")
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .child(div().w(px(940.)).max_w_full().px(px(32.)).flex().items_start().gap(px(28.)).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .child(parts::hero(if again { "slf is learning from your latest messages" } else { "slf is learning you" }))
                    .child(div().text_size(px(30.)).font_weight(FontWeight::MEDIUM).text_color(p.mark).child(big))
                    .child(parts::meter(t.share(), 8.))
                    .child(div().flex().justify_between().child(parts::soft(t.headline())).child(parts::soft(t.step_line())))
                    .child(parts::lead(match (again, now) {
                        (true, true) => "slf is closed until it's done, so every reply uses the new version. It's learning right away, so your Mac may feel a little slower. You can close this window; the time left is in the menu bar.",
                        (true, false) => "slf is closed until it's done, so every reply uses the new version. It pauses while you use your Mac. You can close this window; the time left is in the menu bar.",
                        (false, true) => "slf is closed until it knows how you write, so its first replies already sound like you. It's learning right away, so your Mac may feel a little slower. You can close this window; the time left is in the menu bar.",
                        (false, false) => "slf is closed until it knows how you write, so its first replies already sound like you. It pauses while you use your Mac. You can close this window; the time left is in the menu bar.",
                    }))
                    .child(unlocks)
                    .child(
                        div()
                            .flex()
                            .gap(px(10.))
                            .child(if now {
                                parts::ghost("learning-gentle", "Only when I'm away").on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                    slf::train::RIGHT_AWAY.store(false, std::sync::atomic::Ordering::SeqCst);
                                    cx.notify();
                                }))
                            } else {
                                parts::primary("learning-now", "Learn now").on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                    slf::train::RIGHT_AWAY.store(true, std::sync::atomic::Ordering::SeqCst);
                                    cx.notify();
                                }))
                            })
                            .child(parts::ghost("learning-settings", "Settings").on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Settings, cx))))
                            .child(parts::quiet("learning-stop", "Stop learning").on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.stop_training(cx)))),
                    ),
            ).when(total_found > 0, |d| d.child(div().flex_1().min_w_0().child(findings))))
            .into_any_element()
    }
}
