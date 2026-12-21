use gpui::{AnyElement, ClickEvent, Context, Entity, Window, div, prelude::*, px};

use slf::writing;

use super::data::{Group, Item};
use super::parts;
use super::text_input::{InputEvent, TextInput};
use super::theme::p;
use super::{Page, Slf, page_frame};

pub const SHOWN: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Since {
    Any,
    Week,
    Month,
    Year,
    Custom,
}

impl Since {
    pub const ALL: [Since; 5] = [Since::Any, Since::Week, Since::Month, Since::Year, Since::Custom];

    pub fn label(self) -> &'static str {
        match self {
            Since::Any => "Any time",
            Since::Week => "Past week",
            Since::Month => "Past month",
            Since::Year => "This year",
            Since::Custom => "Dates",
        }
    }

    fn days(self) -> Option<i64> {
        match self {
            Since::Any | Since::Year | Since::Custom => None,
            Since::Week => Some(7),
            Since::Month => Some(30),
        }
    }

    pub fn has_day(self, year: i32, month: Option<u32>, day: Option<u32>, range: Range) -> bool {
        let now = super::insights::today();
        match self {
            Since::Any => true,
            Since::Custom => {
                let first = day_number(year, month.unwrap_or(1), day.unwrap_or(1));
                let last = day_number(year, month.unwrap_or(12), day.unwrap_or(if month.is_some() { 28 } else { 31 }));
                range.0.is_none_or(|from| last >= from) && range.1.is_none_or(|to| first <= to)
            }
            Since::Year => year == now.0,
            _ => {
                let (Some(m), Some(d)) = (month, day) else { return false };
                let gap = day_number(now.0, now.1, now.2) - day_number(year, m, d);
                gap >= 0 && gap <= self.days().unwrap_or(0)
            }
        }
    }

    pub fn has_time(self, when: Option<u64>, range: Range) -> bool {
        if self == Since::Any {
            return true;
        }
        let Some(when) = when else { return false };
        if self == Since::Custom {
            let day = (when / 86_400) as i64 + EPOCH_DAY;
            return range.0.is_none_or(|from| day >= from) && range.1.is_none_or(|to| day <= to);
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        now.saturating_sub(when) <= self.days().unwrap_or(365) as u64 * 86_400
    }
}

pub type Range = (Option<i64>, Option<i64>);

const EPOCH_DAY: i64 = 719_468;

pub fn day_of(text: &str) -> Option<i64> {
    let bits: Vec<i64> = text.split(|c: char| !c.is_ascii_digit()).filter(|b| !b.is_empty()).filter_map(|b| b.parse().ok()).collect();
    match bits.as_slice() {
        [y, m, d] if *y > 1900 && (1..=12).contains(m) && (1..=31).contains(d) => Some(day_number(*y as i32, *m as u32, *d as u32)),
        [m, d, y] if *y > 1900 && (1..=12).contains(m) && (1..=31).contains(d) => Some(day_number(*y as i32, *m as u32, *d as u32)),
        _ => None,
    }
}

fn day_number(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y as i64 - 1 } else { y as i64 };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe
}

pub struct Learned {
    pub since: Since,
    pub from: Entity<TextInput>,
    pub to: Entity<TextInput>,
    pub confirm: Option<String>,
    pub tab: Option<Group>,
    pub search: Entity<TextInput>,
    pub query: String,
    pub docs: bool,
}

impl Learned {
    pub fn new(cx: &mut Context<Slf>) -> Learned {
        let search = cx.new(|cx| TextInput::new("Search", 200, cx));
        cx.subscribe(&search, |app: &mut Slf, _, ev: &InputEvent, cx| {
            if let InputEvent::Changed(t) = ev {
                app.learned.query = t.clone();
                cx.notify();
            }
        })
        .detach();
        let from = cx.new(|cx| TextInput::new("From 2026-01-31", 12, cx));
        let to = cx.new(|cx| TextInput::new("To 2026-12-31", 12, cx));
        for e in [&from, &to] {
            cx.subscribe(e, |_: &mut Slf, _, ev: &InputEvent, cx| {
                if let InputEvent::Changed(_) = ev {
                    cx.notify();
                }
            })
            .detach();
        }
        Learned { since: Since::Any, from, to, confirm: None, tab: None, search, query: String::new(), docs: std::env::var("SLF_LEARNED").is_err() }
    }
}

