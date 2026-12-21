use gpui::{AnyElement, ClickEvent, Context, FontWeight, Window, div, prelude::*, px};


use super::parts;
use super::reading::Spot;
use super::theme::p;
use super::{Slf, page_frame};

fn section(title: &str, note: &str, body: impl IntoElement) -> gpui::Div {
    let p = p();
    div()
        .flex()
        .items_start()
        .gap(px(32.))
        .py(px(24.))
        .border_t_1()
        .border_color(p.row)
        .child(div().w(px(230.)).flex_none().flex().flex_col().gap(px(4.)).child(parts::heading(title.to_string())).child(parts::small(note.to_string())))
        .child(div().flex_1().min_w_0().child(body))
}

impl Slf {
    pub fn settings(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.waiting_disk.iter().any(|s| s.needs_disk()) {
            return self.permission(cx);
        }
        let p = p();
        let on: Vec<Spot> = Spot::ALL.into_iter().filter(|s| s.on(&self.snap.sources) || self.waiting_disk.contains(s) || self.reading.as_ref().is_some_and(|(r, _)| r == s) || self.queue.iter().any(|(q, _)| q == s)).collect();
        let mut off: Vec<Spot> = Spot::ALL.into_iter().filter(|s| (!on.contains(s) || *s == Spot::OtherMail) && s.available()).collect();
        if off.contains(&Spot::Mail) {
            off.retain(|s| *s != Spot::OtherMail);
        }
        let apple_mail_off = off.contains(&Spot::Mail);
        let mut list = parts::card().overflow_hidden();
        for (i, spot) in on.iter().enumerate() {
            list = list.child(self.source_row(*spot, i + 1 < on.len(), cx));
        }
        let mut sources = div().flex().flex_col().gap(px(12.));
        if !on.is_empty() {
            sources = sources.child(list);
        }
        if !off.is_empty() {
            let mut tiles = div().flex().flex_wrap().gap(px(8.));
            for spot in off {
                tiles = tiles.child(
                    div()
                        .id(("add-source", spot as usize))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pl(px(8.))
                        .pr(px(12.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(p.line)
                        .cursor_pointer()
                        .hover(move |s| s.border_color(p.soft))
                        .child(super::logos::view(spot.logo(), 18.))
                        .child(div().text_size(px(13.)).child(spot.name()))
                        .child(parts::icon("plus", 12., p.soft))
                        .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                            if matches!(spot, Spot::Mail | Spot::OtherMail) {
                                app.mail_choosing = !app.mail_choosing;
                                cx.notify();
                            } else {
                                app.toggle(spot, cx);
                            }
                        })),
                );
            }
            sources = sources.child(div().flex().flex_col().gap(px(8.)).child(parts::small(if on.is_empty() { "Add a source" } else { "Add more sources" })).child(tiles));
        }
        if self.mail_choosing {
            use super::logos::{self, Logo};
            let bird = slf::mail::thunderbird().filter(|t| !self.snap.sources.iter().any(|s| std::path::Path::new(&s.path) == t.as_path()));
            let mut apps = div().flex().flex_wrap().gap(px(8.));
            if apple_mail_off {
                apps = apps.child(logos::chip("mail-apple", logos::MAIL, "Apple Mail".to_string(), false).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                    app.mail_choosing = false;
                    app.toggle(Spot::Mail, cx);
                })));
            }
            if let Some(dir) = bird {
                let logo = if std::path::Path::new(logos::THUNDERBIRD_APP).exists() { Logo::App(logos::THUNDERBIRD_APP) } else { Logo::Folder };
                apps = apps.child(logos::chip("mail-thunderbird", logo, "Thunderbird".to_string(), false).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                    app.mail_choosing = false;
                    app.queue_read(Spot::OtherMail, slf::sources::Pick::MailFile(dir.clone()), cx);
                })));
            }
            let spark_on = self.snap.sources.iter().any(|s| s.path == slf::mail::SPARK);
            if !spark_on && (slf::mail::spark_app().is_some() || slf::mail::spark_tool().is_some()) {
                apps = apps.child(logos::chip("mail-spark", logos::spark(), "Spark".to_string(), false).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                    app.mail_choosing = false;
                    app.queue_read(Spot::OtherMail, slf::sources::Pick::Spark, cx);
                })));
            }
            apps = apps.child(logos::chip("mail-file", Logo::Folder, "A mailbox file".to_string(), false).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                app.mail_choosing = false;
                app.turn_on(Spot::OtherMail, cx);
            })));
            sources = sources.child(
                parts::card()
                    .p(px(14.))
                    .gap(px(10.))
                    .border_color(p.accent)
                    .child(div().child("Which mail app do you use?"))
                    .child(apps)
                    .child(parts::note("slf reads the emails you sent, from the mail kept on this Mac. If your mail lives in a browser, download your mailbox from your mail service and choose that file (.mbox or .eml).")),
            );
        }
        let home = slf::writing::home().to_string_lossy().to_string();
        let whole_on = self.snap.sources.iter().any(|s| s.path == home);
        let whole_busy = self.reading.as_ref().is_some_and(|(_, line)| line.starts_with("Reading files")) || self.queue.iter().any(|(_, pick)| matches!(pick, slf::sources::Pick::Folder(f) if slf::writing::whole_mac(f)));
        sources = sources.child(
            parts::card().p(px(14.)).flex_row().items_center().gap(px(12.)).child(super::logos::view(super::logos::Logo::Folder, 26.)).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(div().font_weight(FontWeight::MEDIUM).child("Everything on this Mac"))
                    .child(parts::note(if whole_on { "slf reads your documents, PDFs, notes, spreadsheets and slides across your home folder, and keeps up as they change." } else { "One click reads your documents, PDFs, notes, spreadsheets and slides across your home folder. It skips apps, system files and photos, and nothing leaves this Mac." })),
            )
            .child(if whole_on {
                parts::faint("On").into_any_element()
            } else if whole_busy {
                parts::faint("Reading now").into_any_element()
            } else {
                parts::primary("whole-mac", "Read my whole Mac").on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.queue_read(Spot::Folders, slf::sources::Pick::Folder(slf::writing::home()), cx))).into_any_element()
            }),
        );
        sources = sources.children(self.reading_line()).child(parts::note("Turning a source off deletes everything slf took from it. Mail and Messages ask for Full Disk Access only when you add them."));
        let learn = self.prefs.learn_on_own;
        let row = |last: bool| div().flex().items_center().gap(px(12.)).px(px(14.)).py(px(12.)).when(!last, |d| d.border_b_1().border_color(p.row));
        let label = |name: &str, note: String| div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().font_weight(FontWeight::MEDIUM).child(name.to_string())).child(parts::note(note));
        let learning = parts::card()
            .overflow_hidden()
            .child(row(true).child(label("Keep learning on its own", "When you write more, slf learns it while your Mac is plugged in and you're away".into())).child(parts::toggle("learn-own", learn).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                app.prefs.learn_on_own = !app.prefs.learn_on_own;
                app.prefs.save(&app.data);
                cx.notify();
            }))));
        let selection = self.prefs.use_selection;
        let look_now = self.prefs.look.clone();
        let mut looks = div().flex().flex_wrap().gap(px(6.));
        for (i, (text, value)) in [("Same as this Mac", ""), ("Light", "light"), ("Dark", "dark")].into_iter().enumerate() {
            let on = look_now == value;
            looks = looks.child(parts::segment(("look", i), text.to_string(), on).border_1().border_color(if on { p.accent } else { p.line }).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.set_look(value, cx))));
        }
        let look_card = parts::card().overflow_hidden().child(row(false).child(label("Light or dark", "The main window and the pop-up use the same look.".into())).child(looks));
        let any_app = parts::card()
            .overflow_hidden()
            .child(row(false).child(label("Open slf anywhere", "Press this in any app to reply, ask or write".into())).child(div().flex().gap(px(4.)).child(parts::kbd("⌃")).child(parts::kbd("⌥")).child(parts::kbd("Space"))))
            .child(row(true).child(label("Work on what you select", "slf reads the text you select and can replace it. Needs Accessibility.".into())).child(parts::toggle("use-selection", selection).on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.toggle_selection(cx)))));
        let chosen = self.prefs.language.clone();
        let mut chips: Vec<gpui::Stateful<gpui::Div>> = Vec::new();
        let mut lang_chip = |n: usize, label: String, value: Option<String>| {
            let on = chosen == value;
            chips.push(parts::segment(("lang", n), label, on).border_1().border_color(if on { p.accent } else { p.line }).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                app.prefs.language = value.clone();
                app.prefs.save(&app.data);
                cx.notify();
            })));
        };
        lang_chip(0, "Same as the message".into(), None);
        let order = language_order(&self.snap.langs);
        let seen = self.snap.langs.iter().filter(|c| slf::apple::language_name(c).is_some()).count();
        let common = seen + usize::from(!self.snap.langs.iter().any(|c| c == "en"));
        let shown = if self.all_languages { order.len() } else { common.min(order.len()) };
        for (i, c) in order.iter().take(shown).enumerate() {
            if let Some(n) = slf::apple::language_name(c) {
                lang_chip(i + 1, n.to_string(), Some(c.clone()));
            }
        }
        if let Some(c) = chosen.as_deref().filter(|c| !order.iter().take(shown).any(|o| o == c)) {
            if let Some(n) = slf::apple::language_name(c) {
                lang_chip(999, n.to_string(), Some(c.to_string()));
            }
        }
        let more = parts::quiet("more-languages", if self.all_languages { "Fewer languages" } else { "More languages" }).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
            app.all_languages = !app.all_languages;
            cx.notify();
        }));
        let heard = self.snap.languages.clone().map(|l| format!("{l}.")).unwrap_or_else(|| "slf hasn't read enough yet.".into());
        let languages = parts::card()
            .px(px(14.))
            .py(px(12.))
            .gap(px(10.))
            .child(div().flex().flex_col().gap(px(2.)).child(div().font_weight(FontWeight::MEDIUM).child("Language")).child(parts::note(heard)))
            .child(div().flex().flex_wrap().items_center().gap(px(6.)).children(chips).child(more));
        let real = slf::setup::real_memory_gb().round() as u32;
        let cap = self.prefs.memory_cap_gb;
        let mut memory = div().flex().flex_wrap().gap(px(6.));
        let mut sizes = vec![(0u32, format!("All {real} GB"))];
        sizes.extend(slf::setup::memory_choices().into_iter().map(|g| (g, format!("{g} GB"))));
        for (i, (gb, text)) in sizes.into_iter().enumerate() {
            let on = cap == gb;
            memory = memory.child(parts::segment(("memory-cap", i), text, on).border_1().border_color(if on { p.accent } else { p.line }).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                app.set_limits(gb, app.prefs.work_level, cx);
            })));
        }
        let level = self.prefs.work_level;
        let mut work = div().flex().flex_wrap().gap(px(6.));
        for (i, text) in ["Full speed", "Half", "Light"].into_iter().enumerate() {
            let on = level as usize == i;
            work = work.child(parts::segment(("work-level", i), text.to_string(), on).border_1().border_color(if on { p.accent } else { p.line }).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                app.set_limits(app.prefs.memory_cap_gb, i as u8, cx);
            })));
        }
        let memory_note = if cap == 0 { format!("slf sizes its model to this Mac's {real} GB.") } else { format!("slf sizes its model as if this Mac had {cap} GB, and leaves the rest to your other apps.") };
        let work_note = match level {
            0 => "Reading and learning use as many processor cores as slf normally would.",
            1 => "Reading and learning use half the processor cores, so they take longer.",
            _ => "Reading and learning use one processor core at a time, so they take the longest.",
        };
        let limits = parts::card()
            .overflow_hidden()
            .child(row(false).child(label("Memory", memory_note)).child(memory))
            .child(row(true).child(label("Processor", work_note.into())).child(work));
        let advanced = parts::quiet("advanced", if self.advanced { "Hide training details" } else { "Training details" }).on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
            app.advanced = !app.advanced;
            cx.notify();
        }));
        let mut how_learns = div().flex().flex_col().gap(px(10.)).child(learning).child(self.models_card(true, cx));
        if self.advanced {
            how_learns = how_learns.child(self.advanced_card(cx));
        }
        how_learns = how_learns.child(div().flex().child(advanced));
        let how_writes = div().flex().flex_col().gap(px(10.)).child(self.models_card(false, cx)).child(languages);
        let total = self.snap.total();
        let lead = if total == 0 {
            "slf becomes your own AI by learning from what you wrote. Choose what it learns from. All learning happens on this Mac.".to_string()
        } else {
            format!("slf has read {} passages from your messages, mail and files. Choose what it reads and how it writes for you.", slf::writing::count(self.snap.read() as u64))
        };
        page_frame(
            div()
                .w_full()
                .max_w(px(1160.))
                .flex()
                .flex_col()
                .child(div().flex().flex_col().gap(px(6.)).pb(px(8.)).child(parts::hero("Settings")).child(parts::lead(lead)))
                .children(self.notice_line().map(|n| div().pt(px(8.)).child(n)))
                .child(section("What slf learns from", "Your messages, mail, notes and files. slf reads and learns from them on this Mac.", sources))
                .child(section("How slf learns", "Training runs on this Mac and never slows you down.", how_learns))
                .child(section("How slf writes", "Replies, answers and drafts in your voice.", how_writes))
                .child(section("How much of this Mac slf may use", "Set a ceiling, like you would for any heavy app.", limits))
                .child(section("How slf looks", "Light, dark, or whatever this Mac is set to.", look_card))
                .child(section("Use slf in any app", "Mail, Messages, Slack, anywhere you type.", any_app))
                .child(section("Privacy", "Nothing you write leaves this Mac unless you choose an outside service above. Then your questions and drafts go to it, with the passages slf found for them.", div().flex().flex_col().gap(px(4.)).child(parts::small(format!("slf keeps everything in {}", self.data.display()))).child(parts::note("Turn off a source above and slf deletes what it read from it, facts included. Your voice model keeps what it learned until the next training.")))),
        )
        .into_any_element()
    }

    pub fn set_look(&mut self, look: &str, cx: &mut Context<Self>) {
        self.prefs.look = look.to_string();
        self.prefs.save(&self.data);
        self.forced = super::theme::chosen(look);
        cx.global_mut::<super::panel::Shared>().forced = self.forced;
        cx.refresh_windows();
        cx.notify();
    }

    pub fn set_limits(&mut self, memory_gb: u32, work: u8, cx: &mut Context<Self>) {
        let resize = memory_gb != self.prefs.memory_cap_gb;
        self.prefs.memory_cap_gb = memory_gb;
        self.prefs.work_level = work;
        self.prefs.save(&self.data);
        slf::setup::set_limits(memory_gb, work);
        if resize && self.prefs.answer == super::prefs::Answer::Own && matches!(self.model.get(), super::model::State::Ready(..)) {
            self.model.switch();
            self.model.ensure(self.data.clone(), self.prefs.base.clone());
        }
        cx.notify();
    }

    fn advanced_card(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let p = p();
        let settings = slf::store::Settings::load(&self.data);
        let mut steps = div().flex().gap(px(6.));
        for (i, n) in slf::store::STEP_CHOICES.into_iter().enumerate() {
            steps = steps.child(parts::segment(("steps", i), n.to_string(), settings.train_steps == n).border_1().border_color(p.line).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                let mut s = slf::store::Settings::load(&app.data);
                s.train_steps = n;
                s.save(&app.data).ok();
                cx.notify();
            })));
        }
        let mut rates = div().flex().gap(px(6.));
        for (i, r) in slf::store::RATE_CHOICES.into_iter().enumerate() {
            rates = rates.child(parts::segment(("rate", i), slf::store::rate_label(r), (settings.learning_rate - r).abs() < 1e-12).border_1().border_color(p.line).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                let mut s = slf::store::Settings::load(&app.data);
                s.learning_rate = r;
                s.save(&app.data).ok();
                cx.notify();
            })));
        }
        parts::card()
            .px(px(14.))
            .py(px(12.))
            .gap(px(10.))
            .child(div().flex().flex_col().gap(px(6.)).child(div().font_weight(FontWeight::MEDIUM).child("Training steps")).child(steps))
            .child(div().flex().flex_col().gap(px(6.)).child(div().font_weight(FontWeight::MEDIUM).child("Learning rate")).child(rates))
            .child(parts::note(format!("Data folder: {}", self.data.display())))
    }

    fn source_row(&self, spot: Spot, divider: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let on = spot.on(&self.snap.sources);
        let busy = self.reading.as_ref().is_some_and(|(s, _)| *s == spot) || self.queue.iter().any(|(s, _)| *s == spot);
        let waiting = self.waiting_disk.contains(&spot);
        let note = if busy {
            "Reading now".to_string()
        } else if waiting {
            "Waiting for Full Disk Access".to_string()
        } else {
            spot.note(&self.snap.sources)
        };
        let add_folder = spot == Spot::Folders && on;
        let other: Vec<&slf::writing::Source> = if spot == Spot::OtherMail { self.snap.sources.iter().filter(|s| s.kind == slf::writing::Kind::Mail && !matches!(s.path.as_str(), "mail" | "")).collect() } else { Vec::new() };
        let reading_app = if spot == Spot::OtherMail && busy {
            let now = self.reading.as_ref().filter(|(s, _)| *s == spot).and(self.reading_pick.as_ref());
            now.or_else(|| self.queue.iter().find(|(s, _)| *s == spot).map(|(_, p)| p)).and_then(super::reading::mail_app)
        } else {
            None
        };
        let (title, logo) = match (reading_app, other.as_slice()) {
            (Some("Spark"), _) => ("Spark".to_string(), super::logos::spark()),
            (Some("Thunderbird"), _) if std::path::Path::new(super::logos::THUNDERBIRD_APP).exists() => ("Thunderbird".to_string(), super::logos::Logo::App(super::logos::THUNDERBIRD_APP)),
            (Some(app), _) => (app.to_string(), spot.logo()),
            (None, other) => match other {
            [one] if one.path == slf::mail::SPARK => ("Spark".to_string(), super::logos::spark()),
            [one] if one.name == "Thunderbird" && std::path::Path::new(super::logos::THUNDERBIRD_APP).exists() => ("Thunderbird".to_string(), super::logos::Logo::App(super::logos::THUNDERBIRD_APP)),
            [one] => (one.name.clone(), spot.logo()),
            _ => (spot.name().to_string(), spot.logo()),
            },
        };
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(14.))
            .py(px(11.))
            .when(divider, |d| d.border_b_1().border_color(p.row))
            .when(!spot.available(), |d| d.opacity(0.5))
            .child(super::logos::view(logo, 26.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(div().font_weight(FontWeight::MEDIUM).child(title))
                    .child(parts::note(note))
                    .when(add_folder, |d| {
                        d.child(
                            div()
                                .id("add-folder")
                                .text_size(px(12.))
                                .text_color(p.mark)
                                .cursor_pointer()
                                .hover(|s| s.underline())
                                .child("Add folder")
                                .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.turn_on(Spot::Folders, cx))),
                        )
                    }),
            )
            .when(spot.available(), |d| d.child(parts::toggle(("source", spot as usize), on || busy || waiting).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| app.toggle(spot, cx)))))
            .into_any_element()
    }

    fn permission(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = p();
        let mut rows = parts::card().overflow_hidden();
        for (i, spot) in [Spot::Mail, Spot::Messages].into_iter().enumerate() {
            rows = rows.child(self.source_row(spot, i == 0, cx));
        }
        let step = |n: &str, text: &str| {
            div().flex_1().border_1().border_color(p.line).rounded(px(9.)).px(px(14.)).py(px(12.)).flex().flex_col().gap(px(4.)).child(div().text_color(p.mark).font_weight(FontWeight::MEDIUM).child(n.to_string())).child(text.to_string())
        };
        let ask = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .px(px(24.))
            .py(px(22.))
            .rounded(px(12.))
            .border_1()
            .border_color(p.accent)
            .bg(p.card)
            .child(
                div()
                    .flex()
                    .gap(px(14.))
                    .items_start()
                    .child(parts::icon("lock", 22., p.mark))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(div().text_size(px(16.)).font_weight(FontWeight::MEDIUM).child("slf needs Full Disk Access to read what you sent"))
                            .child(parts::soft("macOS keeps Mail and Messages locked until you allow it. slf learns from what you sent. It also keeps the message you were answering, and the ones still waiting for a reply, so it can draft one. It is all kept on this Mac.")).when(self.needs_accessibility(), |d| d.child(parts::soft("Right after, slf opens Accessibility so it can use selected text. Turn slf on there too."))),
                    ),
            )
            .child(div().flex().gap(px(10.)).child(step("Step 1", "Click Open System Settings")).child(step("Step 2", "Turn on slf in the list")).child(step("Step 3", "If macOS says Quit & Reopen, either button works. slf picks up where you left off.")))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .items_center()
                    .child(parts::primary("open-disk", "Open System Settings").on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.open_disk_settings(cx))))
                    .child(parts::ghost("not-now", "Not now").on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                        app.waiting_disk.clear();
                        app.prefs.pending_access.clear();
                        app.prefs.save(&app.data);
                        cx.notify();
                    }))),
            );
        let status = self.reading_line().unwrap_or_else(|| div().flex().items_center().gap(px(10.)).text_color(p.soft).child(parts::dot(p.faint, 8.)).child("Waiting for you to turn on slf. It moves on by itself the moment you do."));
        page_frame(div().flex().flex_col().gap(px(18.)).child(parts::title("Your writing")).child(rows).child(ask).child(status)).into_any_element()
    }

    pub fn toggle_selection(&mut self, cx: &mut Context<Self>) {
        self.prefs.use_selection = !self.prefs.use_selection;
        self.prefs.save(&self.data);
        if self.prefs.use_selection && !super::bar::trusted() {
            cx.open_url(super::bar::ACCESSIBILITY_URL);
            self.watch_access(cx);
            self.notice = Some("Turn on slf under Accessibility in System Settings so it can read and replace selected text.".into());
        }
        cx.notify();
    }
}

pub fn language_order(seen: &[String]) -> Vec<String> {
    let mut out: Vec<String> = seen.iter().filter(|c| slf::apple::language_name(c).is_some()).cloned().collect();
    if !out.iter().any(|c| c == "en") {
        out.push("en".into());
    }
    let mut rest: Vec<(&str, &str)> = slf::apple::TARGET_LANGUAGES.iter().copied().filter(|(c, _)| !out.iter().any(|o| o == c)).collect();
    rest.sort_by_key(|(_, n)| *n);
    out.extend(rest.into_iter().map(|(c, _)| c.to_string()));
    out
}
