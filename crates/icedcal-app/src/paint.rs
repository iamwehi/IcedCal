//! Drawing helpers shared by the two grids: measured text, hairlines snapped to whole
//! pixels, rounded fills, soft shadows, icons, and the event block and chip.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use iced::advanced::graphics::text::Paragraph;
use iced::advanced::text::{self as core_text, Paragraph as _};
use iced::alignment::Vertical;
use iced::border::Radius;
use iced::widget::canvas::{Frame, Path, Stroke, Text};
use iced::{Color, Pixels, Point, Rectangle, Shadow, Size};

use crate::colors::Tint;
use crate::store::Instance;
use crate::style::{c, font_of, icon_handle};
use crate::theme::{Palette, TextStyle, size, text as ts};

// -- text -------------------------------------------------------------------------------

thread_local! {
    static WIDTHS: RefCell<HashMap<(String, u32, bool, u16), f32>> = RefCell::new(HashMap::new());
}

/// The width of one line of `s` set in `st`. Measured once and cached.
pub fn text_width(s: &str, st: TextStyle) -> f32 {
    let key = (s.to_string(), (st.size * 10.0) as u32, st.mono, st.weight);
    if let Some(w) = WIDTHS.with(|m| m.borrow().get(&key).copied()) {
        return w;
    }
    let p = Paragraph::with_text(core_text::Text {
        content: s,
        bounds: Size::INFINITE,
        size: Pixels(st.size),
        line_height: core_text::LineHeight::Absolute(Pixels(st.line_height)),
        font: font_of(st),
        align_x: core_text::Alignment::Left,
        align_y: Vertical::Top,
        shaping: core_text::Shaping::Advanced,
        wrapping: core_text::Wrapping::None,
    });
    let w = p.min_width();
    WIDTHS.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > 20_000 {
            m.clear();
        }
        m.insert(key, w);
    });
    w
}

/// `s` cut to fit `max_w`, ending in "…" when `ellipsis`, or simply clipped.
pub fn fit(s: &str, st: TextStyle, max_w: f32, ellipsis: bool) -> String {
    if max_w <= 0.0 {
        return String::new();
    }
    if text_width(s, st) <= max_w {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let tail = if ellipsis { "…" } else { "" };
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cand: String = chars[..mid]
            .iter()
            .collect::<String>()
            .trim_end()
            .to_string()
            + tail;
        if text_width(&cand, st) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        return if ellipsis {
            String::new()
        } else {
            chars[..1].iter().collect()
        };
    }
    chars[..lo]
        .iter()
        .collect::<String>()
        .trim_end()
        .to_string()
        + tail
}

