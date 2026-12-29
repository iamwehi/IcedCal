//! The time grid: day columns against a vertical time axis, drawn as one canvas.
//!
//! Positions come from two numbers, `n` (days shown) and `hour_h` (px per hour). The
//! headers and the all-day strip stay fixed while the hours scroll; the scroll offset
//! lives in the app so that zooming can keep a moment fixed on screen.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use chrono::{NaiveDate, NaiveDateTime};
use iced::advanced::text::Alignment;
use iced::alignment::Vertical;
use iced::border::Radius;
use iced::widget::canvas::{self, Cache, Event, Frame, Geometry, Program};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme, keyboard, mouse};

use crate::dates::{
    WD_LETTER, WD_SHORT, add_days, at_minutes, day_diff, fmt_hour, fmt_minutes, fmt_time,
    minutes_of, start_of_day, wd,
};
use crate::layout::{Place, Span, layout_column, pack_lanes};
use crate::paint::{self, EventLook};
use crate::store::{Instance, InstanceId};
use crate::style::{c, shadow_pop};
use crate::theme::{Palette, TextStyle, radius, size, text as ts};

pub const GUTTER: f32 = size::GUTTER_W;
pub const DAY_HEAD: f32 = size::DAY_HEADER_H;
pub const LANE: f32 = size::ALLDAY_ROW_H;
const COL_PAD: f32 = 10.0;
const DRAG_START: f32 = 4.0;
const DOUBLE_MS: u64 = 350;
const DOUBLE_PX: f32 = 6.0;

/// Most task rows a day takes above its all-day events; the rest go into "+n more".
const TASK_ROWS: usize = 6;

/// Height of the fixed part: day headers, the strip of tasks and all-day events, and
/// its 1px rule.
pub fn header_height(lanes: usize) -> f32 {
    DAY_HEAD + lanes.max(1) as f32 * LANE + 6.0 + 1.0
}

/// Drag granularity in minutes for an hour height.
pub fn snap_minutes(hour_h: f32) -> i64 {
    if hour_h >= 96.0 {
        5
    } else if hour_h >= 40.0 {
        15
    } else {
        30
    }
}

#[derive(Debug, Clone)]
pub enum GridMsg {
    /// A press on an event (with its rectangle in window coordinates), or on empty space.
    Select(Option<InstanceId>, Option<Rectangle>),
    Open(InstanceId),
    Create {
        start: NaiveDateTime,
        end: NaiveDateTime,
        all_day: bool,
    },
    Change {
        id: InstanceId,
        start: NaiveDateTime,
        end: NaiveDateTime,
    },
    /// Wheel without modifiers, in px (positive moves later in the day into view).
    Scroll(f32),
    /// Scrollbar dragged to this offset.
    ScrollTo(f32),
    /// Ctrl wheel: `dy` in browser-like px, `anchor` measured below the fixed header.
    HourZoom {
        dy: f32,
        anchor: f32,
    },
    /// Ctrl Shift wheel over `day`, at `frac` of the width.
    DayZoom {
        dir: i32,
        day: NaiveDate,
        frac: f32,
    },
    DayClick(NaiveDate),
    /// Tick a task off, or open it again.
    TaskDone(InstanceId, bool),
    OpenTask(InstanceId),
    /// "+n more" under a day's tasks.
    MoreTasks,
}

/// The editor's unsaved new event, drawn behind the dialog.
#[derive(Debug, Clone)]
pub struct Ghost {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub all_day: bool,
    pub title: String,
}

struct Bar {
    idx: usize,
    c0: usize,
    c1: usize,
    lane: usize,
    before: bool,
    after: bool,
}

/// One task in the strip, above every all-day event.
struct TaskRow {
    idx: usize,
    col: usize,
    row: usize,
}

struct Seg {
    idx: usize,
    col: usize,
    s: f32,
    e: f32,
    before: bool,
    after: bool,
    place: Place,
    /// Minute this block must stop growing at: the start of the next event that
    /// shares its horizontal space, or the end of the day.
    grow_limit: f32,
}

pub struct TimeGrid<'a> {
    pub days: &'a [NaiveDate],
    pub instances: &'a [Instance],
    pub tasks: &'a [Instance],
    pub hour_h: f32,
    pub scroll: f32,
    pub now: NaiveDateTime,
    pub h24: bool,
    pub week_start: usize,
    pub selected: Option<&'a InstanceId>,
    pub draft: Option<Ghost>,
    pub palette: &'static Palette,
    /// Changes whenever anything the cached layer shows may have changed.
    pub rev: u64,
    task_rows: Vec<TaskRow>,
    /// Per day, how many tasks did not fit.
    more_tasks: Vec<usize>,
    /// Rows the tasks take up, "+n more" included; the all-day lanes start below.
    task_lanes: usize,
    bars: Vec<Bar>,
    /// Rows in the whole strip.
    lanes: usize,
    segs: Vec<Seg>,
}

/// Where everything sits for a given canvas size.
#[derive(Clone, Copy, Debug)]
struct Geo {
    w: f32,
    h: f32,
    n: usize,
    col_w: f32,
    head: f32,
    hour_h: f32,
    scroll: f32,
}

impl Geo {
    fn col_x(&self, i: usize) -> f32 {
        GUTTER + i as f32 * self.col_w
    }
    fn y_of(&self, minutes: f32) -> f32 {
        self.head + minutes / 60.0 * self.hour_h - self.scroll
    }
    fn body(&self) -> Rectangle {
        Rectangle::new(
            Point::new(0.0, self.head),
            Size::new(self.w, (self.h - self.head).max(0.0)),
        )
    }
    fn content_h(&self) -> f32 {
        24.0 * self.hour_h
    }
    fn col_at(&self, x: f32) -> usize {
        (((x - GUTTER) / self.col_w).floor().max(0.0) as usize).min(self.n - 1)
    }
    fn minutes_at(&self, y: f32) -> f32 {
        ((y - self.head + self.scroll) / self.hour_h * 60.0).clamp(0.0, 1440.0)
    }
}

