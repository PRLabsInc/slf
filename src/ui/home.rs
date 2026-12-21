use gpui::{AnyElement, ClickEvent, Context, FontWeight, Window, div, prelude::*, px};

use slf::writing;

use super::chart::{self, Line};
use super::data::Range;
use super::parts;
use super::reading::Spot;
use super::theme::p;
use super::{Page, Slf};

impl Slf {
    pub fn home(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let _ = window;
        if self.guided() {
            self.page = super::Page::Ask;
            return self.ask_page(window, cx);
        }
        self.every_day(cx)
    }





    pub fn reading_line(&self) -> Option<gpui::Div> {
        let p = p();
        self.reading.as_ref().map(|(_, line)| div().flex().items_center().gap(px(10.)).text_color(p.soft).child(parts::dot(p.good, 8.)).child(super::reading::shown(line)))
    }

    pub fn notice_line(&self) -> Option<gpui::Div> {
        let p = p();
        self.notice.as_ref().map(|n| div().flex().items_center().gap(px(10.)).text_color(p.soft).child(parts::dot(p.accent, 8.)).child(n.clone()))
    }

    fn door(id: &'static str, icon: &'static str, title: String, body: gpui::AnyElement, action: gpui::Stateful<gpui::Div>) -> gpui::Div {
        let p = p();
        parts::card()
            .flex_1()
            .flex_basis(px(0.))
            .min_w_0()
            .p(px(18.))
            .gap(px(12.))
            .child(div().id(id).flex().items_center().gap(px(10.)).child(div().flex_none().size(px(30.)).rounded(px(8.)).bg(p.tint).flex().items_center().justify_center().child(parts::icon(icon, 16., p.mark))).child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(title)))
            .child(div().flex_1().min_w_0().child(body))
            .child(div().flex().child(action))
    }

    pub fn ask_example(&mut self, q: &str, cx: &mut Context<Self>) {
        self.go(Page::Ask, cx);
        self.ask.input.update(cx, |i, cx| i.set_text(q, cx));
        self.ask_now(cx);
    }

    fn doors(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p = p();
        let example = |id: &'static str, q: &'static str, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px(px(10.))
                .py(px(6.))
                .rounded(px(7.))
                .border_1()
                .border_color(p.line)
                .text_color(p.soft)
                .cursor_pointer()
                .hover(move |s| s.text_color(p.text).border_color(p.field))
                .child(q)
                .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.ask_example(q, cx)))
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(parts::soft("Ask about anything in your messages, mail and files, or tell slf what to write and it writes it your way. Every answer shows where it came from."))
            .child(div().flex().flex_wrap().gap(px(6.)).child(example("ex-last", "Who wrote to me last?", cx)).child(example("ex-find", "Find my passport", cx)).child(example("ex-ins", "When does my car insurance end?", cx)).child(example("ex-write", "Write a note saying I'm running ten minutes late", cx)))
            .child(parts::faint("In any app: select text, then press ⌃ ⌥ Space."));
        let action = parts::primary("door-ask", "Start a chat").on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Ask, cx)));
        div().flex().gap(px(12.)).child(Self::door("door-ask-card", "ask", "Chat with slf".into(), body.into_any_element(), action))
    }

    fn stat(id: &'static str, big: String, small: String) -> gpui::Stateful<gpui::Div> {
        parts::card().id(id).flex_1().flex_basis(px(0.)).min_w_0().p(px(16.)).gap(px(4.)).child(div().text_size(px(24.)).line_height(px(30.)).font_weight(FontWeight::MEDIUM).child(big)).child(parts::soft(small))
    }

    fn every_day(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let s = &self.snap;
        let run = s.latest.as_ref();
        let mut lead = String::new();
        if !s.from_line.is_empty() {
            lead.push_str(&s.from_line);
            lead.push_str(". ");
        }
        if let Some(r) = run {
            lead.push_str(&format!("Last trained {}. ", slf::apple::local_moment(r.finished.unwrap_or(r.started)).to_lowercase()));
        }
        if let Some(l) = &s.languages {
            lead.push_str(l);
            lead.push('.');
        }
        let range = self.range;
        let seg = |id: &'static str, label: &'static str, r: Range, cx: &mut Context<Self>| {
            parts::segment(id, label, range == r).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                app.range = r;
                cx.notify();
            }))
        };
        let hour = slf::insights::local_hour_and_weekday(slf::train::now()).0;
        let hello = match hour {
            5..=11 => "Good morning",
            12..=16 => "Good afternoon",
            17..=23 => "Good evening",
            _ => "Up late",
        };
        let first = slf::profile::owner_name().and_then(|n| n.split_whitespace().next().map(str::to_string));
        let docs = self.knows.catalog.docs.len();
        let years = slf::catalog::years(&self.knows.catalog);
        let span = match (years.last(), years.first()) {
            (Some(a), Some(b)) if a != b => format!(" from {a} to {b}"),
            _ => String::new(),
        };
        let knows = if docs > 0 { format!("slf knows {} of your documents{span}, and can search {} passages from your messages, mail and files.", writing::count(docs as u64), writing::count(s.read() as u64)) } else { format!("slf can search {} passages from your messages, mail and files. {}", writing::count(s.read() as u64), lead.trim()) };
        let head = div()
            .flex()
            .justify_between()
            .items_start()
            .gap(px(20.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(parts::hero(match first { Some(name) => format!("{hello}, {name}"), None => hello.to_string() })).child(parts::lead(knows)))
            .child(parts::small_button(parts::ghost("learn-again", "Learn again")).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.start_training_quietly(cx))));
        let read_inside = self.knows.read();
        let read_pct = if docs > 0 { ((read_inside as f64 / docs as f64) * 100.0).round() as u32 } else { 0 };
        let read_big = if docs > 0 { format!("{read_pct}%") } else { writing::count(read_inside as u64) };
        let read_sub = if docs > 0 {
            format!("{} of {} Mac docs learned", writing::count(read_inside as u64), writing::count(docs as u64))
        } else {
            "read inside, line by line".into()
        };
        let ahead = self.ahead_count();
        let stats = div()
            .flex()
            .gap(px(12.))
            .child(Self::stat("st-docs", writing::count(docs as u64), "documents, sorted by year".into()).cursor_pointer().on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Documents, cx))))
            .child(Self::stat("st-read", read_big, read_sub).cursor_pointer().on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Insights, cx))))
            .child(Self::stat("st-ahead", writing::count(ahead as u64), "dates still ahead of you".into()).cursor_pointer().on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Insights, cx))))
            .child(Self::stat("st-pass", writing::count(s.read() as u64), "passages you can ask about".into()).cursor_pointer().on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Ask, cx))));
        let coming = self.coming_card(4, cx);
        let latest = self.latest_card(5, cx);
        let range_pick = parts::segmented(vec![seg("r30", "30 days", Range::Month, cx), seg("ryear", "Year", Range::Year, cx), seg("rall", "All", Range::All, cx)]);
        let doors = self.doors(cx);
        let lost_names: Vec<&str> = self.waiting_disk.iter().filter(|s| matches!(s, Spot::Mail | Spot::Messages)).map(|s| s.name()).collect();
        let lost = (self.lost_access && !lost_names.is_empty()).then(|| {
            parts::card().border_color(p.accent).p(px(16.)).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(parts::heading(format!("slf can't read {} right now", lost_names.join(" and "))))
                            .child(parts::small("macOS switched off Full Disk Access when slf updated, so what you see below is old. Turn slf off and on again in the list that opens, and slf catches up on its own.")),
                    )
                    .child(parts::primary("regrant", "Turn access back on").on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.open_disk_settings(cx)))),
            )
        });
        let (right, judged) = slf::verdict::tally(&s.verdicts);
        let check_label = if judged > 0 { slf::verdict::line(right, judged) } else { "See what slf knows about you".to_string() };
        let footer = div()
            .flex()
            .items_center()
            .gap(px(16.))
            .child(div().flex_1().min_w_0().child(parts::faint(if self.prefs.answer.leaves_mac() { format!("What you ask goes to {}. Everything else runs on this Mac.", self.prefs.answer.label()) } else { "Everything ran on this Mac. Nothing was sent to an AI company.".to_string() })))
            .child(parts::small_button(parts::quiet("check", check_label)).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Insights, cx))));
        let today = slf::train::now() / 86_400;
        let lanes = super::data::series(&s.days, self.range, today);
        let chart_card = parts::card()
            .p(px(16.))
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(match self.range {
                        Range::Month => "What you wrote, by day",
                        _ => "What you wrote, by month",
                    }))
                    .child(legend("Mail", p.blue))
                    .child(legend("Messages", p.good))
                    .child(legend("Notes and files", p.chart_coral))
                    .child(range_pick),
            )
            .child(if lanes.iter().all(|v| v.iter().all(|x| *x == 0.0)) {
                div().h(px(130.)).flex().items_center().child(parts::soft("Nothing dated in this range yet.")).into_any_element()
            } else {
                chart::chart_with(
                    vec![
                        Line { color: p.blue, points: lanes.iter().map(|v| v[0]).collect(), fill: false },
                        Line { color: p.good, points: lanes.iter().map(|v| v[1]).collect(), fill: false },
                        Line { color: p.chart_coral, points: lanes.iter().map(|v| v[2]).collect(), fill: false },
                    ],
                    130.,
                    true,
                    lanes.iter().map(|v| format!("Mail {}, messages {}, notes and files {}", v[0] as u64, v[1] as u64, v[2] as u64)).collect(),
                    &p,
                )
                .into_any_element()
            });
        div()
            .id("page")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .child(div().px(px(48.)).pt(px(40.)).pb(px(40.)).flex().flex_col().gap(px(18.)).child(head).children(lost).children(self.notice_line()).child(stats).children(self.rollups_card(cx)).child(div().flex().items_start().gap(px(12.)).child(div().flex_1().min_w_0().child(doors)).child(div().flex_1().min_w_0().child(coming))).child(latest).child(chart_card).child(footer))
            .into_any_element()
    }
}

pub fn legend(name: &'static str, color: gpui::Hsla) -> gpui::Div {
    let p = p();
    div().flex().items_center().gap(px(6.)).text_color(p.soft).child(div().w(px(10.)).h(px(2.)).bg(color)).child(name)
}


pub fn ago(when: u64) -> String {
    let now = slf::train::now();
    let secs = now.saturating_sub(when);
    match secs {
        s if s < 3600 => "just now".into(),
        s if s < 86_400 => format!("{} h", s / 3600),
        s if s < 2 * 86_400 => "1 day".into(),
        s => format!("{} days", s / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ago_formats_human_intervals() {
        assert_eq!(ago(slf::train::now()), "just now");
        assert_eq!(ago(slf::train::now() - 5 * 86_400), "5 days");
    }
}
