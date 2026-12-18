use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, Hsla, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, SharedString, Style,
    TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, actions, div, fill, point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

actions!(
    slf_input,
    [Backspace, Delete, DeleteWordLeft, DeleteToStart, Left, Right, WordLeft, WordRight, SelectLeft, SelectRight, SelectWordLeft, SelectWordRight, SelectAll, Home, End, SelectHome, SelectEnd, Paste, Cut, Copy, Undo, Redo, Submit]
);

const CONTEXT: &str = "SlfInput";
const BLINK_MS: u64 = 530;

pub fn bind_keys(cx: &mut App) {
    let c = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("alt-backspace", DeleteWordLeft, c),
        KeyBinding::new("cmd-backspace", DeleteToStart, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("alt-left", WordLeft, c),
        KeyBinding::new("alt-right", WordRight, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("alt-shift-left", SelectWordLeft, c),
        KeyBinding::new("alt-shift-right", SelectWordRight, c),
        KeyBinding::new("cmd-a", SelectAll, c),
        KeyBinding::new("cmd-left", Home, c),
        KeyBinding::new("cmd-right", End, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("up", Home, c),
        KeyBinding::new("down", End, c),
        KeyBinding::new("cmd-shift-left", SelectHome, c),
        KeyBinding::new("cmd-shift-right", SelectEnd, c),
        KeyBinding::new("cmd-v", Paste, c),
        KeyBinding::new("cmd-x", Cut, c),
        KeyBinding::new("cmd-c", Copy, c),
        KeyBinding::new("cmd-z", Undo, c),
        KeyBinding::new("cmd-shift-z", Redo, c),
        KeyBinding::new("enter", Submit, c),
    ]);
}

pub enum InputEvent {
    Changed(String),
    Submit,
    Image(&'static str, Vec<u8>),
}

pub struct TextInput {
    focus: FocusHandle,
    content: String,
    placeholder: SharedString,
    max_chars: usize,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    layout: Option<WrappedLine>,
    bounds: Option<Bounds<Pixels>>,
    line_height: Pixels,
    selecting: bool,
    undo: Vec<(String, Range<usize>)>,
    redo: Vec<(String, Range<usize>)>,
    live: std::rc::Rc<std::cell::Cell<bool>>,
    stirred: std::time::Instant,
    pub font_size: Pixels,
    pub text_color: Hsla,
    pub placeholder_color: Hsla,
    pub caret: Hsla,
    pub selection: Hsla,
}

impl EventEmitter<InputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn clean_paste(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn word_left(text: &str, offset: usize) -> usize {
    let before = &text[..offset];
    let trimmed = before.trim_end_matches(|c: char| !c.is_alphanumeric());
    trimmed.rfind(|c: char| !c.is_alphanumeric()).map(|i| i + trimmed[i..].chars().next().map_or(1, char::len_utf8)).unwrap_or(0)
}

pub fn word_right(text: &str, offset: usize) -> usize {
    let after = &text[offset..];
    let skip = after.find(|c: char| c.is_alphanumeric()).unwrap_or(after.len());
    let rest = &after[skip..];
    offset + skip + rest.find(|c: char| !c.is_alphanumeric()).unwrap_or(rest.len())
}

pub fn fit(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, max_chars: usize, cx: &mut Context<Self>) -> Self {
        let live = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = live.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(BLINK_MS)).await;
                if seen.get() && this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
                if this.upgrade().is_none() {
                    break;
                }
            }
        })
        .detach();
        TextInput {
            live,
            stirred: std::time::Instant::now(),
            focus: cx.focus_handle(),
            content: String::new(),
            placeholder: placeholder.into(),
            max_chars,
            selected: 0..0,
            reversed: false,
            marked: None,
            layout: None,
            bounds: None,
            line_height: px(34.),
            selecting: false,
            undo: Vec::new(),
            redo: Vec::new(),
            font_size: px(19.),
            text_color: gpui::white(),
            placeholder_color: gpui::white().opacity(0.3),
            caret: gpui::white(),
            selection: gpui::white().opacity(0.2),
        }
    }


    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.remember();
        self.content = fit(text, self.max_chars);
        self.selected = self.content.len()..self.content.len();
        self.reversed = false;
        self.marked = None;
        cx.notify();
    }

    pub fn set_placeholder(&mut self, placeholder: &'static str) {
        self.placeholder = placeholder.into();
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn styled(&mut self, size: Pixels, text: Hsla, placeholder: Hsla, caret: Hsla, selection: Hsla) {
        self.font_size = size;
        self.text_color = text;
        self.placeholder_color = placeholder;
        self.caret = caret;
        self.selection = selection;
    }

    pub fn focus(&self, window: &mut Window) {
        window.focus(&self.focus);
    }

    fn remember(&mut self) {
        if self.undo.last().map(|(t, _)| t.as_str()) != Some(self.content.as_str()) {
            self.undo.push((self.content.clone(), self.selected.clone()));
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Changed(self.content.clone()));
        cx.notify();
    }

    fn cursor(&self) -> usize {
        if self.reversed { self.selected.start } else { self.selected.end }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected = offset..offset;
        self.reversed = false;
        self.stirred = std::time::Instant::now();
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.reversed {
            self.selected.start = offset;
        } else {
            self.selected.end = offset;
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        cx.notify();
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).rev().find_map(|(i, _)| (i < offset).then_some(i)).unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).find_map(|(i, _)| (i > offset).then_some(i)).unwrap_or(self.content.len())
    }

    fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        self.stirred = std::time::Instant::now();
        self.remember();
        let room = self.max_chars.saturating_sub(self.content.chars().count() - self.content[range.clone()].chars().count());
        let text = fit(text, room);
        self.content = format!("{}{}{}", &self.content[..range.start], text, &self.content[range.end..]);
        let at = range.start + text.len();
        self.selected = at..at;
        self.reversed = false;
        self.marked = None;
        self.changed(cx);
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.previous_boundary(self.cursor()), cx);
        }
        self.replace(self.selected.clone(), "", cx);
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.next_boundary(self.cursor()), cx);
        }
        self.replace(self.selected.clone(), "", cx);
    }

    fn delete_word_left(&mut self, _: &DeleteWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(word_left(&self.content, self.cursor()), cx);
        }
        self.replace(self.selected.clone(), "", cx);
    }

    fn delete_to_start(&mut self, _: &DeleteToStart, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(0, cx);
        }
        self.replace(self.selected.clone(), "", cx);
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected.is_empty() { self.previous_boundary(self.cursor()) } else { self.selected.start };
        self.move_to(to, cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected.is_empty() { self.next_boundary(self.cursor()) } else { self.selected.end };
        self.move_to(to, cx);
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(word_left(&self.content, self.cursor()), cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(word_right(&self.content, self.cursor()), cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor()), cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(word_left(&self.content, self.cursor()), cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(word_right(&self.content, self.cursor()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = 0..self.content.len();
        self.reversed = false;
        cx.notify();
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }

    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), cx);
    }

    pub fn paste_image(&mut self, ext: &'static str, bytes: Vec<u8>, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Image(ext, bytes));
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        let image = item.entries().iter().find_map(|e| match e {
            gpui::ClipboardEntry::Image(i) => Some(i.clone()),
            _ => None,
        });
        let text = item.text().filter(|t| !t.trim().is_empty());
        match (text, image) {
            (Some(text), _) => self.replace(self.selected.clone(), &clean_paste(&text), cx),
            (None, Some(i)) => {
                let ext = match i.format {
                    gpui::ImageFormat::Png => "png",
                    gpui::ImageFormat::Jpeg => "jpg",
                    gpui::ImageFormat::Tiff => "tiff",
                    _ => return,
                };
                self.paste_image(ext, i.bytes, cx);
            }
            _ => {}
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected.clone()].to_string()));
        }
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected.clone()].to_string()));
            self.replace(self.selected.clone(), "", cx);
        }
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((text, sel)) = self.undo.pop() {
            self.redo.push((std::mem::replace(&mut self.content, text), self.selected.clone()));
            self.selected = sel;
            self.reversed = false;
            self.changed(cx);
        }
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((text, sel)) = self.redo.pop() {
            self.undo.push((std::mem::replace(&mut self.content, text), self.selected.clone()));
            self.selected = sel;
            self.reversed = false;
            self.changed(cx);
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Submit);
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(layout)) = (self.bounds, self.layout.as_ref()) else { return self.content.len() };
        if self.content.is_empty() {
            return 0;
        }
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        let local = point(position.x - bounds.left(), position.y - bounds.top());
        match layout.closest_index_for_position(local, self.line_height) {
            Ok(i) | Err(i) => i.min(self.content.len()),
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        let at = self.index_at(event.position);
        if event.click_count >= 2 {
            self.selected = word_left(&self.content, at.min(self.content.len()))..word_right(&self.content, at);
            if event.click_count >= 3 {
                self.selected = 0..self.content.len();
            }
            self.reversed = false;
            cx.notify();
            return;
        }
        self.selecting = true;
        if event.modifiers.shift {
            self.select_to(at, cx);
        } else {
            self.move_to(at, cx);
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.select_to(self.index_at(event.position), cx);
        }
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let (mut utf16, mut utf8) = (0, 0);
        for ch in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(r.start)..self.offset_from_utf16(r.end)
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(r.start)..self.offset_to_utf16(r.end)
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(&mut self, range_utf16: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected), reversed: self.reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range_utf16: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let range = range_utf16.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked.clone()).unwrap_or(self.selected.clone());
        let text = text.replace(['\n', '\r'], " ");
        self.replace(range, &text, cx);
    }

    fn replace_and_mark_text_in_range(&mut self, range_utf16: Option<Range<usize>>, text: &str, new_selected: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        let range = range_utf16.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked.clone()).unwrap_or(self.selected.clone());
        self.content = format!("{}{}{}", &self.content[..range.start], text, &self.content[range.end..]);
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        self.selected = new_selected
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .map(|r| r.start + range.start..r.end + range.start)
            .unwrap_or_else(|| range.start + text.len()..range.start + text.len());
        self.changed(cx);
    }

    fn bounds_for_range(&mut self, range_utf16: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let start = layout.position_for_index(range.start, self.line_height)?;
        let end = layout.position_for_index(range.end, self.line_height).unwrap_or(start);
        let end_x = if end.y == start.y { end.x } else { start.x };
        Some(Bounds::from_corners(
            point(bounds.left() + start.x, bounds.top() + start.y),
            point(bounds.left() + end_x, bounds.top() + start.y + self.line_height),
        ))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let bounds = self.bounds?;
        let layout = self.layout.as_ref()?;
        let local = point(p.x - bounds.left(), p.y - bounds.top());
        layout.index_for_position(local, self.line_height).ok().map(|i| self.offset_to_utf16(i))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

const MAX_ROWS: usize = 5;

struct Shaped {
    shift: Pixels,
    line: Option<WrappedLine>,
    quads: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
}

impl IntoElement for TextElement {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

fn runs_for(input: &TextInput, window: &Window) -> (SharedString, Vec<TextRun>) {
    let font = window.text_style().font();
    let (text, color): (SharedString, Hsla) = if input.content.is_empty() {
        (input.placeholder.clone(), input.placeholder_color)
    } else {
        (input.content.clone().into(), input.text_color)
    };
    let run = TextRun { len: text.len(), font, color, background_color: None, underline: None, strikethrough: None };
    let runs = match input.marked.as_ref().filter(|_| !input.content.is_empty()) {
        Some(m) => vec![
            TextRun { len: m.start, ..run.clone() },
            TextRun { len: m.end - m.start, underline: Some(UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false }), ..run.clone() },
            TextRun { len: text.len() - m.end, ..run },
        ]
        .into_iter()
        .filter(|r| r.len > 0)
        .collect(),
        None => vec![run],
    };
    (text, runs)
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Shaped;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let input = self.input.read(cx);
        let (text, runs) = runs_for(input, window);
        let font_size = input.font_size;
        let line_height = input.line_height;
        let painted = input.bounds.map(|b| b.size.width).filter(|w| *w > px(1.));
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let id = window.request_measured_layout(style, move |known, available, window, _| {
            let offered = known.width.or(match available.width {
                gpui::AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            let width = match (painted, offered) {
                (Some(p), Some(o)) => Some(p.min(o)),
                (p, o) => p.or(o),
            };
            let rows = window
                .text_system()
                .shape_text(text.clone(), font_size, &runs, width, None)
                .ok()
                .and_then(|lines| lines.first().map(|l| l.wrap_boundaries().len() + 1))
                .unwrap_or(1);
            size(offered.or(width).unwrap_or(px(0.)), line_height * rows.min(MAX_ROWS) as f32)
        });
        (id, ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Shaped {
        let input = self.input.read(cx);
        let (text, runs) = runs_for(input, window);
        let lh = input.line_height;
        let line = window.text_system().shape_text(text, input.font_size, &runs, Some(bounds.size.width), None).ok().and_then(|mut l| (!l.is_empty()).then(|| l.remove(0)));
        let Some(line) = line else { return Shaped { line: None, quads: Vec::new(), caret: None, shift: px(0.) } };
        let shift = lh * (line.wrap_boundaries().len() + 1).saturating_sub(MAX_ROWS) as f32;
        let at = |i: usize| {
            let p = line.position_for_index(i, lh).unwrap_or(point(px(0.), px(0.)));
            point(p.x, p.y - shift)
        };
        let mut quads = Vec::new();
        let mut caret = None;
        if input.content.is_empty() || input.selected.is_empty() {
            let p = if input.content.is_empty() { point(px(0.), px(0.)) } else { at(input.cursor()) };
            caret = Some(fill(Bounds::new(point(bounds.left() + p.x, bounds.top() + p.y + px(3.)), size(px(2.), lh - px(6.))), input.caret));
        } else {
            let (s, e) = (at(input.selected.start), at(input.selected.end));
            let row = |y: Pixels, x0: Pixels, x1: Pixels| fill(Bounds::from_corners(point(bounds.left() + x0, bounds.top() + y), point(bounds.left() + x1, bounds.top() + y + lh)), input.selection);
            if s.y == e.y {
                quads.push(row(s.y, s.x, e.x));
            } else {
                quads.push(row(s.y, s.x, bounds.size.width));
                let mut y = s.y + lh;
                while y < e.y {
                    quads.push(row(y, px(0.), bounds.size.width));
                    y += lh;
                }
                quads.push(row(e.y, px(0.), e.x));
            }
        }
        Shaped { line: Some(line), quads, caret, shift }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), shaped: &mut Shaped, window: &mut Window, cx: &mut App) {
        let focus = self.input.read(cx).focus.clone();
        let lh = self.input.read(cx).line_height;
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.input.clone()), cx);
        let Some(line) = shaped.line.take() else { return };
        let shift = shaped.shift;
        let quads: Vec<_> = shaped.quads.drain(..).collect();
        let focused = focus.is_focused(window);
        self.input.read(cx).live.set(focused);
        let since = self.input.read(cx).stirred.elapsed().as_millis() as u64;
        let caret = shaped.caret.take().filter(|_| focused && (since < BLINK_MS || (since / BLINK_MS) % 2 == 0));
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for q in quads {
                window.paint_quad(q);
            }
            line.paint(point(bounds.origin.x, bounds.origin.y - shift), lh, TextAlign::Left, Some(bounds), window, cx).ok();
            if let Some(c) = caret {
                window.paint_quad(c);
            }
        });
        let empty = self.input.read(cx).content.is_empty();
        self.input.update(cx, |input, cx| {
            let moved = input.bounds.is_none_or(|b| (b.size.width - bounds.size.width).abs() > px(0.5));
            input.layout = (!empty).then_some(line);
            input.bounds = Some(bounds);
            if moved {
                cx.notify();
            }
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.line_height = (self.font_size * 1.32).round();
        div()
            .w_full()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_to_start))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::submit))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .text_size(self.font_size)
            .line_height(self.line_height)
            .child(TextElement { input: cx.entity() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_found_both_ways() {
        let t = "Remote work, done right";
        assert_eq!(word_left(t, t.len()), 18);
        assert_eq!(word_left(t, 18), 13);
        assert_eq!(word_left(t, 13), 7);
        assert_eq!(word_left(t, 3), 0);
        assert_eq!(word_right(t, 0), 6);
        assert_eq!(word_right(t, 6), 11);
        assert_eq!(word_right(t, 20), t.len());
    }

    #[test]
    fn pasted_text_becomes_one_clean_line() {
        assert_eq!(clean_paste("  Cats\nbeat\t dogs \r\n"), "Cats beat dogs");
        assert_eq!(fit("héllo", 3), "hél");
    }
}
