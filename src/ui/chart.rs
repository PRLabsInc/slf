use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::time::Instant;

use gpui::{Bounds, Hsla, PathBuilder, Pixels, Point, Window, canvas, fill, point, prelude::*, px, size};

use super::theme::Palette;

const ANIM_SECS: f32 = 0.52;

thread_local! {
    static ANIM_START: RefCell<HashMap<u64, Instant>> = RefCell::new(HashMap::new());
}

fn chart_key(lines: &[Line], height: f32) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    lines.len().hash(&mut h);
    height.to_bits().hash(&mut h);
    for l in lines {
        l.points.len().hash(&mut h);
        for &v in l.points.iter().take(4).chain(l.points.iter().rev().take(4)) {
            v.to_bits().hash(&mut h);
        }
    }
    h.finish()
}

fn anim_progress(key: u64, window: &mut Window) -> f32 {
    if std::env::var("SLF_OFFSCREEN").is_ok() {
        return 1.0;
    }
    let elapsed = ANIM_START.with(|map| {
        let mut m = map.borrow_mut();
        if m.len() > 64 {
            m.retain(|_, t| t.elapsed().as_secs_f32() < 30.0);
        }
        let start = *m.entry(key).or_insert_with(Instant::now);
        start.elapsed().as_secs_f32()
    });
    let raw = (elapsed / ANIM_SECS).clamp(0.0, 1.0);
    if raw < 1.0 {
        window.request_animation_frame();
    }
    1.0 - (1.0 - raw).powi(3)
}

pub struct Line {
    pub color: Hsla,
    pub points: Vec<f64>,
    pub fill: bool,
}

pub fn top(lines: &[Line]) -> f64 {
    lines.iter().flat_map(|l| l.points.iter().copied()).fold(0.0, f64::max).max(1.0)
}

pub fn place(i: usize, len: usize, value: f64, top: f64, wide: f32, tall: f32) -> (f32, f32) {
    let x = if len < 2 { wide } else { wide * i as f32 / (len - 1) as f32 };
    let y = tall * (1.0 - (value / top).clamp(0.0, 1.0) as f32);
    (x, y)
}

pub fn chart(lines: Vec<Line>, height: f32, baseline: bool, p: &Palette) -> impl IntoElement {
    chart_with(lines, height, baseline, Vec::new(), p)
}

pub fn chart_with(lines: Vec<Line>, height: f32, baseline: bool, labels: Vec<String>, p: &Palette) -> impl IntoElement {
    let p = *p;
    let key = chart_key(&lines, height);
    canvas(|_, _, _| (), move |bounds: Bounds<Pixels>, _, window, cx| {
        let progress = anim_progress(key, window);
        paint(&lines, baseline, progress, bounds, &p, window);
        let len = lines.iter().map(|l| l.points.len()).max().unwrap_or(0);
        if len < 2 {
            return;
        }
        window.on_mouse_event(move |ev: &gpui::MouseMoveEvent, _, window, _| {
            let near = Bounds::new(point(bounds.origin.x - px(12.), bounds.origin.y - px(12.)), size(bounds.size.width + px(24.), bounds.size.height + px(24.)));
            if near.contains(&ev.position) {
                window.refresh();
            }
        });
        let forced = std::env::var("SLF_HOVER").ok().and_then(|v| v.parse::<f32>().ok()).filter(|_| std::env::var("SLF_OFFSCREEN").is_ok());
        let mouse = match forced {
            Some(share) => point(bounds.origin.x + bounds.size.width * share, bounds.origin.y + bounds.size.height * 0.5),
            None => window.mouse_position(),
        };
        if !bounds.contains(&mouse) {
            return;
        }
        let wide = f32::from(bounds.size.width) - 8.0;
        let tall = f32::from(bounds.size.height) - 8.0;
        let share = ((f32::from(mouse.x - bounds.origin.x) - 2.0) / wide).clamp(0.0, 1.0);
        let i = (share * (len - 1) as f32).round() as usize;
        let x = bounds.origin.x + px(wide * i as f32 / (len - 1) as f32 + 2.);
        window.paint_quad(fill(Bounds::new(point(x, bounds.origin.y), size(px(1.), bounds.size.height)), p.line));
        let peak = top(&lines);
        for l in lines.iter().filter(|l| l.points.len() == len) {
            let (_, y) = place(i, len, l.points[i], peak, wide, tall);
            window.paint_quad(gpui::quad(Bounds::new(point(x - px(3.5), bounds.origin.y + px(y + 0.5)), size(px(8.), px(8.))), px(4.), l.color, px(0.), l.color, gpui::BorderStyle::default()));
        }
        let text: gpui::SharedString = match labels.get(i) {
            Some(label) => label.clone().into(),
            None => lines.iter().filter(|l| l.points.len() == len).map(|l| format!("{}", l.points[i].round() as i64)).collect::<Vec<_>>().join("  ").into(),
        };
        if tall < 60.0 && labels.is_empty() {
            return;
        }
        let style = window.text_style();
        let run = gpui::TextRun { len: text.len(), font: style.font(), color: p.text, background_color: None, underline: None, strikethrough: None };
        let shaped = window.text_system().shape_line(text, px(12.), &[run], None);
        let pad = px(7.);
        let box_w = shaped.width + pad * 2.;
        let left = (x + px(10.)).min(bounds.origin.x + bounds.size.width - box_w).max(bounds.origin.x);
        let up = bounds.origin.y + px(2.);
        window.paint_quad(gpui::quad(Bounds::new(point(left, up), size(box_w, px(24.))), px(6.), p.card, px(1.), p.line, gpui::BorderStyle::default()));
        shaped.paint(point(left + pad, up + px(4.)), px(16.), window, cx).ok();
    })
    .w_full()
    .h(px(height))
}