/// Break `s` into at most `max_lines` lines of `max_w`, at spaces where possible and
/// anywhere when a word is too long. The last line ends in "…" if text is left over.
pub fn wrap(s: &str, st: TextStyle, max_w: f32, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut rest: &str = s.trim();
    while !rest.is_empty() && lines.len() < max_lines {
        if lines.len() + 1 == max_lines || text_width(rest, st) <= max_w {
            lines.push(fit(rest, st, max_w, true));
            break;
        }
        // The longest prefix that fits, preferring to break after a space.
        let idx: Vec<usize> = rest
            .char_indices()
            .map(|(i, _)| i)
            .chain([rest.len()])
            .collect();
        let (mut lo, mut hi) = (1usize, idx.len() - 1);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if text_width(&rest[..idx[mid]], st) <= max_w {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let cut = idx[lo.max(1)];
        let brk = rest[..cut]
            .rfind(char::is_whitespace)
            .filter(|&b| b > 0 && rest[cut..].starts_with(|ch: char| !ch.is_whitespace()))
            .unwrap_or(cut);
        let brk = if rest[cut..].starts_with(char::is_whitespace) {
            cut
        } else {
            brk
        };
        lines.push(rest[..brk].trim_end().to_string());
        rest = rest[brk..].trim_start();
    }
    lines
}

pub fn text(frame: &mut Frame, s: impl Into<String>, at: Point, st: TextStyle, color: Color) {
    text_aligned(
        frame,
        s,
        at,
        st,
        color,
        core_text::Alignment::Left,
        Vertical::Top,
    );
}

pub fn text_aligned(
    frame: &mut Frame,
    s: impl Into<String>,
    at: Point,
    st: TextStyle,
    color: Color,
    align_x: core_text::Alignment,
    align_y: Vertical,
) {
    let t = Text {
        content: s.into(),
        position: at,
        max_width: f32::INFINITY,
        color,
        size: Pixels(st.size),
        line_height: core_text::LineHeight::Absolute(Pixels(st.line_height)),
        font: font_of(st),
        align_x,
        align_y,
        shaping: core_text::Shaping::Advanced,
    };
    clipped(frame, |f| f.fill_text(t));
}

// -- clipping ---------------------------------------------------------------------------
//
// iced's `Frame::with_clip` draws into a sub-frame that is pasted *before* the shapes
// the outer frame draws itself, whatever the order of the calls; and a layer draws all
// its text above all its shapes anyway. So only text and icons are clipped here, each in
// its own sub-frame; shapes are drawn in plain order, and callers keep them in bounds
// (the time grid paints its header last, over anything scrolled under it).

thread_local! {
    static CLIP: Cell<Option<Rectangle>> = const { Cell::new(None) };
}

/// Clip the text and icons `draw` paints to `r`, within any clip already in force.
pub fn clip<T>(frame: &mut Frame, r: Rectangle, draw: impl FnOnce(&mut Frame) -> T) -> T {
    let outer = CLIP.get();
    let inner = match outer {
        Some(o) => o
            .intersection(&r)
            .unwrap_or(Rectangle::new(r.position(), Size::ZERO)),
        None => r,
    };
    CLIP.set(Some(inner));
    let out = draw(frame);
    CLIP.set(outer);
    out
}

fn clipped(frame: &mut Frame, draw: impl FnOnce(&mut Frame)) {
    match CLIP.get() {
        None => draw(frame),
        Some(r) if r.width <= 0.0 || r.height <= 0.0 => {}
        Some(r) => frame.with_clip(r, draw),
    }
}

// -- shapes -----------------------------------------------------------------------------

pub fn rect(frame: &mut Frame, r: Rectangle, color: Color) {
    frame.fill_rectangle(r.position(), r.size(), color);
}

pub fn rrect(frame: &mut Frame, r: Rectangle, radius: impl Into<Radius>, color: Color) {
    frame.fill(
        &Path::rounded_rectangle(r.position(), r.size(), radius.into()),
        color,
    );
}

/// A stroke drawn inside `r` (like an inset box-shadow outline).
pub fn rrect_inset(
    frame: &mut Frame,
    r: Rectangle,
    radius: impl Into<Radius>,
    color: Color,
    width: f32,
) {
    let h = width / 2.0;
    let inner = Rectangle::new(
        Point::new(r.x + h, r.y + h),
        Size::new((r.width - width).max(0.0), (r.height - width).max(0.0)),
    );
    frame.stroke(
        &Path::rounded_rectangle(inner.position(), inner.size(), radius.into()),
        Stroke::default().with_color(color).with_width(width),
    );
}

/// A stroke drawn `offset` px outside `r` (like a CSS outline).
pub fn outline(
    frame: &mut Frame,
    r: Rectangle,
    radius: f32,
    color: Color,
    width: f32,
    offset: f32,
) {
    let g = offset + width / 2.0;
    let outer = Rectangle::new(
        Point::new(r.x - g, r.y - g),
        Size::new(r.width + 2.0 * g, r.height + 2.0 * g),
    );
    frame.stroke(
        &Path::rounded_rectangle(outer.position(), outer.size(), (radius + g).into()),
        Stroke::default().with_color(color).with_width(width),
    );
}

/// A 1px horizontal line on a whole pixel.
pub fn hline(frame: &mut Frame, x0: f32, x1: f32, y: f32, color: Color) {
    frame.fill_rectangle(
        Point::new(x0.round(), y.floor()),
        Size::new((x1 - x0).round(), 1.0),
        color,
    );
}

/// A 1px vertical line on a whole pixel.
pub fn vline(frame: &mut Frame, x: f32, y0: f32, y1: f32, color: Color) {
    frame.fill_rectangle(
        Point::new(x.floor(), y0.round()),
        Size::new(1.0, (y1 - y0).round()),
        color,
    );
}

/// A soft shadow under `r`, approximated with a few widening translucent layers.
pub fn shadow(frame: &mut Frame, r: Rectangle, radius: f32, s: Shadow) {
    const STEPS: usize = 6;
    for i in 0..STEPS {
        let t = (i as f32 + 1.0) / STEPS as f32;
        let spread = s.blur_radius * 0.5 * t;
        let rr = Rectangle::new(
            Point::new(r.x + s.offset.x - spread, r.y + s.offset.y - spread),
            Size::new(r.width + 2.0 * spread, r.height + 2.0 * spread),
        );
        let a = s.color.a / STEPS as f32 * (1.0 - t * 0.6);
        rrect(frame, rr, radius + spread, Color { a, ..s.color });
    }
}

pub fn icon(frame: &mut Frame, name: &str, at: Point, size: f32, color: Color) {
    let svg = iced::advanced::svg::Svg::new(icon_handle(name)).color(color);
    clipped(frame, |f| {
        f.draw_svg(Rectangle::new(at, Size::new(size, size)), svg)
    });
}

pub fn circle(frame: &mut Frame, center: Point, r: f32, color: Color) {
    frame.fill(&Path::circle(center, r), color);
}

// -- events -----------------------------------------------------------------------------

const ONE_LINE_H: f32 = 14.0;
const EVENT_TEXT_MIN: f32 = 8.0;

/// `(top padding, scale, line height)` for the text of a one-line block `h` high, or
/// `None` when even the minimum readable font would not fit.
fn one_line_metrics(h: f32, continues_before: bool) -> Option<(f32, f32, f32)> {
    let top = if continues_before {
        0.0
    } else if h < size::EVENT_MIN_H {
        1.0
    } else {
        2.0
    };
    let avail = (h - top).max(0.0);
    let scale = (avail / ONE_LINE_H).min(1.0);
    let size = 12.0 * scale;
    (size >= EVENT_TEXT_MIN).then_some((top, scale, ONE_LINE_H * scale))
}

/// What an event block or chip shows, independent of where it is.
pub struct EventLook<'a> {
    pub title: &'a str,
    /// "09:30 – 10:15"; empty for none.
    pub time: &'a str,
    /// "09:30".
    pub time_short: &'a str,
    pub location: &'a str,
    pub description: &'a str,
    pub color: Tint,
    pub recurring: bool,
    /// The event began on an earlier day: no cap, square top.
    pub continues_before: bool,
    /// It goes on past this day: square bottom.
    pub continues_after: bool,
    /// An unsaved draft: `selection` fill, `text` cap.
    pub ghost: bool,
}