pub fn meta(i: &Item) -> String {
    let date = i.when.map(slf::apple::local_day).unwrap_or_default();
    let lang = i.learned.language.as_deref().filter(|l| *l != "en").and_then(slf::apple::language_name);
    let mut parts: Vec<String> = Vec::new();
    match i.group {
        Group::Edits => parts.push("Your edit".into()),
        Group::Mail => parts.push("Email you sent".into()),
        Group::Messages => parts.push("Message you sent".into()),
        Group::Notes => parts.push("Note".into()),
        Group::Files => parts.push(if i.title.is_empty() { "File".into() } else { i.title.clone() }),
        Group::Chats => parts.push("Chat".into()),
    }
    if !date.is_empty() {
        parts.push(date);
    }
    if let Some(l) = lang {
        parts.push(l.to_string());
    }
    parts.join(" · ")
}

fn folded_has(i: &Item, folded_q: &str) -> bool {
    FOLDED.with(|f| {
        let mut f = f.borrow_mut();
        if f.len() > 50_000 {
            f.clear();
        }
        let text = f.entry(i.learned.id.clone()).or_insert_with(|| format!("{}\n{}", slf::apple::strip_marks(&i.learned.text), slf::apple::strip_marks(&i.learned.prompt)));
        text.contains(folded_q)
    })
}