fn reveal_points(pts: &[Point<Pixels>], progress: f32) -> Vec<Point<Pixels>> {
    if pts.len() < 2 || progress >= 0.999 {
        return pts.to_vec();
    }
    let span = (pts.len() - 1) as f32 * progress.clamp(0.0, 1.0);
    let whole = (span.floor() as usize).min(pts.len() - 2);
    let frac = span - whole as f32;
    let mut out: Vec<Point<Pixels>> = pts[..=whole].to_vec();
    let a = pts[whole];
    let b = pts[whole + 1];
    out.push(point(a.x + (b.x - a.x) * frac, a.y + (b.y - a.y) * frac));
    out
}

fn paint(lines: &[Line], baseline: bool, progress: f32, bounds: Bounds<Pixels>, p: &Palette, window: &mut Window) {
    let (left, up) = (bounds.origin.x, bounds.origin.y);
    let wide = f32::from(bounds.size.width) - 8.0;
    let tall = f32::from(bounds.size.height) - 8.0;
    if baseline {
        window.paint_quad(fill(Bounds::new(point(left, up + bounds.size.height - px(1.)), size(bounds.size.width, px(1.))), p.line));
    }
    let top = top(lines);
    let at = |i: usize, l: &Line| -> Point<Pixels> {
        let (x, y) = place(i, l.points.len(), l.points[i], top, wide, tall);
        point(left + px(x + 2.), up + px(y + 4.))
    };
    let floor = up + px(tall + 4.);
    let roof = up + px(4.);
    let mut tips: Vec<(Point<Pixels>, Hsla)> = Vec::new();
    for l in lines.iter().filter(|l| l.points.len() > 1) {
        let full: Vec<Point<Pixels>> = (0..l.points.len()).map(|i| at(i, l)).collect();
        let pts = reveal_points(&full, progress);
        if let Some(&last) = pts.last() {
            tips.push((last, l.color));
        }
        let curve = |path: &mut PathBuilder| {
            for i in 1..pts.len() {
                let a = pts[i.saturating_sub(2).min(i - 1)];
                let b = pts[i - 1];
                let c = pts[i];
                let d = pts[(i + 1).min(pts.len() - 1)];
                let a = if i >= 2 { a } else { b };
                let clamp = |y: Pixels| y.max(roof).min(floor);
                let c1 = point(b.x + (c.x - a.x) / 6., clamp(b.y + (c.y - a.y) / 6.));
                let c2 = point(c.x - (d.x - b.x) / 6., clamp(c.y - (d.y - b.y) / 6.));
                path.cubic_bezier_to(c, c1, c2);
            }
        };
        if l.fill {
            let mut area = PathBuilder::fill();
            area.move_to(point(pts[0].x, floor));
            area.line_to(pts[0]);
            curve(&mut area);
            area.line_to(point(pts[pts.len() - 1].x, floor));
            area.close();
            if let Ok(built) = area.build() {
                window.paint_path(built, l.color.opacity(0.14));
            }
        }
        let mut path = PathBuilder::stroke(px(1.75));
        path.move_to(pts[0]);
        curve(&mut path);
        if let Ok(built) = path.build() {
            window.paint_path(built, l.color);
        }
    }
    for (end, color) in tips {
        let halo = 5.0;
        window.paint_quad(fill(Bounds::new(point(end.x - px(halo), end.y - px(halo)), size(px(halo * 2.), px(halo * 2.))), color.opacity(0.22)).corner_radii(px(halo)));
        let r = 2.5;
        window.paint_quad(fill(Bounds::new(point(end.x - px(r), end.y - px(r)), size(px(r * 2.), px(r * 2.))), color).corner_radii(px(r)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_spread_evenly_and_never_leave_the_box() {
        assert_eq!(place(0, 3, 0.0, 10.0, 100.0, 50.0), (0.0, 50.0));
        assert_eq!(place(2, 3, 10.0, 10.0, 100.0, 50.0), (100.0, 0.0));
        assert_eq!(place(1, 3, 40.0, 10.0, 100.0, 50.0), (50.0, 0.0));
        assert_eq!(place(0, 1, 5.0, 10.0, 100.0, 50.0), (100.0, 25.0));
        assert_eq!(top(&[]), 1.0);
    }
}