/// An event in the time grid. It never shrinks its text: it says less instead.
pub fn event_block(frame: &mut Frame, p: &Palette, r: Rectangle, ev: &EventLook) {
    let (fill, mark) = if ev.ghost {
        (c(p.selection), c(p.text))
    } else {
        let (f, m) = ev.color.colors(p);
        (c(f), c(m))
    };
    let rad = crate::theme::radius::SM;
    let radius = Radius {
        top_left: if ev.continues_before { 0.0 } else { rad },
        top_right: if ev.continues_before { 0.0 } else { rad },
        bottom_right: if ev.continues_after { 0.0 } else { rad },
        bottom_left: if ev.continues_after { 0.0 } else { rad },
    };
    rrect(frame, r, radius, fill);
    if ev.color.is_grey() && !ev.ghost {
        rrect_inset(frame, r, radius, c(p.line_strong), 1.0);
    }
    let (w, h) = (r.width, r.height);
    let one_line = h < 32.0;
    if !ev.continues_before {
        let mark_h = if one_line && h < size::EVENT_MIN_H {
            1.0
        } else if one_line {
            2.0
        } else {
            3.0
        };
        clip(frame, r, |f| {
            rrect(
                f,
                Rectangle::new(r.position(), Size::new(w, mark_h)),
                Radius {
                    top_left: rad,
                    top_right: rad,
                    bottom_right: 0.0,
                    bottom_left: 0.0,
                },
                mark,
            );
        });
    }
    if w < 36.0 || h < 1.0 {
        return;
    }
    let text_c = c(p.text);
    let name = if ev.title.trim().is_empty() {
        "No title"
    } else {
        ev.title
    };
    let narrow = w < 72.0;
    let (pad_l, pad_r) = if narrow { (3.0, 1.0) } else { (6.0, 6.0) };
    let inner_w = w - pad_l - pad_r;
    let x = r.x + pad_l;

    clip(frame, r, |f| {
        if one_line {
            // A block keeps its real height however short the event is, so shrink the
            // line of text to fit instead of overflowing into the event below. Below
            // the minimum readable size the text is omitted.
            let Some((top, scale, line_h)) = one_line_metrics(h, ev.continues_before) else {
                return;
            };
            let st = TextStyle {
                size: 12.0 * scale,
                line_height: line_h,
                ..ts::EVENT_TITLE
            };
            let tst = TextStyle {
                size: ts::TIME.size * scale,
                line_height: line_h,
                ..ts::TIME
            };
            let title_w = text_width(name, st);
            let rec = if ev.recurring { 16.0 } else { 0.0 };
            let time_w = if ev.time.is_empty() {
                0.0
            } else {
                text_width(ev.time, tst)
            };
            let range = !ev.time.is_empty() && !narrow && inner_w >= title_w + 6.0 + time_w + rec;
            let y = r.y + top + ((h - top - line_h) / 2.0);
            let shown = fit(name, st, inner_w, !narrow);
            text(f, shown, Point::new(x, y), st, text_c);
            if range {
                text(f, ev.time, Point::new(x + title_w + 6.0, y), tst, text_c);
            }
            return;
        }
        let body = h - if ev.continues_before { 0.0 } else { 3.0 } - 4.0;
        let range = !ev.time.is_empty() && w >= 108.0;
        let short = !range && !ev.time_short.is_empty() && w >= 72.0;
        let show_time = range || short;
        let title_lines = (((body - if show_time { 16.0 } else { 0.0 }) / 16.0).floor() as i64)
            .clamp(1, 3) as usize;
        let used = title_lines as f32 * 16.0 + if show_time { 16.0 } else { 0.0 };
        let show_loc = !ev.location.is_empty() && w >= 72.0 && h >= 64.0 && body - used >= 18.0;
        let desc_lines = if !ev.description.is_empty() && w >= 96.0 && h >= 96.0 {
            ((body - used - if show_loc { 18.0 } else { 0.0 } - 4.0) / 18.0)
                .floor()
                .max(0.0) as usize
        } else {
            0
        };
        let mut y = r.y + if ev.continues_before { 2.0 } else { 5.0 };
        let lines = if narrow {
            vec![fit(name, ts::EVENT_TITLE, inner_w, false)]
        } else {
            wrap(name, ts::EVENT_TITLE, inner_w, title_lines)
        };
        for line in lines {
            text(f, line, Point::new(x, y), ts::EVENT_TITLE, text_c);
            y += 16.0;
        }
        if show_time {
            let t = if range { ev.time } else { ev.time_short };
            text(f, t, Point::new(x, y), ts::TIME, text_c);
            if ev.recurring && w >= if range { 132.0 } else { 96.0 } {
                let tw = text_width(t, ts::TIME);
                icon(f, "repeat", Point::new(x + tw + 4.0, y + 2.0), 12.0, text_c);
            }
            y += 16.0;
        }
        if show_loc {
            text(
                f,
                fit(ev.location, ts::SMALL, inner_w, true),
                Point::new(x, y),
                ts::SMALL,
                text_c,
            );
            y += 18.0;
        }
        if desc_lines > 0 {
            y += 4.0;
            let mut left = desc_lines;
            let squeezed: Vec<&str> = ev
                .description
                .lines()
                .filter(|l| !l.trim().is_empty())
                .collect();
            for para in squeezed {
                if left == 0 {
                    break;
                }
                for line in wrap(para, ts::SMALL, inner_w, left) {
                    text(f, line, Point::new(x, y), ts::SMALL, text_c);
                    y += 18.0;
                    left -= 1;
                }
            }
        }
    });
}