thread_local! {
    static FOLDED: std::cell::RefCell<std::collections::HashMap<String, String>> = std::cell::RefCell::new(std::collections::HashMap::new());
    static ROWS: std::cell::RefCell<std::collections::HashMap<String, (gpui::SharedString, gpui::SharedString)>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

fn row_text(i: &Item) -> (gpui::SharedString, gpui::SharedString) {
    ROWS.with(|r| {
        let mut r = r.borrow_mut();
        if r.len() > 50_000 {
            r.clear();
        }
        r.entry(i.learned.id.clone()).or_insert_with(|| (writing::flat(&i.learned.text).into(), meta(i).into())).clone()
    })
}

impl Slf {
    fn forget(&mut self, id: String, cx: &mut Context<Self>) {
        slf::voice::forget(&self.data, &id).ok();
        self.snap.items.retain(|i| i.learned.id != id);
        self.snap.counts = super::data::label(&self.snap.items);
        self.notice = Some("slf will leave that out from the next training on.".into());
        cx.notify();
    }

    fn read_documents(&mut self, tabs: gpui::Div, q: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let range: Range = (day_of(self.learned.from.read(cx).text()), day_of(self.learned.to.read(cx).text()));
        let catalog = self.knows.catalog.clone();
        let tags = self.knows.tags.clone();
        let mut runs: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for d in &catalog.docs {
            if let Some(s) = d.series.as_deref() {
                *runs.entry(s).or_insert(0) += 1;
            }
        }
        let low = q.to_lowercase();
        let labels = |file: &str| tags.get(file).cloned().unwrap_or_default();
        let mut shown: Vec<&slf::catalog::Doc> = catalog
            .docs
            .iter()
            .filter(|d| self.learned.since.has_day(d.year, d.month, d.day, range))
            .filter(|d| {
                low.is_empty()
                    || d.title.to_lowercase().contains(&low)
                    || d.area.to_lowercase().contains(&low)
                    || d.series.as_deref().is_some_and(|s| s.to_lowercase().contains(&low))
                    || labels(&d.file).iter().any(|t| t.to_lowercase().contains(&low))
                    || self.knows.cards.get(&d.file).is_some_and(|c| c.what.to_lowercase().contains(&low))
            })
            .collect();
        shown.sort_by_key(|d| (std::cmp::Reverse(self.knows.cards.get(&d.file).map(|c| c.at).unwrap_or(0)), std::cmp::Reverse((d.year, d.month, d.day))));
        let total = shown.len();
        let read = self.knows.read();
        let labelled = catalog.docs.iter().filter(|d| !labels(&d.file).is_empty()).count();
        let in_series = catalog.docs.iter().filter(|d| d.series.is_some()).count();
        let pill = |text: String, strong: bool| div().flex_none().px(px(8.)).py(px(2.)).rounded(px(999.)).border_1().border_color(if strong { p.accent } else { p.line }).text_size(px(12.)).text_color(if strong { p.text } else { p.soft }).child(text);
        let mut list = parts::card().overflow_hidden();
        if total == 0 {
            list = list.child(div().px(px(16.)).py(px(14.)).child(parts::soft(if catalog.docs.is_empty() { "No documents read yet." } else { "Nothing matches. Try a different search or time range." })));
        }
        for (n, d) in shown.into_iter().take(SHOWN).enumerate() {
            let card = self.knows.cards.get(&d.file);
            let what = match card {
                Some(c) if !c.what.is_empty() => c.what.clone(),
                _ if d.private => "Kept by name only. slf never opens files in this folder.".to_string(),
                _ => "Waiting to be read.".to_string(),
            };
            let dated = match d.dated {
                slf::catalog::Dated::Name => format!("{} · date from its name", d.year),
                slf::catalog::Dated::Folder => format!("{} · date from its folder", d.year),
                slf::catalog::Dated::Added => format!("{} · the day it was saved", d.year),
            };
            let mut marks = div().flex().flex_wrap().items_center().gap(px(6.)).child(pill(d.area.clone(), false));
            for t in labels(&d.file) {
                marks = marks.child(pill(t.to_string(), false));
            }
            if let Some(s) = d.series.as_deref() {
                marks = marks.child(pill(format!("{s} · {} in series", runs.get(s).copied().unwrap_or(1)), true));
            }
            marks = marks.child(div().text_size(px(12.)).text_color(p.faint).child(dated));
            let (file, title) = (d.file.clone(), d.title.clone());
            list = list.child(
                div()
                    .id(("read-doc", n))
                    .flex()
                    .items_start()
                    .gap(px(14.))
                    .px(px(16.))
                    .py(px(12.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.hover))
                    .when(n + 1 < total.min(SHOWN), |x| x.border_b_1().border_color(p.row))
                    .child(super::logos::view(super::logos::Logo::Folder, 26.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .child(div().truncate().child(d.title.clone()))
                            .child(div().text_size(px(13.)).text_color(if card.is_some() { p.soft } else { p.faint }).child(what))
                            .child(marks),
                    )
                    .child({
                        let path = d.file.clone();
                        div()
                            .id(("reveal-doc", n))
                            .flex_none()
                            .h(px(28.))
                            .px(px(10.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(p.line)
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .text_color(p.soft)
                            .hover(move |s| s.bg(p.card).text_color(p.text))
                            .child("Show in Finder")
                            .on_click(move |_: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                super::insights::reveal(&path);
                            })
                    })
                    .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                        app.go(Page::Documents, cx);
                        app.find.update(cx, |i, cx| i.set_text(&title, cx));
                        app.knows.query = title.clone();
                        app.knows.open = Some(file.clone());
                        cx.notify();
                    })),
            );
        }
        let more = (total > SHOWN).then(|| parts::faint(format!("Showing {SHOWN} of {}. Search to find the rest.", writing::count(total as u64))));
        let lead = format!(
            "{} of {} documents read. slf reads documents only with a model on this Mac. See how each one was summarized and filed.",
            writing::count(read as u64),
            writing::count(catalog.docs.len() as u64),
        );
        let _ = (labelled, in_series);
        let switcher = parts::segmented(vec![
            parts::segment("lib-docs-1", "Documents", false).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Documents, cx))),
            parts::segment("lib-read-1", "What slf read", true),
        ]);
        page_frame(
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .justify_between()
                        .gap(px(16.))
                        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(parts::hero("Library")).child(parts::lead(lead)))
                        .child(switcher),
                )
                .children(self.notice_line())
                .child(tabs)
                .child(list)
                .children(more),
        )
        .into_any_element()
    }

    pub fn learned_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        self.learned.search.update(cx, |i, _| i.styled(px(13.), p.text, p.faint, p.accent, p.tint_strong));
        let tab = self.learned.tab;
        let mut tabs = div().flex().gap(px(6.)).items_center();
        let label = |name: &str, n: usize| format!("{name} {}", writing::count(n as u64));
        let have_docs = !self.knows.catalog.docs.is_empty();
        let docs_on = self.learned.docs && have_docs;
        if have_docs {
            tabs = tabs.child(parts::tab("tab-docs", label("Documents", self.knows.catalog.docs.len()), docs_on).px(px(12.)).py(px(6.)).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                app.learned.docs = true;
                cx.notify();
            })));
        }
        tabs = tabs.child(parts::tab("tab-all", label("Writing", self.snap.total()), !docs_on && tab.is_none()).px(px(12.)).py(px(6.)).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
            app.learned.tab = None;
            app.learned.docs = false;
            cx.notify();
        })));
        for g in Group::TABS {
            let n = self.snap.counts.get(&g).copied().unwrap_or(0);
            if n == 0 {
                continue;
            }
            tabs = tabs.child(parts::tab(("tab", g as usize), label(g.label(), n), !docs_on && tab == Some(g)).px(px(12.)).py(px(6.)).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                app.learned.tab = Some(g);
                app.learned.docs = false;
                cx.notify();
            })));
        }
        tabs = tabs.child(div().flex_1()).child(
            div().w(px(220.)).flex().items_center().gap(px(8.)).border_1().border_color(p.field).rounded(px(8.)).px(px(10.)).py(px(6.)).child(parts::icon("ask", 13., p.soft)).child(div().flex_1().min_w_0().child(self.learned.search.clone())),
        );
        let since = self.learned.since;
        tabs = tabs.child(parts::segmented(
            Since::ALL
                .into_iter()
                .enumerate()
                .map(|(n, s)| {
                    parts::segment(("since", n), s.label(), since == s).text_size(px(12.)).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                        app.learned.since = s;
                        cx.notify();
                    }))
                })
                .collect(),
        ));
        if since == Since::Custom {
            for e in [&self.learned.from, &self.learned.to] {
                e.update(cx, |i, _| i.styled(px(13.), p.text, p.faint, p.accent, p.tint_strong));
            }
            let boxed = |e: &Entity<TextInput>| div().w(px(150.)).border_1().border_color(p.field).rounded(px(8.)).px(px(10.)).py(px(6.)).child(e.clone());
            tabs = div().flex().flex_col().gap(px(10.)).child(tabs).child(div().flex().items_center().justify_end().gap(px(8.)).child(parts::small("Year-month-day")).child(boxed(&self.learned.from)).child(boxed(&self.learned.to)));
        }
        let range: Range = (day_of(self.learned.from.read(cx).text()), day_of(self.learned.to.read(cx).text()));
        let q = self.learned.query.trim().to_string();
        if docs_on {
            return self.read_documents(tabs, &q, cx);
        }
        let folded_q = (!q.is_empty()).then(|| slf::apple::strip_marks(&q));
        let shown: Vec<&Item> = self.snap.items.iter().filter(|i| tab.is_none_or(|t| i.group == t)).filter(|i| since.has_time(i.when, range)).filter(|i| folded_q.as_deref().is_none_or(|fq| folded_has(i, fq))).collect();
        let total = shown.len();
        let confirm = self.learned.confirm.clone();
        let confirming = confirm.as_deref();
        let mut list = parts::card().overflow_hidden();
        if total == 0 {
            list = list.child(div().px(px(16.)).py(px(14.)).child(parts::soft(if self.snap.total() == 0 {
                "Nothing here yet. Turn on Messages or Mail in Settings and what slf reads shows up here."
            } else {
                "Nothing matches. Try a different search or time range."
            })));
        }
        for (n, i) in shown.into_iter().take(SHOWN).enumerate() {
            let id = i.learned.id.clone();
            let (flat, line) = row_text(i);
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .px(px(16.))
                    .py(px(12.))
                    .when(n + 1 < total.min(SHOWN), |d| d.border_b_1().border_color(p.row))
                    .child(super::logos::view(match i.group {
                        Group::Mail => super::logos::MAIL,
                        Group::Messages => super::logos::MESSAGES,
                        Group::Notes => super::logos::NOTES,
                        Group::Files => super::logos::Logo::Folder,
                        Group::Chats => if i.learned.kind == Some(slf::writing::Kind::Claude) { super::logos::Logo::Claude } else { super::logos::Logo::OpenAi },
                        Group::Edits => super::logos::Logo::Edits,
                    }, 26.))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().truncate().child(flat)).child(div().text_size(px(12.)).text_color(p.faint).child(line)))
                    .children(i.file.clone().map(|path| {
                        div()
                            .id(gpui::SharedString::from(format!("rev-{id}")))
                            .flex_none()
                            .h(px(28.))
                            .px(px(10.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(p.line)
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(p.soft)
                            .hover(move |s| s.bg(p.hover))
                            .child("Show in Finder")
                            .on_click(move |_: &ClickEvent, _, _| super::insights::reveal(&path))
                    }))
                    .children((confirming == Some(id.as_str())).then(|| {
                        let yes = id.clone();
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(parts::small("Remove slf's copy? Your file stays."))
                            .child(parts::small_button(parts::primary(gpui::SharedString::from(format!("yes-{id}")), "Forget it")).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                                app.learned.confirm = None;
                                app.forget(yes.clone(), cx);
                            })))
                            .child(parts::small_button(parts::ghost(gpui::SharedString::from(format!("no-{id}")), "Keep")).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                                app.learned.confirm = None;
                                cx.notify();
                            })))
                    }))
                    .when(confirming != Some(id.as_str()), |d| d.child(
                        div()
                            .id(gpui::SharedString::from(format!("del-{id}")))
                            .flex_none()
                            .h(px(28.))
                            .px(px(10.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(p.line)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(p.soft)
                            .hover(move |s| s.bg(p.hover))
                            .child("Forget")
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |app, _: &ClickEvent, _, cx| {
                                    app.learned.confirm = Some(id.clone());
                                    cx.notify();
                                }
                            })),
                    )),
            );
        }
        let more = (total > SHOWN).then(|| parts::faint(format!("Showing {SHOWN} of {}. Search to find the rest.", writing::count(total as u64))));
        let switcher = parts::segmented(vec![
            parts::segment("lib-docs-2", "Documents", false).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Documents, cx))),
            parts::segment("lib-read-2", "What slf read", true),
        ]);
        let lead = if self.snap.total() == 0 {
            "Everything slf reads from your files, Mail, and Messages appears here so you can inspect or delete it anytime.".to_string()
        } else {
            format!("Everything slf read from {}. Forget only removes slf's own copy. Your files, mail and messages are never deleted or changed.", super::things(self.snap.total()))
        };
        let has_sources = !self.snap.sources.is_empty();
        page_frame(
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .justify_between()
                        .gap(px(16.))
                        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(parts::hero("Library")).child(parts::lead(lead)))
                        .child(switcher),
                )
                .children(self.notice_line())
                .child(tabs)
                .child(list)
                .children(more)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .text_color(p.soft)
                        .child(div().flex_1().min_w_0().child("Before slf learns anything, it keeps only what you wrote, never what others wrote to you."))
                        .child(parts::ghost("forget-source", if has_sources { "Forget a whole source" } else { "Connect a source" }).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.go(Page::Settings, cx)))),
                ),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slf::voice::Learned as L;

    fn item(text: &str, group: Group) -> Item {
        Item { learned: L { id: "x".into(), kind: None, prompt: "p".into(), text: text.into(), language: Some("de".into()), contact: None }, group, title: String::new(), when: None, file: None }
    }

    #[test]
    fn rows_describe_where_they_came_from() {
        let i = item("Ich schicke dir die Unterlagen morgen", Group::Mail);
        assert_eq!(meta(&i), "Email you sent · German");
        assert!(folded_has(&i, "unterlagen"));
        assert!(!folded_has(&i, "invoice"));
    }
}
