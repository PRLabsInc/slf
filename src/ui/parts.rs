use gpui::{Div, ElementId, FontWeight, Hsla, SharedString, Stateful, Svg, div, prelude::*, px, svg};

use super::theme::p;

pub fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg().path(SharedString::from(format!("slf/{name}.svg"))).size(px(size)).flex_none().text_color(color)
}

pub fn hero(text: impl Into<SharedString>) -> Div {
    div().text_size(px(30.)).line_height(px(36.)).font_weight(FontWeight::MEDIUM).text_color(p().text).child(text.into())
}

pub fn title(text: impl Into<SharedString>) -> Div {
    div().text_size(px(24.)).line_height(px(30.)).font_weight(FontWeight::MEDIUM).text_color(p().text).child(text.into())
}

pub fn lead(text: impl Into<SharedString>) -> Div {
    div().text_size(px(14.)).line_height(px(21.)).text_color(p().soft).child(text.into())
}

pub fn heading(text: impl Into<SharedString>) -> Div {
    div().text_size(px(16.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(p().text).child(text.into())
}

pub fn soft(text: impl Into<SharedString>) -> Div {
    div().text_color(p().soft).child(text.into())
}

pub fn small(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.)).line_height(px(17.)).text_color(p().soft).child(text.into())
}

pub fn faint(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.)).line_height(px(17.)).text_color(p().faint).child(text.into())
}

pub fn note(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.)).line_height(px(16.)).text_color(p().soft).child(text.into())
}

pub fn card() -> Div {
    let p = p();
    div().flex().flex_col().rounded(px(12.)).border_1().border_color(p.line).bg(p.card)
}

fn button(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    div().id(id).flex_none().h(px(34.)).px(px(16.)).flex().items_center().justify_center().rounded(px(8.)).text_size(px(13.)).cursor_pointer().child(text.into())
}

pub fn primary(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    let p = p();
    button(id, text).bg(p.primary).text_color(p.on_primary).font_weight(FontWeight::MEDIUM).hover(move |s| s.bg(p.primary_hover)).active(|s| s.opacity(0.85))
}

pub fn ghost(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    let p = p();
    button(id, text).bg(p.ghost_bg).border_1().border_color(p.ghost_line).text_color(p.text).hover(move |s| s.bg(p.hover))
}

pub fn quiet(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    let p = p();
    button(id, text).px(px(4.)).text_color(p.soft).hover(move |s| s.text_color(p.text))
}

pub fn small_button(d: Stateful<Div>) -> Stateful<Div> {
    d.h(px(30.)).px(px(13.)).text_size(px(13.))
}

pub fn toggle(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    let p = p();
    let knob = div().absolute().top(px(3.)).size(px(14.)).rounded(px(7.)).bg(if on { gpui::white() } else { p.knob });
    div()
        .id(id)
        .flex_none()
        .relative()
        .w(px(34.))
        .h(px(20.))
        .rounded(px(10.))
        .cursor_pointer()
        .bg(if on { p.track_on } else { p.track })
        .child(if on { knob.right(px(3.)) } else { knob.left(px(3.)) })
}

pub fn badge(text: impl Into<SharedString>) -> Div {
    let p = p();
    div().flex_none().px(px(6.)).py(px(1.)).rounded(px(5.)).bg(p.tint_strong).text_color(p.badge).text_size(px(11.)).font_weight(FontWeight::MEDIUM).child(text.into())
}

pub fn avatar(initials: &str) -> Div {
    let p = p();
    div()
        .flex_none()
        .size(px(28.))
        .rounded(px(14.))
        .bg(p.avatar)
        .flex()
        .items_center()
        .justify_center()
        .text_color(p.soft)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .child(initials.to_string())
}

pub fn dot(color: Hsla, size: f32) -> Div {
    div().flex_none().size(px(size)).rounded(px(size / 2.)).bg(color)
}

pub fn segmented(items: Vec<Stateful<Div>>) -> Div {
    let p = p();
    div().flex().flex_none().border_1().border_color(p.line).rounded(px(8.)).p(px(2.)).children(items)
}

pub fn segment(id: impl Into<ElementId>, text: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let p = p();
    let d = div().id(id).px(px(10.)).py(px(5.)).rounded(px(6.)).cursor_pointer().child(text.into());
    if on { d.bg(p.tint_strong).text_color(p.text) } else { d.text_color(p.soft).hover(move |s| s.text_color(p.text)) }
}

pub fn tab(id: impl Into<ElementId>, text: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let p = p();
    let d = div().id(id).px(px(10.)).py(px(4.)).rounded(px(6.)).cursor_pointer().child(text.into());
    if on { d.bg(p.tint_strong).text_color(p.text) } else { d.text_color(p.soft).hover(move |s| s.text_color(p.text)) }
}

pub fn meter(share: f32, height: f32) -> Div {
    let p = p();
    div()
        .h(px(height))
        .w_full()
        .rounded(px(height / 2.))
        .bg(p.avatar)
        .overflow_hidden()
        .child(div().h_full().bg(p.accent).w(gpui::relative(share.clamp(0.0, 1.0))))
}

pub fn initials(name: &str) -> String {
    if !name.chars().any(|c| c.is_alphabetic()) {
        return "#".into();
    }
    let words: Vec<&str> = name.split_whitespace().filter(|w| w.chars().next().is_some_and(char::is_alphanumeric)).collect();
    let first = |w: &str| w.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default();
    match words.as_slice() {
        [] => "·".into(),
        [one] => one.chars().take(2).flat_map(char::to_uppercase).collect(),
        [a, .., b] => format!("{}{}", first(a), first(b)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_come_from_the_first_and_last_word() {
        assert_eq!(initials("Avery"), "AV");
        assert_eq!(initials("Robin Q Example"), "RE");
        assert_eq!(initials("  "), "#");
        assert_eq!(initials("+1 555"), "#");
    }
}

pub fn kbd(text: impl Into<SharedString>) -> Div {
    let p = p();
    div().h(px(24.)).min_w(px(24.)).px(px(8.)).rounded(px(6.)).bg(p.row).flex().items_center().justify_center().text_size(px(12.)).text_color(p.text).child(text.into())
}