/// A one-line event: an all-day bar (`filled`) or a timed entry in the month grid.
pub fn event_chip(
    frame: &mut Frame,
    p: &Palette,
    r: Rectangle,
    ev: &EventLook,
    filled: bool,
    hovered: bool,
) {
    let (fill, mark) = ev.color.colors(p);
    let rad = crate::theme::radius::SM;
    let radius = Radius {
        top_left: if ev.continues_before { 0.0 } else { rad },
        bottom_left: if ev.continues_before { 0.0 } else { rad },
        top_right: if ev.continues_after { 0.0 } else { rad },
        bottom_right: if ev.continues_after { 0.0 } else { rad },
    };
    if ev.ghost {
        rrect(frame, r, radius, c(p.selection));
    } else if filled {
        rrect(frame, r, radius, c(fill));
        if ev.color.is_grey() {
            rrect_inset(frame, r, radius, c(p.line_strong), 1.0);
        }
        if hovered {
            rrect_inset(frame, r, radius, c(mark), 1.0);
        }
    } else if hovered {
        rrect(frame, r, radius, c(p.fill_hover));
    }
    let text_c = c(p.text);
    clip(frame, r, |f| {
        let mid = r.y + r.height / 2.0;
        let mut x = r.x + 6.0;
        circle(
            f,
            Point::new(x + 4.0, mid),
            4.0,
            if ev.ghost { text_c } else { c(mark) },
        );
        x += 8.0 + 6.0;
        if !ev.time.is_empty() {
            let tst = ts::TIME;
            text(f, ev.time, Point::new(x, mid - 8.0), tst, text_c);
            x += text_width(ev.time, tst) + 6.0;
        }
        let name = if ev.title.trim().is_empty() {
            "No title"
        } else {
            ev.title
        };
        let st = TextStyle {
            size: 13.0,
            line_height: 16.0,
            weight: 600,
            mono: false,
            letter_spacing_em: 0.0,
        };
        let rec_w = if ev.recurring { 18.0 } else { 0.0 };
        let avail = r.x + r.width - 6.0 - x - rec_w;
        let shown = fit(name, st, avail, true);
        let tw = text_width(&shown, st);
        text(f, shown, Point::new(x, mid - 8.0), st, text_c);
        if ev.recurring && avail > 24.0 {
            icon(
                f,
                "repeat",
                Point::new(x + tw + 6.0, mid - 6.0),
                12.0,
                text_c,
            );
        }
    });
}