impl<'a> TimeGrid<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        days: &'a [NaiveDate],
        instances: &'a [Instance],
        tasks: &'a [Instance],
        hour_h: f32,
        scroll: f32,
        now: NaiveDateTime,
        h24: bool,
        week_start: usize,
        selected: Option<&'a InstanceId>,
        draft: Option<Ghost>,
        palette: &'static Palette,
        rev: u64,
    ) -> Self {
        let n = days.len();
        let first = start_of_day(days[0]);
        let end = start_of_day(add_days(days[n - 1], 1));
        let mut task_rows = Vec::new();
        let mut more_tasks = vec![0; n];
        let mut task_lanes = 0;
        for (col, d) in days.iter().enumerate() {
            let mut list = crate::tasks::on_day(tasks, *d);
            task_lanes = task_lanes.max(list.len().min(TASK_ROWS));
            if list.len() > TASK_ROWS {
                // Leave out finished tasks first, then the last ones.
                let shown = TASK_ROWS - 1;
                more_tasks[col] = list.len() - shown;
                let is_done = |i: usize| tasks[i].task.as_ref().is_some_and(|t| t.is_done());
                let open = list.iter().filter(|&&i| !is_done(i)).count().min(shown);
                let (mut open, mut done) = (open, shown - open);
                list.retain(|&i| {
                    let left = if is_done(i) { &mut done } else { &mut open };
                    let keep = *left > 0;
                    *left -= usize::from(keep);
                    keep
                });
            }
            for (row, idx) in list.into_iter().enumerate() {
                task_rows.push(TaskRow { idx, col, row });
            }
        }
        let mut bars = Vec::new();
        // Per day: (instance, start minute, end minute, began earlier, ends later).
        type DayPiece = (usize, f32, f32, bool, bool);
        let mut per_day: Vec<Vec<DayPiece>> = vec![Vec::new(); n];
        for (idx, inst) in instances.iter().enumerate() {
            if (inst.end <= first && inst.end != inst.start) || inst.start >= end {
                continue;
            }
            if inst.is_bar() {
                let last = inst.last_day();
                let clampc = |d: NaiveDate| day_diff(days[0], d).clamp(0, n as i64 - 1) as usize;
                bars.push(Bar {
                    idx,
                    c0: clampc(inst.start.date()),
                    c1: clampc(last),
                    lane: 0,
                    before: inst.start < first,
                    after: last >= end.date(),
                });
            } else {
                for (i, d) in days.iter().enumerate() {
                    let (d0, d1) = (start_of_day(*d), start_of_day(add_days(*d, 1)));
                    if inst.start < d1
                        && (inst.end > d0 || (inst.end == inst.start && inst.start >= d0))
                    {
                        let s = if inst.start < d0 {
                            0.0
                        } else {
                            minutes_of(inst.start) as f32
                        };
                        let e = if inst.end >= d1 {
                            1440.0
                        } else {
                            minutes_of(inst.end) as f32
                        };
                        per_day[i].push((idx, s, e.max(s + 1.0), inst.start < d0, inst.end > d1));
                    }
                }
            }
        }
        bars.sort_by(|a, b| a.c0.cmp(&b.c0).then(b.c1.cmp(&a.c1)));
        let (lanes_of, lanes) = pack_lanes(&bars.iter().map(|b| (b.c0, b.c1)).collect::<Vec<_>>());
        for (b, l) in bars.iter_mut().zip(lanes_of) {
            b.lane = l;
        }
        // Short events are laid out at their real spans rather than padded to a
        // minimum height: padding them here would make a short event look like it
        // overlaps the next one, pushing the next into a new side-by-side column.
        let mut segs = Vec::new();
        for (col, list) in per_day.into_iter().enumerate() {
            let spans: Vec<Span> = list.iter().map(|&(_, s, e, _, _)| Span { s, e }).collect();
            let places = layout_column(&spans, 0.0);
            for ((idx, s, e, before, after), place) in list.into_iter().zip(places) {
                segs.push(Seg {
                    idx,
                    col,
                    s,
                    e,
                    before,
                    after,
                    place,
                    grow_limit: 1440.0,
                });
            }
        }
        // A short block can grow into free space below, but may not reach the next
        // event in the same day and horizontal column.
        let limits: Vec<f32> = (0..segs.len())
            .map(|i| {
                let me = &segs[i];
                let mut limit = 1440.0_f32;
                for (j, other) in segs.iter().enumerate() {
                    if i == j || other.col != me.col || other.s < me.e - 0.001 {
                        continue;
                    }
                    let eps = 0.0001;
                    let overlap = me.place.left < other.place.left + other.place.width - eps
                        && other.place.left < me.place.left + me.place.width - eps;
                    if overlap {
                        limit = limit.min(other.s);
                    }
                }
                limit.max(me.e)
            })
            .collect();
        for (s, limit) in segs.iter_mut().zip(limits) {
            s.grow_limit = limit;
        }
        TimeGrid {
            days,
            instances,
            tasks,
            hour_h,
            scroll,
            now,
            h24,
            week_start,
            selected,
            draft,
            palette,
            rev,
            task_rows,
            more_tasks,
            task_lanes,
            bars,
            lanes: task_lanes + lanes.max(1),
            segs,
        }
    }

    /// Rows in the strip above the hours: tasks, then all-day events.
    pub fn lanes(&self) -> usize {
        self.lanes
    }

    fn geo(&self, size: Size) -> Geo {
        let n = self.days.len();
        Geo {
            w: size.width,
            h: size.height,
            n,
            col_w: ((size.width - GUTTER) / n as f32).max(1.0),
            head: header_height(self.lanes),
            hour_h: self.hour_h,
            scroll: self.scroll,
        }
    }

    fn seg_rect(&self, g: &Geo, s: &Seg) -> Rectangle {
        let inner = g.col_w - 1.0 - COL_PAD;
        let top = g.y_of(s.s);
        let natural = ((s.e - s.s) / 60.0 * g.hour_h - 1.0).max(0.0);
        let room = ((s.grow_limit - s.s) / 60.0 * g.hour_h).max(0.0);
        let h = natural.max(room.min(size::EVENT_MIN_H)).max(1.0);
        Rectangle::new(
            Point::new(g.col_x(s.col) + 1.0 + inner * s.place.left, top),
            Size::new((inner * s.place.width - 2.0).max(1.0), h),
        )
    }

    fn bar_rect(&self, g: &Geo, b: &Bar) -> Rectangle {
        Rectangle::new(
            Point::new(g.col_x(b.c0) + 2.0, self.strip_y(self.task_lanes + b.lane)),
            Size::new(((b.c1 - b.c0 + 1) as f32 * g.col_w - 5.0).max(1.0), 20.0),
        )
    }

    fn strip_y(&self, row: usize) -> f32 {
        DAY_HEAD + 3.0 + row as f32 * LANE
    }

    fn task_rect(&self, g: &Geo, col: usize, row: usize) -> Rectangle {
        Rectangle::new(
            Point::new(g.col_x(col) + 2.0, self.strip_y(row)),
            Size::new((g.col_w - 5.0).max(1.0), 20.0),
        )
    }

    /// "+n more" under the tasks of a day that has too many.
    fn more_rect(&self, g: &Geo, col: usize) -> Option<Rectangle> {
        (self.more_tasks[col] > 0).then(|| self.task_rect(g, col, TASK_ROWS - 1))
    }

    /// Where an occurrence is drawn, relative to the canvas.
    pub fn rect_of(&self, canvas: Size, id: &InstanceId) -> Option<Rectangle> {
        let g = self.geo(canvas);
        self.segs
            .iter()
            .find(|s| self.instances[s.idx].id == *id)
            .map(|s| self.seg_rect(&g, s))
            .or_else(|| {
                self.bars
                    .iter()
                    .find(|b| self.instances[b.idx].id == *id)
                    .map(|b| self.bar_rect(&g, b))
            })
    }

    fn look<'b>(
        &self,
        inst: &'b Instance,
        time: &'b str,
        short: &'b str,
        before: bool,
        after: bool,
    ) -> EventLook<'b> {
        EventLook {
            title: &inst.title,
            time,
            time_short: short,
            location: &inst.location,
            description: &inst.description,
            color: inst.color,
            recurring: inst.recurring,
            continues_before: before,
            continues_after: after,
            ghost: false,
        }
    }

    fn range_text(&self, a: NaiveDateTime, b: NaiveDateTime) -> String {
        format!("{} – {}", fmt_time(a, self.h24), fmt_time(b, self.h24))
    }

    fn is_week_start(&self, i: usize) -> bool {
        self.days.len() > 7 && i > 0 && wd(self.days[i]) == self.week_start
    }

    // -- drawing ----------------------------------------------------------------------

    fn draw_base(&self, f: &mut Frame, g: Geo) {
        let p = self.palette;
        let (surface, sunken) = (c(p.surface), c(p.surface_sunken));
        f.fill_rectangle(Point::ORIGIN, Size::new(g.w, g.h), surface);
        let body = g.body();
        let today_col = self.days.iter().position(|d| *d == self.now.date());

        paint::clip(f, body, |f| {
            for (i, d) in self.days.iter().enumerate() {
                if wd(*d) >= 5 {
                    f.fill_rectangle(
                        Point::new(g.col_x(i), body.y),
                        Size::new(g.col_w, body.height),
                        sunken,
                    );
                }
            }
            // Lines: hours, then half and quarter hours as the height allows.
            let step = if g.hour_h >= 96.0 {
                15
            } else if g.hour_h >= 40.0 {
                30
            } else {
                60
            };
            let first = ((g.scroll / g.hour_h * 60.0) as i64 / step - 1).max(0) * step;
            let mut m = first;
            while m <= 1440 {
                let y = g.y_of(m as f32);
                if y > g.h {
                    break;
                }
                let color = if m % 60 == 0 {
                    c(p.line)
                } else {
                    c(p.line_faint)
                };
                paint::hline(f, GUTTER, g.w, y, color);
                m += step;
            }
            for i in 0..g.n {
                let color = if self.is_week_start(i) {
                    c(p.line_strong)
                } else {
                    c(p.line)
                };
                paint::vline(f, g.col_x(i), body.y, g.h, color);
            }

            // Hour labels in the gutter.
            let label_every = if g.hour_h < 32.0 { 2 } else { 1 };
            let sub: &[i64] = if g.hour_h >= 160.0 {
                &[15, 30, 45]
            } else if g.hour_h >= 96.0 {
                &[30]
            } else {
                &[]
            };
            let muted = c(p.text_muted);
            // The now label sits over the gutter; labels it would cover are left out.
            let now_y = today_col.map(|_| g.y_of(minutes_of(self.now) as f32));
            let covered = |y: f32| now_y.is_some_and(|n| (y - n).abs() < 16.0);
            for hr in 0..24u32 {
                let y = g.y_of(hr as f32 * 60.0);
                if y < body.y - g.hour_h || y > g.h + 8.0 {
                    continue;
                }
                if hr > 0 && hr % label_every == 0 && !covered(y) {
                    paint::text_aligned(
                        f,
                        fmt_hour(hr, self.h24),
                        Point::new(GUTTER - 8.0, y),
                        ts::TIME,
                        muted,
                        Alignment::Right,
                        Vertical::Center,
                    );
                }
                for sm in sub {
                    let ys = g.y_of(hr as f32 * 60.0 + *sm as f32);
                    if covered(ys) {
                        continue;
                    }
                    let st = TextStyle {
                        weight: 400,
                        ..ts::TIME
                    };
                    paint::text_aligned(
                        f,
                        format!(":{sm:02}"),
                        Point::new(GUTTER - 8.0, ys),
                        st,
                        muted,
                        Alignment::Right,
                        Vertical::Center,
                    );
                }
            }

            // Events, back to front. The selected one is lifted onto the top layer, where
            // the text of the events it covers cannot show through it.
            for s in &self.segs {
                if Some(&self.instances[s.idx].id) != self.selected {
                    self.draw_seg(f, &g, s);
                }
            }

            // Now.
            if let Some(i) = today_col {
                let y = g.y_of(minutes_of(self.now) as f32);
                let now = c(p.now);
                f.fill_rectangle(
                    Point::new(g.col_x(i) - 1.0, (y - 1.0).round()),
                    Size::new(g.col_w + 1.0, 2.0),
                    now,
                );
                paint::circle(f, Point::new(g.col_x(i) - 1.0, y), 4.0, now);
                let label = fmt_minutes(minutes_of(self.now), self.h24);
                let st = TextStyle {
                    weight: 700,
                    ..ts::TIME
                };
                let w = paint::text_width(&label, st) + 8.0;
                let r = Rectangle::new(Point::new(GUTTER - 4.0 - w, y - 8.0), Size::new(w, 16.0));
                paint::rrect(f, r, radius::SM, c(p.cal_red_fill));
                paint::rrect_inset(f, r, radius::SM, now, 1.0);
                paint::text_aligned(
                    f,
                    label,
                    Point::new(r.x + w / 2.0, y),
                    st,
                    c(p.text),
                    Alignment::Center,
                    Vertical::Center,
                );
            }
        });

        // The fixed header, over the hours.
        f.fill_rectangle(Point::ORIGIN, Size::new(g.w, g.head), surface);
        for (i, d) in self.days.iter().enumerate() {
            self.draw_day_header(f, &g, i, *d, false);
        }
        let strip = Rectangle::new(
            Point::new(0.0, DAY_HEAD),
            Size::new(g.w, g.head - DAY_HEAD - 1.0),
        );
        paint::text_aligned(
            f,
            "all day",
            Point::new(GUTTER - 8.0, self.strip_y(self.task_lanes) + 2.0),
            ts::CAPTION,
            c(p.text_muted),
            Alignment::Right,
            Vertical::Top,
        );
        if self.task_lanes > 0 {
            paint::text_aligned(
                f,
                "tasks",
                Point::new(GUTTER - 8.0, self.strip_y(0) + 2.0),
                ts::CAPTION,
                c(p.text_muted),
                Alignment::Right,
                Vertical::Top,
            );
        }
        for (i, d) in self.days.iter().enumerate() {
            if wd(*d) >= 5 {
                f.fill_rectangle(
                    Point::new(g.col_x(i), strip.y),
                    Size::new(g.col_w, strip.height),
                    sunken,
                );
            }
            let color = if self.is_week_start(i) {
                c(p.line_strong)
            } else {
                c(p.line)
            };
            paint::vline(f, g.col_x(i), strip.y, strip.y + strip.height, color);
        }
        for t in &self.task_rows {
            let task = &self.tasks[t.idx];
            let time = if task.all_day {
                String::new()
            } else {
                fmt_time(task.start, self.h24)
            };
            paint::task_row(f, p, self.task_rect(&g, t.col, t.row), task, &time);
        }
        for (col, n) in self.more_tasks.iter().enumerate() {
            let Some(r) = self.more_rect(&g, col) else {
                continue;
            };
            let label = format!("+{n} more");
            let label = paint::fit(&label, ts::LABEL, r.width - 8.0, false);
            paint::text(
                f,
                label,
                Point::new(r.x + 4.0, r.y + 2.0),
                ts::LABEL,
                c(p.text),
            );
        }
        for b in &self.bars {
            let inst = &self.instances[b.idx];
            let r = self.bar_rect(&g, b);
            let time = if inst.all_day {
                String::new()
            } else {
                fmt_time(inst.start, self.h24)
            };
            let mut look = self.look(inst, &time, "", b.before, b.after);
            look.recurring = inst.recurring && g.col_w * (b.c1 - b.c0 + 1) as f32 >= 110.0;
            paint::event_chip(f, p, r, &look, true, false);
            if Some(&inst.id) == self.selected {
                paint::outline(f, r, radius::SM, c(p.text), 2.0, 1.0);
            }
        }
        paint::hline(f, 0.0, g.w, g.head - 1.0, c(p.line_strong));

        // Scroll position.
        let body_h = g.h - g.head;
        if g.content_h() > body_h + 0.5 {
            let thumb_h = (body_h * body_h / g.content_h()).max(24.0);
            let t = g.scroll / (g.content_h() - body_h);
            let r = Rectangle::new(
                Point::new(g.w - 6.0, g.head + 2.0 + t * (body_h - thumb_h - 4.0)),
                Size::new(4.0, thumb_h),
            );
            paint::rrect(
                f,
                r,
                2.0,
                Color {
                    a: 0.55,
                    ..c(p.border_control)
                },
            );
        }
    }

    fn draw_seg(&self, f: &mut Frame, g: &Geo, s: &Seg) {
        self.draw_seg_in(f, g, s, self.seg_rect(g, s));
    }

    fn draw_seg_in(&self, f: &mut Frame, g: &Geo, s: &Seg, r: Rectangle) {
        if r.y > g.h || r.y + r.height < g.head {
            return;
        }
        let inst = &self.instances[s.idx];
        let time = self.range_text(inst.start, inst.end);
        let short = fmt_time(inst.start, self.h24);
        paint::event_block(
            f,
            self.palette,
            r,
            &self.look(inst, &time, &short, s.before, s.after),
        );
    }

    fn day_density(&self, g: &Geo) -> u8 {
        if g.col_w >= 76.0 {
            2
        } else if g.col_w >= 40.0 {
            1
        } else {
            0
        }
    }

    /// One day header: weekday over the date; today is a pill, an outline and 700.
    fn draw_day_header(&self, f: &mut Frame, g: &Geo, i: usize, d: NaiveDate, hovered: bool) {
        let p = self.palette;
        let today = d == self.now.date();
        let density = self.day_density(g);
        let cx = g.col_x(i) + g.col_w / 2.0;
        let num = chrono::Datelike::day(&d).to_string();
        let (pill_h, min_w, pad, num_st) = match density {
            2 => (28.0, 32.0, 6.0, ts::DAY_NUMBER),
            1 => (
                26.0,
                26.0,
                3.0,
                TextStyle {
                    size: 16.0,
                    line_height: 20.0,
                    ..ts::DAY_NUMBER
                },
            ),
            _ => (
                22.0,
                22.0,
                2.0,
                TextStyle {
                    size: 13.0,
                    line_height: 16.0,
                    ..ts::DAY_NUMBER
                },
            ),
        };
        let num_st = if today {
            TextStyle {
                weight: 700,
                ..num_st
            }
        } else {
            num_st
        };
        let total = if density == 0 {
            pill_h
        } else {
            16.0 + 2.0 + pill_h
        };
        let top = (DAY_HEAD - total) / 2.0;
        if density > 0 {
            let label = if density == 2 {
                WD_SHORT[wd(d)]
            } else {
                WD_LETTER[wd(d)]
            };
            let st = if today {
                TextStyle {
                    weight: 700,
                    ..ts::LABEL
                }
            } else {
                ts::LABEL
            };
            let color = if today { c(p.text) } else { c(p.text_muted) };
            paint::text_aligned(
                f,
                label,
                Point::new(cx, top),
                st,
                color,
                Alignment::Center,
                Vertical::Top,
            );
        }
        let pill_y = top + total - pill_h;
        let w = (paint::text_width(&num, num_st) + 2.0 * pad).max(min_w);
        let r = Rectangle::new(Point::new(cx - w / 2.0, pill_y), Size::new(w, pill_h));
        if today {
            paint::rrect(f, r, radius::FULL.min(pill_h / 2.0), c(p.today_fill));
            paint::rrect_inset(f, r, pill_h / 2.0, c(p.cal_green_mark), 1.0);
        } else if hovered {
            paint::rrect(f, r, pill_h / 2.0, c(p.fill_hover));
        }
        paint::text_aligned(
            f,
            num,
            Point::new(cx, pill_y + pill_h / 2.0),
            num_st,
            c(p.text),
            Alignment::Center,
            Vertical::Center,
        );
    }

    fn draw_over(&self, f: &mut Frame, state: &GridState, g: Geo) {
        let p = self.palette;
        let body = g.body();
        let preview = state.preview.as_ref();

        // The selected event, lifted. Shapes here are not clipped (see `paint::clip`), so
        // they are cut to the body by hand.
        paint::clip(f, body, |f| {
            for s in self
                .segs
                .iter()
                .filter(|s| Some(&self.instances[s.idx].id) == self.selected)
            {
                let full = self.seg_rect(&g, s);
                let Some(r) = full.intersection(&body) else {
                    continue;
                };
                paint::shadow(f, r, radius::SM, shadow_pop(!crate::style::is_light(p)));
                self.draw_seg_in(f, &g, s, r);
                paint::outline(f, r, radius::SM, c(p.text), 2.0, 1.0);
            }
        });

        if preview.is_none() {
            match &state.hover {
                Some(Target::Header(i)) => self.draw_day_header(f, &g, *i, self.days[*i], true),
                Some(Target::Event(id) | Target::Handle(id, _)) => {
                    paint::clip(f, body, |f| {
                        for s in self.segs.iter().filter(|s| self.instances[s.idx].id == *id) {
                            let Some(r) = self.seg_rect(&g, s).intersection(&body) else {
                                continue;
                            };
                            let radius = Radius {
                                top_left: if s.before { 0.0 } else { radius::SM },
                                top_right: if s.before { 0.0 } else { radius::SM },
                                bottom_right: if s.after { 0.0 } else { radius::SM },
                                bottom_left: if s.after { 0.0 } else { radius::SM },
                            };
                            paint::rrect_inset(
                                f,
                                r,
                                radius,
                                c(self.instances[s.idx].color.mark(p)),
                                1.0,
                            );
                        }
                    });
                }
                Some(Target::Tick(id) | Target::Task(id)) => {
                    for t in self
                        .task_rows
                        .iter()
                        .filter(|t| self.tasks[t.idx].id == *id)
                    {
                        paint::rrect(
                            f,
                            self.task_rect(&g, t.col, t.row),
                            radius::SM,
                            crate::style::with_alpha(p.text, 0.08),
                        );
                    }
                }
                Some(Target::MoreTasks(col)) => {
                    if let Some(r) = self.more_rect(&g, *col) {
                        paint::rrect(f, r, radius::SM, crate::style::with_alpha(p.text, 0.08));
                    }
                }
                Some(Target::Chip(id)) => {
                    for b in self.bars.iter().filter(|b| self.instances[b.idx].id == *id) {
                        let r = self.bar_rect(&g, b);
                        paint::rrect_inset(
                            f,
                            r,
                            radius::SM,
                            c(self.instances[b.idx].color.mark(p)),
                            1.0,
                        );
                    }
                }
                _ => {}
            }
        }

        // The drag: the original at 35%, and the moving copy lifted.
        let ghost: Option<(
            NaiveDateTime,
            NaiveDateTime,
            Option<&Instance>,
            String,
            bool,
        )> = match preview {
            Some(pv) => Some((
                pv.start,
                pv.end,
                pv.inst.map(|i| &self.instances[i]),
                String::new(),
                false,
            )),
            None => self
                .draft
                .as_ref()
                .map(|d| (d.start, d.end, None, d.title.clone(), d.all_day)),
        };
        let Some((start, end, inst, title, all_day)) = ghost else {
            return;
        };
        if let Some(src) = inst {
            paint::clip(f, body, |f| {
                for s in self
                    .segs
                    .iter()
                    .filter(|s| self.instances[s.idx].id == src.id)
                {
                    let ground = if wd(self.days[s.col]) >= 5 {
                        c(p.surface_sunken)
                    } else {
                        c(p.surface)
                    };
                    if let Some(r) = self.seg_rect(&g, s).intersection(&body) {
                        paint::veil(f, r, ground);
                    }
                }
            });
        }
        let title = match inst {
            Some(i) => i.title.clone(),
            None if title.trim().is_empty() => "New event".to_string(),
            None => title,
        };
        if all_day {
            let c0 = day_diff(self.days[0], start.date()).clamp(0, g.n as i64 - 1) as usize;
            let span = day_diff(start.date(), end.date()).clamp(1, g.n as i64) as usize;
            let r = Rectangle::new(
                Point::new(g.col_x(c0) + 2.0, self.strip_y(self.task_lanes)),
                Size::new(
                    (span as f32 * g.col_w - 5.0).min(g.w - g.col_x(c0) - 3.0),
                    20.0,
                ),
            );
            let look = EventLook {
                title: &title,
                time: "",
                time_short: "",
                location: "",
                description: "",
                color: crate::colors::Tint::Named(crate::theme::CalColor::Green),
                recurring: false,
                continues_before: false,
                continues_after: false,
                ghost: true,
            };
            paint::event_chip(f, p, r, &look, true, false);
            return;
        }
        let time = self.range_text(start, end);
        let short = fmt_time(start, self.h24);
        paint::clip(f, body, |f| {
            for (i, d) in self.days.iter().enumerate() {
                let (d0, d1) = (start_of_day(*d), start_of_day(add_days(*d, 1)));
                if !(start < d1 && end > d0) {
                    continue;
                }
                let s = if start < d0 {
                    0.0
                } else {
                    minutes_of(start) as f32
                };
                let e = if end >= d1 {
                    1440.0
                } else {
                    minutes_of(end) as f32
                };
                let h = ((e - s) / 60.0 * g.hour_h).max(size::EVENT_MIN_H);
                let r = Rectangle::new(
                    Point::new(g.col_x(i) + 1.0, g.y_of(s)),
                    Size::new(g.col_w - 1.0 - COL_PAD, h),
                );
                let Some(r) = r.intersection(&body) else {
                    continue;
                };
                let look = EventLook {
                    title: &title,
                    time: &time,
                    time_short: &short,
                    location: "",
                    description: "",
                    color: inst
                        .map(|i| i.color)
                        .unwrap_or(crate::colors::Tint::Named(crate::theme::CalColor::Green)),
                    recurring: false,
                    continues_before: start < d0,
                    continues_after: false,
                    ghost: inst.is_none(),
                };
                if inst.is_some() {
                    paint::shadow(
                        f,
                        r,
                        radius::SM,
                        crate::style::shadow_pop(!crate::style::is_light(p)),
                    );
                }
                paint::event_block(f, p, r, &look);
            }
        });
    }

    // -- pointer ----------------------------------------------------------------------

    fn hit(&self, g: &Geo, pt: Point) -> Target {
        if pt.y < DAY_HEAD {
            return if pt.x >= GUTTER {
                Target::Header(g.col_at(pt.x))
            } else {
                Target::Nothing
            };
        }
        if pt.y < g.head - 1.0 {
            if pt.x < GUTTER {
                return Target::Nothing;
            }
            for t in &self.task_rows {
                let r = self.task_rect(g, t.col, t.row);
                if r.contains(pt) {
                    let id = self.tasks[t.idx].id.clone();
                    return if pt.x < r.x + paint::TICK_W {
                        Target::Tick(id)
                    } else {
                        Target::Task(id)
                    };
                }
            }
            let col = g.col_at(pt.x);
            if self.more_rect(g, col).is_some_and(|r| r.contains(pt)) {
                return Target::MoreTasks(col);
            }
            for b in self.bars.iter().rev() {
                if self.bar_rect(g, b).contains(pt) {
                    return Target::Chip(self.instances[b.idx].id.clone());
                }
            }
            return Target::Strip(col);
        }
        if pt.x >= g.w - 9.0 && g.content_h() > g.h - g.head {
            return Target::Scrollbar;
        }
        if pt.x < GUTTER {
            return Target::Nothing;
        }
        // Resize handles sit above every event.
        for s in self.segs.iter().rev() {
            let r = self.seg_rect(g, s);
            if (s.e - s.s) / 60.0 * g.hour_h < 20.0 || pt.x < r.x || pt.x > r.x + r.width {
                continue;
            }
            let id = &self.instances[s.idx].id;
            let top = g.y_of(s.s);
            let bottom = g.y_of(s.e);
            if !s.before && pt.y >= top - 2.0 && pt.y < top + 5.0 {
                return Target::Handle(id.clone(), Edge::Start);
            }
            if !s.after && pt.y >= bottom - 5.0 && pt.y < bottom + 2.0 {
                return Target::Handle(id.clone(), Edge::End);
            }
        }
        let selected = self
            .segs
            .iter()
            .filter(|s| Some(&self.instances[s.idx].id) == self.selected);
        for s in selected.chain(self.segs.iter().rev()) {
            if self.seg_rect(g, s).contains(pt) {
                return Target::Event(self.instances[s.idx].id.clone());
            }
        }
        Target::Empty(g.col_at(pt.x))
    }

    fn instance_index(&self, id: &InstanceId) -> Option<usize> {
        self.instances.iter().position(|i| i.id == *id)
    }

    fn window_rect(
        &self,
        g: &Geo,
        bounds: Rectangle,
        id: &InstanceId,
        at: Point,
    ) -> Option<Rectangle> {
        // The segment under the pointer, else the first.
        let r = self
            .segs
            .iter()
            .filter(|s| self.instances[s.idx].id == *id)
            .map(|s| self.seg_rect(g, s))
            .find(|r| r.contains(at))
            .or_else(|| self.rect_of(Size::new(g.w, g.h), id))?;
        Some(Rectangle::new(
            Point::new(r.x + bounds.x, r.y + bounds.y),
            r.size(),
        ))
    }

    fn preview_at(&self, g: &Geo, press: &Press, pt: Point) -> Option<Preview> {
        let snap = snap_minutes(g.hour_h);
        let col = g.col_at(pt.x);
        let raw = g.minutes_at(pt.y);
        let snapped = ((raw / snap as f32).round() as i64 * snap).clamp(0, 1440);
        let day = self.days[col];
        let snap_d = chrono::Duration::minutes(snap);
        match &press.target {
            Target::Empty(_) => {
                let a = at_minutes(self.days[press.col], press.snapped);
                let b = at_minutes(day, snapped);
                let (start, mut end) = if a <= b { (a, b) } else { (b, a) };
                if start == end {
                    end = start + snap_d;
                }
                Some(Preview {
                    mode: Mode::Create,
                    inst: None,
                    start,
                    end,
                })
            }
            Target::Event(id) => {
                let idx = self.instance_index(id)?;
                let inst = &self.instances[idx];
                let len = inst.end - inst.start;
                let m = ((raw - press.grab) / snap as f32).round() as i64 * snap;
                let start = at_minutes(day, m);
                Some(Preview {
                    mode: Mode::Move,
                    inst: Some(idx),
                    start,
                    end: start + len,
                })
            }
            Target::Handle(id, edge) => {
                let idx = self.instance_index(id)?;
                let inst = &self.instances[idx];
                let at = at_minutes(day, snapped);
                let (start, end) = match edge {
                    Edge::End => (
                        inst.start,
                        if at <= inst.start {
                            inst.start + snap_d
                        } else {
                            at
                        },
                    ),
                    Edge::Start => (
                        if at >= inst.end {
                            inst.end - snap_d
                        } else {
                            at
                        },
                        inst.end,
                    ),
                };
                Some(Preview {
                    mode: if *edge == Edge::End {
                        Mode::End
                    } else {
                        Mode::Start
                    },
                    inst: Some(idx),
                    start,
                    end,
                })
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Target {
    #[default]
    Nothing,
    Header(usize),
    Strip(usize),
    Chip(InstanceId),
    /// A task's box, and the rest of its row.
    Tick(InstanceId),
    Task(InstanceId),
    MoreTasks(usize),
    Empty(usize),
    Event(InstanceId),
    Handle(InstanceId, Edge),
    Scrollbar,
}

impl Target {
    /// What counts as "the same thing" for a double-press.
    fn same(&self, other: &Target) -> bool {
        match (self, other) {
            (
                Target::Event(a) | Target::Handle(a, _) | Target::Chip(a),
                Target::Event(b) | Target::Handle(b, _) | Target::Chip(b),
            ) => a == b,
            (Target::Empty(_), Target::Empty(_)) => true,
            (Target::Strip(a), Target::Strip(b)) | (Target::Header(a), Target::Header(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Create,
    Move,
    Start,
    End,
}

#[derive(Debug)]
struct Preview {
    mode: Mode,
    inst: Option<usize>,
    start: NaiveDateTime,
    end: NaiveDateTime,
}

#[derive(Debug)]
struct Press {
    at: Point,
    target: Target,
    col: usize,
    raw: f32,
    snapped: i64,
    /// Minutes between the pointer and the start of the event pressed.
    grab: f32,
    /// Scrollbar: offset of the pointer from the thumb's top.
    thumb_grab: f32,
    moved: bool,
}

#[derive(Default)]
pub struct GridState {
    press: Option<Press>,
    preview: Option<Preview>,
    last_up: Option<(Instant, Target, Point)>,
    hover: Option<Target>,
    modifiers: keyboard::Modifiers,
    day_acc: f32,
}

/// Wheel delta as the browser reports it: px, positive when scrolling towards later.
fn wheel_dy(delta: mouse::ScrollDelta) -> (f32, f32) {
    match delta {
        mouse::ScrollDelta::Lines { x, y } => (-x * 60.0, -y * 60.0),
        mouse::ScrollDelta::Pixels { x, y } => (-x, -y),
    }
}

/// The grid's lower layer: everything but what follows the pointer, drawn once per change.
pub struct Base<'a>(pub Rc<TimeGrid<'a>>);

#[derive(Default)]
pub struct BaseState {
    cache: Cache,
    rev: Cell<u64>,
}

impl Program<GridMsg> for Base<'_> {
    type State = BaseState;

    fn draw(
        &self,
        state: &BaseState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        if state.rev.get() != self.0.rev {
            state.cache.clear();
            state.rev.set(self.0.rev);
        }
        let g = self.0.geo(bounds.size());
        vec![
            state
                .cache
                .draw(renderer, bounds.size(), |f| self.0.draw_base(f, g)),
        ]
    }
}

/// The grid's upper layer, a layer of its own so it covers the text below: the selected
/// event, hover, drags. It takes the pointer for both.
pub struct Top<'a>(pub Rc<TimeGrid<'a>>);

impl<'a> std::ops::Deref for Top<'a> {
    type Target = TimeGrid<'a>;
    fn deref(&self) -> &TimeGrid<'a> {
        &self.0
    }
}

impl Program<GridMsg> for Top<'_> {
    type State = GridState;

    fn update(
        &self,
        state: &mut GridState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<GridMsg>> {
        let g = self.geo(bounds.size());
        let local = |p: Point| Point::new(p.x - bounds.x, p.y - bounds.y);
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => {
                state.modifiers = *m;
                None
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) if state.press.is_some() => {
                // Esc during a drag puts the event back.
                state.press = None;
                state.preview = None;
                Some(canvas::Action::request_redraw().and_capture())
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let pos = cursor.position_in(bounds)?;
                let (dx, dy) = wheel_dy(*delta);
                let m = state.modifiers;
                if m.control() || m.logo() {
                    if m.shift() {
                        state.day_acc += if dy != 0.0 { dy } else { dx };
                        if state.day_acc.abs() < 40.0 {
                            return Some(canvas::Action::capture());
                        }
                        let dir = if state.day_acc > 0.0 { 1 } else { -1 };
                        state.day_acc = 0.0;
                        let x = (pos.x - GUTTER).clamp(0.0, g.w - GUTTER - 1.0);
                        let day = self.days[g.col_at(pos.x.max(GUTTER))];
                        return Some(
                            canvas::Action::publish(GridMsg::DayZoom {
                                dir,
                                day,
                                frac: x / (g.w - GUTTER),
                            })
                            .and_capture(),
                        );
                    }
                    let anchor = (pos.y - g.head).max(0.0);
                    return Some(
                        canvas::Action::publish(GridMsg::HourZoom { dy, anchor }).and_capture(),
                    );
                }
                Some(canvas::Action::publish(GridMsg::Scroll(dy)).and_capture())
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pt = cursor.position_in(bounds)?;
                let target = self.hit(&g, pt);
                let col = g.col_at(pt.x);
                let raw = g.minutes_at(pt.y);
                let snap = snap_minutes(g.hour_h);
                let grab = match &target {
                    Target::Event(id) => self.instance_index(id).map_or(0.0, |i| {
                        let s = self.instances[i].start;
                        raw - (day_diff(self.days[col], s.date()) * 1440 + minutes_of(s)) as f32
                    }),
                    _ => 0.0,
                };
                let body_h = g.h - g.head;
                let thumb_h = (body_h * body_h / g.content_h()).max(24.0);
                let thumb_y = g.head
                    + 2.0
                    + g.scroll / (g.content_h() - body_h).max(1.0) * (body_h - thumb_h - 4.0);
                let thumb_grab = if (thumb_y..thumb_y + thumb_h).contains(&pt.y) {
                    pt.y - thumb_y
                } else {
                    thumb_h / 2.0
                };
                state.press = Some(Press {
                    at: pt,
                    target: target.clone(),
                    col,
                    raw,
                    snapped: ((raw / snap as f32).round() as i64 * snap).clamp(0, 1440),
                    grab,
                    thumb_grab,
                    moved: false,
                });
                if target == Target::Scrollbar {
                    let y = pt.y - thumb_grab - g.head - 2.0;
                    let to = y / (body_h - thumb_h - 4.0).max(1.0) * (g.content_h() - body_h);
                    return Some(canvas::Action::publish(GridMsg::ScrollTo(to)).and_capture());
                }
                Some(canvas::Action::capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let Some(press) = state.press.as_mut() else {
                    let hover = cursor.position_in(bounds).map(|p| self.hit(&g, p));
                    if hover != state.hover {
                        state.hover = hover;
                        return Some(canvas::Action::request_redraw());
                    }
                    return None;
                };
                let pt = local(cursor.position()?);
                if !press.moved && pt.distance(press.at) < DRAG_START {
                    return None;
                }
                press.moved = true;
                if press.target == Target::Scrollbar {
                    let body_h = g.h - g.head;
                    let thumb_h = (body_h * body_h / g.content_h()).max(24.0);
                    let y = pt.y - press.thumb_grab - g.head - 2.0;
                    let to = y / (body_h - thumb_h - 4.0).max(1.0) * (g.content_h() - body_h);
                    return Some(canvas::Action::publish(GridMsg::ScrollTo(to)).and_capture());
                }
                state.preview = self.preview_at(&g, press, pt);
                Some(canvas::Action::request_redraw().and_capture())
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let press = state.press.take()?;
                let preview = state.preview.take();
                let pt = cursor.position().map(local).unwrap_or(press.at);
                if press.moved {
                    let pv = preview?;
                    let msg = match pv.mode {
                        Mode::Create => GridMsg::Create {
                            start: pv.start,
                            end: pv.end,
                            all_day: false,
                        },
                        _ => {
                            let inst = &self.instances[pv.inst?];
                            if pv.start == inst.start && pv.end == inst.end {
                                return Some(canvas::Action::request_redraw());
                            }
                            GridMsg::Change {
                                id: inst.id.clone(),
                                start: pv.start,
                                end: pv.end,
                            }
                        }
                    };
                    return Some(canvas::Action::publish(msg).and_capture());
                }
                let now = Instant::now();
                let twice = state.last_up.as_ref().is_some_and(|(t, target, at)| {
                    now.duration_since(*t) < Duration::from_millis(DOUBLE_MS)
                        && target.same(&press.target)
                        && at.distance(pt) < DOUBLE_PX
                });
                state.last_up = if twice {
                    None
                } else {
                    Some((now, press.target.clone(), pt))
                };
                let msg = match (&press.target, twice) {
                    (Target::Event(id) | Target::Handle(id, _) | Target::Chip(id), true) => {
                        GridMsg::Open(id.clone())
                    }
                    (Target::Event(id) | Target::Handle(id, _), false) => {
                        GridMsg::Select(Some(id.clone()), self.window_rect(&g, bounds, id, pt))
                    }
                    (Target::Chip(id), false) => {
                        let r = self
                            .bars
                            .iter()
                            .find(|b| self.instances[b.idx].id == *id)
                            .map(|b| {
                                let r = self.bar_rect(&g, b);
                                Rectangle::new(Point::new(r.x + bounds.x, r.y + bounds.y), r.size())
                            });
                        GridMsg::Select(Some(id.clone()), r)
                    }
                    (Target::Empty(col), true) => {
                        let start =
                            at_minutes(self.days[*col], (press.raw / 30.0).floor() as i64 * 30);
                        GridMsg::Create {
                            start,
                            end: start + chrono::Duration::minutes(60),
                            all_day: false,
                        }
                    }
                    (Target::Strip(col), true) => {
                        let d = self.days[*col];
                        GridMsg::Create {
                            start: start_of_day(d),
                            end: start_of_day(add_days(d, 1)),
                            all_day: true,
                        }
                    }
                    (Target::Empty(_) | Target::Strip(_), false) => GridMsg::Select(None, None),
                    (Target::Tick(id), _) => {
                        let task = self.tasks.iter().find(|t| t.id == *id)?;
                        let done = task.task.as_ref().is_some_and(|t| t.is_done());
                        GridMsg::TaskDone(id.clone(), !done)
                    }
                    (Target::Task(id), _) => GridMsg::OpenTask(id.clone()),
                    (Target::MoreTasks(_), _) => GridMsg::MoreTasks,
                    (Target::Header(col), _) => GridMsg::DayClick(self.days[*col]),
                    _ => return Some(canvas::Action::request_redraw()),
                };
                Some(canvas::Action::publish(msg).and_capture())
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                state.hover = None;
                Some(canvas::Action::request_redraw())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &GridState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let g = self.geo(bounds.size());
        let mut over = Frame::new(renderer, bounds.size());
        self.draw_over(&mut over, state, g);
        vec![over.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &GridState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if let Some(pv) = &state.preview {
            return match pv.mode {
                Mode::Move => mouse::Interaction::Grabbing,
                _ => mouse::Interaction::ResizingVertically,
            };
        }
        if cursor.position_in(bounds).is_none() {
            return mouse::Interaction::default();
        }
        match &state.hover {
            Some(Target::Handle(..)) => mouse::Interaction::ResizingVertically,
            Some(
                Target::Event(_)
                | Target::Chip(_)
                | Target::Header(_)
                | Target::Tick(_)
                | Target::Task(_)
                | Target::MoreTasks(_),
            ) => mouse::Interaction::Pointer,
            _ => mouse::Interaction::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::Tint;
    use crate::theme::{CalColor, ThemeId};
    use chrono::{NaiveDate, NaiveTime};

    fn event(id: &str, day: NaiveDate, from: (u32, u32), to: (u32, u32)) -> Instance {
        let at = |(h, m)| NaiveDateTime::new(day, NaiveTime::from_hms_opt(h, m, 0).unwrap());
        Instance {
            id: InstanceId {
                entry: id.to_string(),
                rid: None,
            },
            rid: None,
            calendar: "personal".to_string(),
            color: Tint::Named(CalColor::Green),
            title: id.to_string(),
            location: String::new(),
            description: String::new(),
            start: at(from),
            end: at(to),
            all_day: false,
            recurring: false,
            changed: false,
            rule_text: None,
            alarms: Vec::new(),
            task: None,
        }
    }

    fn rect(grid: &TimeGrid, inst: &Instance) -> Rectangle {
        grid.rect_of(Size::new(800.0, 800.0), &inst.id).unwrap()
    }

    fn grid<'a>(days: &'a [NaiveDate], instances: &'a [Instance], hour_h: f32) -> TimeGrid<'a> {
        grid_with(days, instances, &[], hour_h)
    }

    fn grid_with<'a>(
        days: &'a [NaiveDate],
        instances: &'a [Instance],
        tasks: &'a [Instance],
        hour_h: f32,
    ) -> TimeGrid<'a> {
        TimeGrid::new(
            days,
            instances,
            tasks,
            hour_h,
            0.0,
            NaiveDateTime::new(days[0], NaiveTime::MIN),
            true,
            0,
            None,
            None,
            ThemeId::Dark.palette(),
            0,
        )
    }

    fn task(id: &str, day: NaiveDate, done: bool) -> Instance {
        Instance {
            all_day: true,
            task: Some(crate::store::Task {
                due: Some(start_of_day(day)),
                status: if done {
                    icedcal_core::TodoStatus::Completed
                } else {
                    icedcal_core::TodoStatus::NeedsAction
                },
                completed: None,
                priority: None,
            }),
            ..event(id, day, (0, 0), (0, 0))
        }
    }

    #[test]
    fn tasks_sit_above_all_day_events() {
        let day = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let days = [day, add_days(day, 1)];
        let mut holiday = event("holiday", day, (0, 0), (0, 0));
        holiday.all_day = true;
        holiday.end = start_of_day(add_days(day, 2));
        let events = [holiday];
        let tasks = [task("a", days[1], false), task("b", days[1], true)];
        let grid = grid_with(&days, &events, &tasks, size::HOUR_H_DEFAULT);
        assert_eq!(grid.lanes(), 3);
        let g = grid.geo(Size::new(800.0, 800.0));
        let (a, b) = (grid.task_rect(&g, 1, 0), grid.task_rect(&g, 1, 1));
        assert!(b.y + b.height <= rect(&grid, &events[0]).y);

        let at = |r: Rectangle, dx: f32| Point::new(r.x + dx, r.y + 10.0);
        assert_eq!(grid.hit(&g, at(a, 8.0)), Target::Tick(tasks[0].id.clone()));
        assert_eq!(grid.hit(&g, at(b, 60.0)), Target::Task(tasks[1].id.clone()));
        assert_eq!(
            grid.hit(&g, at(grid.task_rect(&g, 0, 0), 8.0)),
            Target::Strip(0)
        );
    }

    #[test]
    fn too_many_tasks_collapse_finished_ones_first() {
        let day = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let days = [day];
        // Titles sort the finished ones to the front.
        let tasks: Vec<Instance> = (0..9).map(|i| task(&format!("t{i}"), day, i < 5)).collect();
        let grid = grid_with(&days, &[], &tasks, size::HOUR_H_DEFAULT);
        assert_eq!(grid.lanes(), TASK_ROWS + 1);
        assert_eq!(grid.more_tasks, [4]);
        let shown: Vec<usize> = grid.task_rows.iter().map(|t| t.idx).collect();
        assert_eq!(shown, [0, 5, 6, 7, 8]);
        let g = grid.geo(Size::new(800.0, 800.0));
        let r = grid.more_rect(&g, 0).unwrap();
        assert_eq!(
            grid.hit(&g, Point::new(r.x + 8.0, r.y + 8.0)),
            Target::MoreTasks(0)
        );
    }

    #[test]
    fn short_event_does_not_push_next_into_another_column() {
        let day = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let days = [day];
        let instances = [
            event("short", day, (7, 0), (7, 14)),
            event("next", day, (7, 15), (8, 0)),
        ];
        let grid = grid(&days, &instances, size::HOUR_H_DEFAULT);
        let short = rect(&grid, &instances[0]);
        let next = rect(&grid, &instances[1]);
        assert_eq!(short.x, next.x);
        assert_eq!(short.width, next.width);
        assert!(short.y + short.height <= next.y);
    }

    #[test]
    fn short_event_stays_readable_at_ninety_percent_zoom() {
        let day = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let days = [day];
        let instances = [
            event("short", day, (7, 0), (7, 14)),
            event("next", day, (7, 15), (8, 0)),
        ];
        let grid = grid(&days, &instances, 44.0);
        let short = rect(&grid, &instances[0]);
        let next = rect(&grid, &instances[1]);
        assert!((short.height - 11.0).abs() < 1e-4);
        assert!(short.y + short.height <= next.y);
    }

    #[test]
    fn short_event_grows_only_into_free_space_below() {
        let day = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let days = [day];
        let alone = [event("alone", day, (7, 0), (7, 5))];
        let grid_alone = grid(&days, &alone, size::HOUR_H_DEFAULT);
        assert_eq!(rect(&grid_alone, &alone[0]).height, size::EVENT_MIN_H);

        let pair = [
            event("short", day, (7, 0), (7, 5)),
            event("next", day, (7, 6), (8, 0)),
        ];
        let grid_pair = grid(&days, &pair, size::HOUR_H_DEFAULT);
        let short = rect(&grid_pair, &pair[0]);
        let next = rect(&grid_pair, &pair[1]);
        assert!(short.height < size::EVENT_MIN_H);
        assert!(short.y + short.height <= next.y);
    }
}
