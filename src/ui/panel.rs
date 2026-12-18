use std::path::PathBuf;

use gpui::AnimationExt as _;
use gpui::{
    AnyWindowHandle, App, AsyncApp, Bounds, ClickEvent, ClipboardItem, Context, Entity, Global, Window, WindowBounds, WindowKind, WindowOptions, div, point, prelude::*, px,
    size,
};

use slf::chat::{self, Action};

use super::model::{self, Gen, Model, State};
use super::text_input::{InputEvent, TextInput};
use super::{SANS, bar, parts, theme};

pub struct Shared {
    pub data: PathBuf,
    pub model: Model,
    pub panel: Option<AnyWindowHandle>,
    pub main: Option<AnyWindowHandle>,
    pub forced: Option<bool>,
}

impl Global for Shared {}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Write,
    Reply,
    Ask,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Mode::Write => "Write",
            Mode::Reply => "Reply",
            Mode::Ask => "Ask",
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Past {
    mode: Mode,
    text: String,
    versions: Vec<String>,
    when: u64,
}

const KEEP: usize = 20;

fn history_path(data: &std::path::Path) -> PathBuf {
    data.join("panel_history.json")
}

fn load_history(data: &std::path::Path) -> Vec<Past> {
    std::fs::read(history_path(data)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_history(data: &std::path::Path, list: &[Past]) {
    if let Ok(b) = serde_json::to_vec(list) {
        std::fs::write(history_path(data), b).ok();
    }
}

fn drop_matching(list: &mut Vec<Past>, keys: &std::collections::BTreeSet<String>) -> bool {
    let before = list.len();
    list.retain(|p| !keys.contains(&super::ask::asked_key(&p.text)));
    list.len() != before
}

pub fn forget_asked(keys: &std::collections::BTreeSet<String>, cx: &mut App) {
    if keys.is_empty() {
        return;
    }
    let data = cx.global::<Shared>().data.clone();
    let mut list = load_history(&data);
    if drop_matching(&mut list, keys) {
        save_history(&data, &list);
    }
    if let Some(h) = cx.global::<Shared>().panel.and_then(|h| h.downcast::<Panel>()) {
        h.update(cx, |p, _, cx| {
            if drop_matching(&mut p.history, keys) {
                cx.notify();
            }
        })
        .ok();
    }
}

fn remember(list: &mut Vec<Past>, past: Past) {
    list.retain(|p| !(p.mode == past.mode && p.text.trim() == past.text.trim()));
    list.insert(0, past);
    list.truncate(KEEP);
}

pub struct Panel {
    mode: Mode,
    manual_mode: bool,
    input: Entity<TextInput>,
    versions: [String; 3],
    busy: bool,
    shown: usize,
    error: Option<String>,
    note: Option<String>,
    from_selection: bool,
    seen_active: bool,
    found: Vec<super::ask::Found>,
    history: Vec<Past>,
    clearing: bool,
    empty: bool,
    scroll: gpui::ScrollHandle,
    run_id: u64,
    answered: Option<String>,
    recorder: Option<slf::speech::MicRecorder>,
    dictation: Option<slf::memos::Dictation>,
    transcribing: bool,
    voice_base: String,
    heard: bool,
    last_loud: Option<std::time::Instant>,
    peak: f32,
    speaker: slf::speech::Speaker,
    speaking: bool,
    sized: f32,
}

const WIDE: f32 = 420.;

fn looks_like_question(text: &str) -> bool {
    let t = text.trim().to_ascii_lowercase();
    if t.ends_with('?') {
        return true;
    }
    const STARTS: [&str; 14] = [
        "what ", "when ", "where ", "who ", "how ", "why ", "which ", "find ", "show ", "check ", "list ", "do i ", "is my ", "did i ",
    ];
    STARTS.iter().any(|p| t.starts_with(p))
}

impl Panel {
    fn new(selection: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Panel {
        let input = cx.new(|cx| TextInput::new("Type it, or press the orb and say it", 4000, cx));
        let from_selection = selection.is_some();
        if let Some(s) = &selection {
            input.update(cx, |i, cx| i.set_text(s, cx));
        }
        cx.subscribe(&input, |panel: &mut Panel, _, ev: &InputEvent, cx| match ev {
            InputEvent::Submit => panel.run(cx),
            InputEvent::Changed(t) => {
                panel.empty = t.trim().is_empty();
                cx.notify();
            }
            _ => {}
        })
        .detach();
        cx.observe_window_activation(window, |panel: &mut Panel, window, _| {
            if window.is_window_active() {
                panel.seen_active = true;
            } else if panel.seen_active {
                window.remove_window();
            }
        })
        .detach();
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        input.read(cx).focus(window);
        let preset = std::env::var("SLF_PANEL_ASK").ok().filter(|_| super::offscreen());
        if let Some(q) = preset.clone() {
            input.update(cx, |i, cx| i.set_text(&q, cx));
            let data = cx.global::<Shared>().data.clone();
            cx.spawn(async move |this, cx| {
                let (_, found) = cx.background_executor().spawn(async move { super::ask::lookup(&data, &q) }).await;
                this.update(cx, |p: &mut Panel, cx| {
                    p.found = found;
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        let history = load_history(&cx.global::<Shared>().data);
        let empty = selection.as_deref().is_none_or(|s| s.trim().is_empty()) && preset.is_none();
        Panel {
            mode: if preset.is_some() { Mode::Ask } else { Mode::Write },
            manual_mode: preset.is_some(),
            input,
            versions: Default::default(),
            busy: false,
            shown: 0,
            error: None,
            note: None,
            from_selection,
            seen_active: false,
            found: Vec::new(),
            history,
            clearing: false,
            empty,
            scroll: gpui::ScrollHandle::new(),
            run_id: 0,
            answered: None,
            recorder: None,
            dictation: None,
            transcribing: false,
            voice_base: String::new(),
            heard: false,
            last_loud: None,
            peak: 0.0,
            speaker: slf::speech::Speaker::default(),
            speaking: false,
            sized: 0.0,
        }
    }

    fn toggle_mic(&mut self, cx: &mut Context<Self>) {
        if self.transcribing || self.busy {
            return;
        }
        if let Some(rec) = self.recorder.take() {
            let Some(dictation) = self.dictation.take() else {
                cx.notify();
                return;
            };
            self.transcribing = true;
            cx.notify();
            let (tx, rx) = smol::channel::bounded::<String>(1);
            std::thread::spawn(move || {
                let text = dictation.finish();
                drop(rec);
                tx.try_send(text).ok();
            });
            cx.spawn(async move |this, cx| {
                let text = rx.recv().await.unwrap_or_default();
                this.update(cx, |p: &mut Panel, cx| {
                    p.transcribing = false;
                    if text.trim().is_empty() {
                        if p.note.is_none() {
                            p.note = Some("Didn't catch any words. Press the orb and try again.".into());
                        }
                    } else {
                        let all = slf::memos::join_heard(&p.voice_base, &text);
                        p.input.update(cx, |i, cx| i.set_text(&all, cx));
                        p.empty = false;
                        p.run(cx);
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
            return;
        }
        self.speaker.stop();
        self.speaking = false;
        let data = cx.global::<Shared>().data.clone();
        let wav = std::env::temp_dir().join(format!("slf-panel-mic-{}.wav", std::process::id()));
        let started = match std::env::var("SLF_PANEL_SPEAK_FILE") {
            Ok(file) if super::offscreen() => slf::speech::MicRecorder::play(std::path::Path::new(&file), wav),
            _ => slf::speech::MicRecorder::start(wav),
        };
        let rec = match started {
            Ok(rec) => rec,
            Err(e) => {
                self.note = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        let (ptx, prx) = smol::channel::unbounded::<slf::memos::Heard>();
        self.dictation = Some(slf::memos::dictate(&data, rec.tap(), move |h| {
            ptx.try_send(h).ok();
        }));
        self.recorder = Some(rec);
        self.note = None;
        self.error = None;
        self.heard = false;
        self.last_loud = None;
        self.peak = 0.0;
        self.voice_base = self.input.read(cx).text().trim().to_string();
        cx.notify();
        cx.spawn(async move |this, cx| {
            while let Ok(heard) = prx.recv().await {
                this.update(cx, |p: &mut Panel, cx| {
                    match heard {
                        slf::memos::Heard::Words(text) => {
                            if p.recorder.is_some() && !text.trim().is_empty() {
                                let all = slf::memos::join_heard(&p.voice_base, &text);
                                p.input.update(cx, |i, cx| i.set_text(&all, cx));
                                p.empty = false;
                                p.heard = true;
                            }
                        }
                        slf::memos::Heard::Failed(why) => {
                            p.recorder = None;
                            p.dictation = None;
                            p.transcribing = false;
                            p.note = Some(why);
                        }
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(60)).await;
                let recording = this
                    .update(cx, |p: &mut Panel, cx| {
                        if let Some(level) = p.recorder.as_ref().and_then(|r| r.levels().last().copied()) {
                            p.peak = p.peak.max(level);
                            if level > (p.peak * 0.2).max(0.01) {
                                p.last_loud = Some(std::time::Instant::now());
                            }
                        }
                        let quiet = p.last_loud.is_some_and(|t| t.elapsed() > std::time::Duration::from_millis(2500));
                        let long = p.recorder.as_ref().is_some_and(|r| r.seconds() >= 60);
                        if long || p.recorder.as_ref().is_some_and(|r| r.ended()) || (quiet && p.heard) {
                            p.toggle_mic(cx);
                        }
                        let recording = p.recorder.is_some();
                        if recording {
                            cx.notify();
                        }
                        recording
                    })
                    .unwrap_or(false);
                if !recording {
                    break;
                }
            }
        })
        .detach();
    }

    fn toggle_listen(&mut self, text: String, cx: &mut Context<Self>) {
        if self.speaking {
            self.speaker.stop();
            self.speaking = false;
            cx.notify();
            return;
        }
        self.speaking = true;
        cx.notify();
        let (tx, rx) = smol::channel::bounded::<()>(1);
        if let Err(e) = self.speaker.speak(&slf::speech::clean_for_speech(&text), move || {
            tx.try_send(()).ok();
        }) {
            self.speaking = false;
            self.note = Some(e.to_string());
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            let _ = rx.recv().await;
            this.update(cx, |p: &mut Panel, cx| {
                p.speaking = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_string();
        if text.is_empty() || self.busy {
            return;
        }
        let (data, m) = {
            let s = cx.global::<Shared>();
            (s.data.clone(), s.model.clone())
        };
        if !self.manual_mode {
            if !self.from_selection && looks_like_question(&text) {
                self.mode = Mode::Ask;
            } else if self.from_selection && text.trim_end().ends_with('?') {
                self.mode = Mode::Reply;
            }
        }
        let prefs = super::prefs::Prefs::load(&data);
        m.ensure(data.clone(), prefs.base);
        self.versions = Default::default();
        self.busy = true;
        self.error = None;
        self.note = None;
        self.shown = 0;
        self.found.clear();
        self.run_id += 1;
        let id = self.run_id;
        self.answered = Some(text.clone());
        let mode = self.mode;
        let from_selection = self.from_selection;
        let asked = text.clone();
        let data_for_history = data.clone();
        cx.spawn(async move |this, cx| {
            let turns = match mode {
                Mode::Write => chat::request_in(if from_selection { Action::Rewrite } else { Action::WriteLikeMe }, &text, None, None, prefs.language.as_deref()),
                Mode::Reply => chat::request_in(Action::ReplyAsMe, &text, None, None, prefs.language.as_deref()),
                Mode::Ask => {
                    let q = text.clone();
                    model::Model::asking(true);
                    let (context, found) = cx.background_executor().spawn(async move { super::ask::lookup(&data, &q) }).await;
                    this.update(cx, |p, cx| {
                        if p.run_id == id {
                            p.found = found;
                            cx.notify();
                        }
                    })
                    .ok();
                    if context.is_none() {
                        model::Model::asking(false);
                    }
                    match context {
                        Some(c) => chat::request_in(Action::Ask, &text, None, Some(&c), prefs.language.as_deref()),
                        None => {
                            this.update(cx, |p, cx| {
                                if p.run_id == id {
                                    p.busy = false;
                                    p.versions[0] = slf::search::NOT_FOUND.into();
                                    cx.notify();
                                }
                            })
                            .ok();
                            return;
                        }
                    }
                }
            };
            let versions = if mode == Mode::Ask { vec![0] } else { vec![0, 1, 2] };
            let last = *versions.last().unwrap_or(&0);
            let rx = model::generate(&m, turns, versions, 400);
            while let Ok(g) = rx.recv().await {
                let done = matches!(g, Gen::Done(v, _) if v == last);
                this.update(cx, |p, cx| {
                    if p.run_id != id {
                        return;
                    }
                    match g {
                        Gen::Piece(v, s) | Gen::Done(v, Ok(s)) => p.versions[v] = s,
                        Gen::Done(_, Err(e)) => p.error = Some(e),
                    }
                    if done {
                        p.busy = false;
                        p.keep(mode, &asked, &data_for_history);
                    }
                    cx.notify();
                })
                .ok();
                if done {
                    break;
                }
            }
            if mode == Mode::Ask {
                model::Model::asking(false);
            }
        })
        .detach();
        cx.notify();
    }

    fn keep(&mut self, mode: Mode, text: &str, data: &std::path::Path) {
        let versions: Vec<String> = self.versions.iter().map(|v| if mode == Mode::Ask { super::ask::clean_answer(v) } else { v.trim().to_string() }).filter(|v| !v.is_empty()).collect();
        if versions.is_empty() || self.error.is_some() {
            return;
        }
        remember(&mut self.history, Past { mode, text: text.to_string(), versions, when: slf::train::now() });
        save_history(data, &self.history);
    }

    fn start_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_id += 1;
        self.busy = false;
        self.versions = Default::default();
        self.shown = 0;
        self.found.clear();
        self.error = None;
        self.note = None;
        self.answered = None;
        self.from_selection = false;
        self.manual_mode = false;
        self.clearing = false;
        self.input.update(cx, |i, cx| i.set_text("", cx));
        self.empty = true;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.input.read(cx).focus(window);
        cx.notify();
    }

    fn reopen(&mut self, n: usize, cx: &mut Context<Self>) {
        let Some(past) = self.history.get(n).cloned() else { return };
        self.run_id += 1;
        self.answered = Some(past.text.clone());
        self.mode = past.mode;
        self.manual_mode = true;
        self.from_selection = false;
        self.busy = false;
        self.error = None;
        self.note = None;
        self.found.clear();
        self.shown = 0;
        self.versions = Default::default();
        for (slot, v) in self.versions.iter_mut().zip(past.versions) {
            *slot = v;
        }
        self.input.update(cx, |i, cx| i.set_text(&past.text, cx));
        self.empty = false;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.versions[self.shown].clone();
        if text.is_empty() {
            return;
        }
        window.remove_window();
        cx.hide();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
            if !bar::replace_selection(&text) {
                cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text))).ok();
            }
        })
        .detach();
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let forced = cx.global::<Shared>().forced;
        let p = theme::set(theme::is_dark(forced, window.appearance()));
        let pill = if p.dark { p.card } else { p.hover };
        self.input.update(cx, |i, _| i.styled(px(14.), p.text, p.faint, p.accent, p.tint_strong));
        let state = cx.global::<Shared>().model.get();
        let mode = self.mode;
        let tab = |id: &'static str, label: &'static str, m: Mode, cx: &mut Context<Self>| {
            div()
                .id(id)
                .pb(px(3.))
                .border_b_2()
                .border_color(if mode == m { p.accent } else { gpui::transparent_black() })
                .text_color(if mode == m { p.text } else { p.soft })
                .cursor_pointer()
                .hover(move |s| s.text_color(p.text))
                .child(label)
                .on_click(cx.listener(move |p: &mut Panel, _: &ClickEvent, _, cx| {
                p.mode = m;
                p.manual_mode = true;
                p.versions = Default::default();
                p.run_id += 1;
                p.busy = false;
                p.answered = None;
                p.found.clear();
                cx.notify();
            }))
        };
        let shown = if mode == Mode::Ask { super::ask::clean_answer(&self.versions[self.shown]) } else { self.versions[self.shown].clone() };
        let more = self.versions.iter().filter(|v| !v.is_empty()).count();
        let result_label = match mode {
            Mode::Write => "The way you write",
            Mode::Reply => "Your reply, the way you write",
            Mode::Ask => "From your files",
        };
        let field_hint = match mode {
            Mode::Write => if self.from_selection { "Your selected text. Press Return and I write it your way." } else { "What should it say? Press Return and I write it your way." },
            Mode::Reply => "Paste what they wrote, then press Return.",
            Mode::Ask => "Ask about your files, then press Return.",
        };
        let recording = self.recorder.is_some();
        let loud = self.recorder.as_ref().and_then(|r| r.levels().last().copied()).map(|l| (l * 9.0).sqrt().min(1.0)).unwrap_or(0.0);
        let wave_el = self.recorder.as_ref().map(|rec| {
            const BARS: usize = 22;
            let levels = rec.levels();
            let from = levels.len().saturating_sub(BARS);
            let mut wave = div().flex().items_center().gap(px(2.)).h(px(26.));
            for i in 0..BARS {
                let level = levels.get(from + i).copied().unwrap_or(0.0);
                let tall = 3.0 + (level * 9.0).sqrt().min(1.0) * 22.0;
                wave = wave.child(div().flex_none().w(px(2.)).h(px(tall)).rounded(px(1.)).bg(p.accent));
            }
            let secs = rec.seconds();
            div().flex_none().flex().items_center().gap(px(8.)).child(wave).child(div().text_size(px(11.)).text_color(p.soft).child(format!("{}:{:02}", secs / 60, secs % 60)))
        });
        let orb_light = gpui::Hsla { l: (p.accent.l + 0.2).min(0.9), ..p.accent };
        let orb_deep = gpui::Hsla { l: p.accent.l * 0.5, ..p.accent };
        let busy_orb = self.transcribing || self.busy;
        let orb = div()
            .id("panel-mic")
            .flex_none()
            .size(px(30.))
            .rounded(px(15.))
            .cursor_pointer()
            .when(busy_orb, |d| d.opacity(0.5))
            .on_click(cx.listener(|p: &mut Panel, _: &ClickEvent, _, cx| p.toggle_mic(cx)))
            .with_animation("panel-orb-breath", gpui::Animation::new(std::time::Duration::from_millis(if busy_orb { 900 } else { 2800 })).repeat().with_easing(gpui::pulsating_between(0.0, 1.0)), move |d, t| {
                let glow = if recording { 0.5 + 0.5 * loud.max(t * 0.4) } else { t };
                let light = gpui::Hsla { l: (orb_light.l + 0.06 * glow).min(0.92), ..orb_light };
                d.bg(gpui::linear_gradient(145. + 40. * t, gpui::linear_color_stop(light, 0.), gpui::linear_color_stop(orb_deep, 1.))).shadow(vec![gpui::BoxShadow {
                    color: p.accent.opacity(0.28 + 0.5 * glow),
                    offset: gpui::point(px(0.), px(0.)),
                    blur_radius: px(7. + if recording { 22. } else { 11. } * glow),
                    spread_radius: px(if recording { 1. + 5. * glow } else { 1.5 * glow }),
                }])
            });
        let tall = !self.versions[self.shown].is_empty() || self.busy || (mode == Mode::Ask && !self.found.is_empty());
        let want = if tall { 560. } else if recording || self.transcribing { 232. } else if self.history.is_empty() || self.busy { 204. } else { 204. + 35. * self.history.len().min(3) as f32 + 46. };
        if (self.sized - want).abs() > 0.5 {
            self.sized = want;
            window.resize(size(px(WIDE), px(want)));
        }
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(18.))
            .py(px(14.))
            .child(div().min_h(px(48.)).bg(pill).rounded(px(24.)).pl(px(18.)).pr(px(9.)).py(px(9.)).flex().items_center().gap(px(10.)).child(div().flex_1().min_w_0().child(self.input.clone())).children(wave_el).child(orb))
            .child(div().text_size(px(11.)).text_color(p.faint).child(if recording { "Listening. I run it when you stop talking." } else if self.transcribing { "Writing down what you said…" } else if self.busy { if mode == Mode::Ask { "Searching your files…" } else { "Writing…" } } else { field_hint }));
        if !shown.is_empty() || self.busy {
            let card = div().text_size(px(14.)).line_height(px(21.));
            let card = if shown.is_empty() {
                card.text_color(p.soft).child(if mode == Mode::Ask { "Reading them now…" } else { "Writing…" })
            } else if mode == Mode::Ask {
                card.child(super::ask::render_answer(&shown))
            } else {
                card.children(shown.split('\n').map(|l| div().min_h(px(8.)).child(l.to_string())))
            };
            body = body.child(div().flex().flex_col().gap(px(8.)).pt(px(4.)).child(parts::small(result_label)).child(card));
        }
        if mode == Mode::Ask && !self.found.is_empty() {
            let mut list = div().flex().flex_col().gap(px(12.));
            for (n, f) in self.found.iter().take(3).enumerate() {
                let file = f.file.clone();
                let detail = f.lines.iter().take(if n == 0 && shown.is_empty() { 3 } else { 0 }).cloned().collect::<Vec<_>>();
                let mut row = div().id(("found", n)).flex().flex_col().gap(px(6.)).cursor_pointer().child(div().flex().items_center().gap(px(8.)).child(div().flex_1().min_w_0().font_weight(gpui::FontWeight::MEDIUM).text_color(p.accent).child(slf::writing::clip(&f.title, 48))).child(parts::faint("Show in Finder")));
                if !f.what.is_empty() && detail.is_empty() {
                    row = row.child(div().text_size(px(13.)).text_color(p.soft).line_height(px(20.)).child(slf::writing::clip(&f.what, 110)));
                }
                for line in detail {
                    row = row.child(div().text_size(px(14.)).line_height(px(21.)).child(slf::writing::clip(&line, 120)));
                }
                list = list.child(row.on_click(move |_: &ClickEvent, _, _| {
                    std::process::Command::new("open").arg("-R").arg(&file).spawn().ok();
                }));
            }
            body = body.child(div().flex().flex_col().gap(px(10.)).pt(px(4.)).child(parts::small(if shown.is_empty() { "Found right away" } else { "The files behind it" })).child(list));
        }
        if let Some(e) = &self.error {
            body = body.child(parts::small(e.clone()));
        }
        if let Some(n) = &self.note {
            body = body.child(parts::small(n.clone()));
        }
        let typed = self.input.read(cx).text().trim().to_string();
        let edited = self.answered.as_deref().map(str::trim) != Some(typed.as_str());
        let ready = !shown.is_empty() && !self.busy && !edited;
        let replace = ready && mode != Mode::Ask && bar::can_replace();
        let mut actions = div().flex().gap(px(8.)).items_center();
        if ready {
            if replace {
                actions = actions.child(parts::small_button(parts::primary("replace", "Replace selection")).on_click(cx.listener(|p: &mut Panel, _: &ClickEvent, window, cx| p.replace(window, cx))));
            }
            let text = shown.clone();
            let copy = if replace { parts::ghost("panel-copy", "Copy") } else { parts::primary("panel-copy", "Copy") };
            actions = actions.child(parts::small_button(copy).on_click(cx.listener(move |p: &mut Panel, _: &ClickEvent, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                p.note = Some("Copied".into());
                cx.notify();
            })));
            let said = shown.clone();
            let speaking = self.speaking;
            actions = actions.child(
                div()
                    .id("panel-listen")
                    .size(px(30.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.hover))
                    .child(parts::icon(if speaking { "stop" } else { "listen" }, 15., if speaking { p.accent } else { p.soft }))
                    .on_click(cx.listener(move |p: &mut Panel, _: &ClickEvent, _, cx| p.toggle_listen(said.clone(), cx))),
            );
            actions = actions.child(div().flex_1());
            if more > 1 {
                actions = actions.child(parts::quiet("panel-more", format!("{} more versions", more - 1)).text_size(px(13.)).on_click(cx.listener(move |p: &mut Panel, _: &ClickEvent, _, cx| {
                    p.shown = (p.shown + 1) % more;
                    cx.notify();
                })));
            }
        }
        if ready {
            body = body.child(actions);
        }
        let has_something = !self.empty || !shown.is_empty() || self.busy || !self.found.is_empty();
        if !self.busy && !self.history.is_empty() {
            let head = if self.clearing {
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(div().flex_1().child(parts::small("Clear what you asked here?")))
                    .child(parts::quiet("panel-clear-yes", "Clear").text_size(px(12.)).on_click(cx.listener(|p: &mut Panel, _: &ClickEvent, _, cx| {
                        let keys: std::collections::BTreeSet<String> = p.history.iter().map(|e| super::ask::asked_key(&e.text)).filter(|k| !k.is_empty()).collect();
                        p.history.clear();
                        p.clearing = false;
                        let data = cx.global::<Shared>().data.clone();
                        save_history(&data, &[]);
                        match cx.global::<Shared>().main.and_then(|h| h.downcast::<super::Slf>()) {
                            Some(main) if main.update(cx, |app, _, cx| app.forget_asked(&keys, cx)).is_ok() => {}
                            _ => super::ask::forget_in_chats(&data, &keys),
                        }
                        cx.notify();
                    })))
                    .child(parts::quiet("panel-clear-no", "Cancel").text_size(px(12.)).on_click(cx.listener(|p: &mut Panel, _: &ClickEvent, _, cx| {
                        p.clearing = false;
                        cx.notify();
                    })))
            } else {
                div().flex().items_center().child(div().flex_1().child(parts::small("Recent"))).child(parts::quiet("panel-clear", "Clear").text_size(px(12.)).on_click(cx.listener(|p: &mut Panel, _: &ClickEvent, _, cx| {
                    p.clearing = true;
                    cx.notify();
                })))
            };
            let mut list = div().flex().flex_col();
            let open_now = (!shown.is_empty() && !edited).then(|| (mode, typed.clone()));
            for (n, past) in self.history.iter().enumerate() {
                let current = open_now.as_ref().is_some_and(|(m, t)| *m == past.mode && t == past.text.trim());
                let first_line = past.text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
                list = list.child(
                    div()
                        .id(("past", n))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .py(px(7.))
                        .cursor_pointer()
                        .text_color(if current { p.text } else { p.soft })
                        .hover(|s| s.text_color(p.text))
                        .child(div().w(px(40.)).flex_none().text_size(px(12.)).text_color(p.faint).child(past.mode.label()))
                        .child(div().flex_1().min_w_0().truncate().child(first_line.to_string()))
                        .child(div().flex_none().text_size(px(12.)).text_color(p.faint).child(super::home::ago(past.when)))
                        .on_click(cx.listener(move |p: &mut Panel, _: &ClickEvent, _, cx| p.reopen(n, cx))),
                );
            }
            body = body.child(div().flex().flex_col().gap(px(6.)).pt(px(6.)).child(head).child(list));
        }
        let (dot, status) = match state {
            State::Ready(_, true) => (p.good, "Ready. Writes in your voice, privately on this Mac.".to_string()),
            State::Ready(_, false) => (p.good, "Ready. Runs privately on this Mac.".to_string()),
            State::Starting => (p.accent, "Starting model on this Mac".to_string()),
            State::Failed(e) => (p.bad, e),
            State::Off => (p.faint, "Runs privately on this Mac".to_string()),
        };
        div()
            .size_full()
            .bg(p.back)
            .rounded(px(14.))
            .overflow_hidden()
            .font_family(SANS)
            .text_size(px(13.))
            .line_height(gpui::relative(1.45))
            .text_color(p.text)
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|p: &mut Panel, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.modifiers.platform && ev.keystroke.key == "n" {
                    p.start_new(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(18.))
                    .pt(px(16.))
                    .pb(px(4.))
                    .child(div().flex_1().child(gpui::svg().path("slf/logo.svg").w(px(26.)).h(px(20.)).flex_none().text_color(p.mark)))
                    .when(has_something, |d| {
                        d.child(
                            div()
                                .id("panel-new")
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .h(px(28.))
                                .px(px(10.))
                                .rounded(px(8.))
                                .cursor_pointer()
                                .text_size(px(13.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(p.accent)
                                .hover(move |s| s.bg(p.tint))
                                .child(parts::icon("plus", 11., p.accent))
                                .child("New")
                                .on_click(cx.listener(|p: &mut Panel, _: &ClickEvent, window, cx| p.start_new(window, cx))),
                        )
                    })
                    .child(div().flex().items_center().gap(px(4.)).children(["⌃", "⌥", "Space"].into_iter().map(|k| div().h(px(20.)).min_w(px(20.)).px(px(6.)).rounded(px(5.)).bg(pill).flex().items_center().justify_center().text_size(px(11.)).text_color(p.soft).child(k)))),
            )
            .child(div().flex().gap(px(18.)).px(px(18.)).pt(px(10.)).text_size(px(13.)).child(tab("p-write", "Write it like me", Mode::Write, cx)).child(tab("p-reply", "Reply as me", Mode::Reply, cx)).child(tab("p-ask", "Ask my files", Mode::Ask, cx)))
            .child(div().id("panel-body").flex_1().min_h_0().min_w_0().overflow_y_scroll().track_scroll(&self.scroll).child(body))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(18.))
                    .pt(px(6.))
                    .pb(px(14.))
                    .text_size(px(11.))
                    .text_color(p.faint)
                    .child(parts::dot(dot, 7.))
                    .child(div().flex_1().truncate().child(status))
                    .child(div().id("open-slf").cursor_pointer().hover(|s| s.text_color(p.text)).child("Open slf").on_click(cx.listener(|_, _: &ClickEvent, window, cx| {
                        window.remove_window();
                        show_main(cx);
                    }))),
            )
    }
}

pub fn show_main(cx: &mut App) {
    let main = cx.global::<Shared>().main;
    cx.activate(true);
    if let Some(h) = main {
        h.update(cx, |_, window, _| window.activate_window()).ok();
    }
}

pub fn toggle(selection: bool, cx: &mut App) {
    if let Some(h) = cx.global_mut::<Shared>().panel.take()
        && h.update(cx, |_, window, _| window.remove_window()).is_ok()
    {
        return;
    }
    let data = cx.global::<Shared>().data.clone();
    let wants = selection && super::prefs::Prefs::load(&data).use_selection;
    let picked = if wants { bar::grab_selection() } else { None };
    let Some(display) = cx.primary_display() else { return };
    let area = display.bounds();
    let w = px(WIDE);
    let h = px(204.);
    let mut origin = point(area.origin.x + area.size.width - w - px(24.), area.origin.y + px(36.));
    if super::offscreen() {
        origin = point(px(-4000.), px(0.));
    }
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, size(w, h)))),
            titlebar: None,
            kind: WindowKind::PopUp,
            focus: !super::quiet(),
            show: true,
            is_movable: false,
            ..Default::default()
        },
        |window, cx| cx.new(|cx| Panel::new(picked, window, cx)),
    );
    if !super::quiet() {
        cx.activate(true);
    }
    if let Ok(handle) = opened {
        cx.global_mut::<Shared>().panel = Some(handle.into());
    }
}

pub fn listen(cx: &mut App) {
    if let Some(clicks) = bar::start() {
        cx.spawn(async move |cx: &mut AsyncApp| {
            while clicks.recv().await.is_ok() {
                cx.update(|cx| toggle(false, cx)).ok();
            }
        })
        .detach();
    }
    if let Some(keys) = slf::hotkey::register(slf::hotkey::SPACE, slf::hotkey::CONTROL | slf::hotkey::OPTION) {
        cx.spawn(async move |cx: &mut AsyncApp| {
            while keys.recv().await.is_ok() {
                cx.update(|cx| toggle(true, cx)).ok();
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn past(mode: Mode, text: &str, when: u64) -> Past {
        Past { mode, text: text.into(), versions: vec!["answer".into()], when }
    }

    #[test]
    fn history_keeps_the_newest_once_and_stays_short() {
        let mut list = Vec::new();
        remember(&mut list, past(Mode::Ask, "When is the dentist?", 1));
        remember(&mut list, past(Mode::Write, "Thanks for lunch", 2));
        remember(&mut list, past(Mode::Ask, "When is the dentist? ", 3));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].when, 3);
        assert_eq!(list[0].mode, Mode::Ask);
        remember(&mut list, past(Mode::Write, "When is the dentist?", 4));
        assert_eq!(list.len(), 3, "the same words in another mode are a different entry");
        for i in 0..40 {
            remember(&mut list, past(Mode::Ask, &format!("q{i}"), 10 + i));
        }
        assert_eq!(list.len(), KEEP);
        assert_eq!(list[0].text, "q39");
    }

    #[test]
    fn forgetting_matches_the_words_not_the_punctuation() {
        let mut list = vec![past(Mode::Ask, "When is the Dentist?", 1), past(Mode::Write, "Thanks for lunch", 2)];
        let keys = [super::super::ask::asked_key("when is the dentist")].into_iter().collect();
        assert!(drop_matching(&mut list, &keys));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].text, "Thanks for lunch");
        assert!(!drop_matching(&mut list, &keys));
    }

    #[test]
    fn history_survives_closing_the_pop_up() {
        let dir = std::env::temp_dir().join(format!("slf-panel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list = vec![past(Mode::Reply, "Can you make Friday?", 5)];
        save_history(&dir, &list);
        assert_eq!(load_history(&dir), list);
        std::fs::remove_dir_all(&dir).ok();
    }
}