/// Width of a task row's left end that takes a press as ticking the task.
pub const TICK_W: f32 = 22.0;

/// A task on a grid: a round box to tick, then the title, crossed out once done.
/// `time` is empty for a task due on a date.
pub fn task_row(frame: &mut Frame, p: &Palette, r: Rectangle, task: &Instance, time: &str) {
    let done = task.task.as_ref().is_some_and(|t| t.is_done());
    let mark = crate::style::cal_mark(p, task.color);
    let color = c(if done { p.text_muted } else { p.text });
    let mid = r.y + r.height / 2.0;
    let tick = Rectangle::new(Point::new(r.x + 4.0, mid - 7.0), Size::new(14.0, 14.0));
    if done {
        rrect(frame, tick, 7.0, mark);
    } else {
        rrect_inset(frame, tick, 7.0, mark, 1.5);
    }
    clip(frame, r, |f| {
        if done {
            icon(
                f,
                "check",
                Point::new(tick.x + 2.0, tick.y + 2.0),
                10.0,
                c(p.surface),
            );
        }
        let mut x = r.x + TICK_W;
        let right = r.x + r.width - 4.0;
        let time_w = text_width(time, ts::TIME) + 6.0;
        // The title matters more than the time where there is little room.
        if !time.is_empty() && right - x - time_w >= 48.0 {
            text(f, time, Point::new(x, mid - 8.0), ts::TIME, color);
            x += time_w;
        }
        let name = if task.title.trim().is_empty() {
            "No title"
        } else {
            &task.title
        };
        let st = TextStyle {
            size: 13.0,
            line_height: 16.0,
            weight: if done { 400 } else { 600 },
            mono: false,
            letter_spacing_em: 0.0,
        };
        let shown = fit(name, st, right - x, true);
        let w = text_width(&shown, st);
        text(f, shown, Point::new(x, mid - 8.0), st, color);
        if done && w > 0.0 {
            hline(f, x, x + w, mid + 1.0, color);
        }
    });
}

/// The veil over an event's original place while a copy is dragged: 35% opacity.
pub fn veil(frame: &mut Frame, r: Rectangle, ground: Color) {
    rrect(
        frame,
        r,
        crate::theme::radius::SM,
        Color { a: 0.65, ..ground },
    );
}

#[cfg(test)]
mod tests {
    use super::one_line_metrics;

    #[test]
    fn one_line_text_scales_and_hides_below_minimum() {
        let (top, scale, line_h) = one_line_metrics(16.0, false).unwrap();
        assert_eq!(top, 2.0);
        assert!((scale - 1.0).abs() < 1e-6);
        assert_eq!(line_h, 14.0);

        assert!(one_line_metrics(10.0, false).is_none());
        assert!(one_line_metrics(9.5, true).is_some());
        assert!(one_line_metrics(10.5, false).is_some());

        let (top, scale, line_h) = one_line_metrics(11.5, false).unwrap();
        assert!(12.0 * scale >= 8.0);
        assert!(top + line_h <= 11.5 + 1e-4);
    }
}
