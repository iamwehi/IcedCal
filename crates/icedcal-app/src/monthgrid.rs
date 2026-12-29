//! The month grid: whole weeks as rows, seven days across. Tasks come first, then all-day and
//! day-spanning events as bars; timed events are one-line entries. What does not fit collapses
//! into "+n more", which opens that day.

use std::cell::Cell;
use std::time::{Duration, Instant};

use chrono::{Datelike, NaiveDate, NaiveDateTime};
use iced::advanced::text::Alignment;
use iced::alignment::Vertical;
use iced::widget::canvas::{self, Cache, Event, Frame, Geometry, Program};
use iced::{Point, Rectangle, Renderer, Size, Theme, mouse};

use crate::dates::{
    MON_SHORT, WD_SHORT, add_days, day_diff, first_of_month, fmt_time, iso_week, start_of_day,
    start_of_week, wd,
};
use crate::layout::pack_lanes;
use crate::paint::{self, EventLook};
use crate::store::{Instance, InstanceId};
use crate::style::c;
use crate::theme::{Palette, TextStyle, radius, text as ts};
use crate::timegrid::GridMsg;

const HEAD: f32 = 28.0;
const CELL_HEAD: f32 = 30.0;
const LANE: f32 = 22.0;

struct Item {
    /// Into the tasks if `task`, else into the events.
    idx: usize,
    task: bool,
    bar: bool,
    c0: usize,
    c1: usize,
    lane: usize,
    before: bool,
    after: bool,
}

struct Row {
    w0: NaiveDate,
    shown: Vec<Item>,
    hidden: [usize; 7],
}

pub struct MonthGrid<'a> {
    pub month: NaiveDate,
    pub instances: &'a [Instance],
    pub tasks: &'a [Instance],
    pub now: NaiveDateTime,
    pub h24: bool,
    pub week_start: usize,
    pub selected: Option<&'a InstanceId>,
    pub palette: &'static Palette,
    pub rev: u64,
}

#[derive(Clone, Copy)]
struct Geo {
    w: f32,
    rows: usize,
    col_w: f32,
    row_h: f32,
    max_lanes: usize,
}

impl Geo {
    fn cell(&self, r: usize, col: usize) -> Rectangle {
        Rectangle::new(
            Point::new(col as f32 * self.col_w, HEAD + r as f32 * self.row_h),
            Size::new(self.col_w, self.row_h),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Nothing,
    Chip(InstanceId),
    /// A task's box, and the rest of its row.
    Tick(InstanceId),
    Task(InstanceId),
    Number(NaiveDate),
    More(NaiveDate),
    Cell(NaiveDate),
}

#[derive(Default)]
pub struct MonthState {
    cache: Cache,
    rev: Cell<u64>,
    hover: Option<Target>,
    last_up: Option<(Instant, Target, Point)>,
}

impl<'a> MonthGrid<'a> {
    fn inst(&self, it: &Item) -> &'a Instance {
        if it.task {
            &self.tasks[it.idx]
        } else {
            &self.instances[it.idx]
        }
    }

    pub fn grid_start(&self) -> NaiveDate {
        start_of_week(first_of_month(self.month), self.week_start)
    }

    pub fn row_count(&self) -> usize {
        let first = first_of_month(self.month);
        let last = add_days(crate::dates::add_months(first, 1), -1);
        ((day_diff(self.grid_start(), last) + 1) as f32 / 7.0).ceil() as usize
    }

    fn geo(&self, size: Size) -> Geo {
        let rows = self.row_count();
        let row_h = (size.height - HEAD) / rows as f32;
        Geo {
            w: size.width,
            rows,
            col_w: size.width / 7.0,
            row_h,
            max_lanes: (((row_h - CELL_HEAD - 2.0) / LANE).floor() as usize).max(1),
        }
    }

    fn rows(&self, g: &Geo) -> Vec<Row> {
        let start = self.grid_start();
        (0..g.rows)
            .map(|r| {
                let w0 = add_days(start, r as i64 * 7);
                let w1 = add_days(w0, 7);
                let (w0t, w1t) = (start_of_day(w0), start_of_day(w1));
                let mut items: Vec<Item> = Vec::new();
                for (idx, inst) in self.instances.iter().enumerate() {
                    if inst.start >= w1t || (inst.end <= w0t && inst.end != inst.start) {
                        continue;
                    }
                    let last = inst.last_day();
                    let bar = inst.all_day || inst.start.date() != last;
                    items.push(Item {
                        idx,
                        task: false,
                        bar,
                        c0: day_diff(w0, inst.start.date()).clamp(0, 6) as usize,
                        c1: day_diff(w0, last).clamp(0, 6) as usize,
                        lane: 0,
                        before: inst.start < w0t,
                        after: last >= w1,
                    });
                }
                items.sort_by(|a, b| {
                    b.bar
                        .cmp(&a.bar)
                        .then(a.c0.cmp(&b.c0))
                        .then(b.c1.cmp(&a.c1))
                        .then(
                            self.instances[a.idx]
                                .start
                                .cmp(&self.instances[b.idx].start),
                        )
                });
                // Tasks are packed first, so they take the top of their day.
                let tasks = (0..7).flat_map(|col| {
                    crate::tasks::on_day(self.tasks, add_days(w0, col as i64))
                        .into_iter()
                        .map(move |idx| Item {
                            idx,
                            task: true,
                            bar: false,
                            c0: col,
                            c1: col,
                            lane: 0,
                            before: false,
                            after: false,
                        })
                });
                items.splice(0..0, tasks);
                let (lanes, _) =
                    pack_lanes(&items.iter().map(|i| (i.c0, i.c1)).collect::<Vec<_>>());
                let mut over = [false; 7];
                for (it, &l) in items.iter_mut().zip(&lanes) {
                    it.lane = l;
                    if l >= g.max_lanes {
                        for o in &mut over[it.c0..=it.c1] {
                            *o = true;
                        }
                    }
                }
                let mut hidden = [0usize; 7];
                let mut shown = Vec::new();
                for it in items {
                    let vis = if it.lane < g.max_lanes - 1 {
                        true
                    } else if it.lane == g.max_lanes - 1 {
                        !(it.c0..=it.c1).any(|c| over[c])
                    } else {
                        false
                    };
                    if vis {
                        shown.push(it);
                    } else {
                        for h in &mut hidden[it.c0..=it.c1] {
                            *h += 1;
                        }
                    }
                }
                Row { w0, shown, hidden }
            })
            .collect()
    }

    fn chip_rect(&self, g: &Geo, r: usize, it: &Item) -> Rectangle {
        let cell = g.cell(r, it.c0);
        Rectangle::new(
            Point::new(cell.x + 3.0, cell.y + CELL_HEAD + it.lane as f32 * LANE),
            Size::new((it.c1 - it.c0 + 1) as f32 * g.col_w - 7.0, 20.0),
        )
    }

    fn number_rect(&self, g: &Geo, r: usize, col: usize, d: NaiveDate) -> Rectangle {
        let cell = g.cell(r, col);
        let label = self.number_label(d);
        let w = (paint::text_width(&label, self.number_style(d)) + 12.0).max(24.0);
        Rectangle::new(Point::new(cell.x + 4.0, cell.y + 4.0), Size::new(w, 22.0))
    }

    fn more_rect(&self, g: &Geo, r: usize, col: usize, n: usize) -> Rectangle {
        let cell = g.cell(r, col);
        let w = paint::text_width(&format!("+{n} more"), ts::LABEL) + 12.0;
        Rectangle::new(
            Point::new(
                cell.x + 3.0,
                cell.y + CELL_HEAD + (g.max_lanes - 1) as f32 * LANE,
            ),
            Size::new(w, 20.0),
        )
    }

    fn number_label(&self, d: NaiveDate) -> String {
        if d.day() == 1 {
            format!("1 {}", MON_SHORT[d.month0() as usize])
        } else {
            d.day().to_string()
        }
    }

    fn number_style(&self, d: NaiveDate) -> TextStyle {
        let base = TextStyle {
            size: 13.0,
            line_height: 16.0,
            weight: 600,
            mono: false,
            letter_spacing_em: 0.0,
        };
        if d == self.now.date() {
            TextStyle {
                weight: 700,
                ..base
            }
        } else if d.month() != self.month.month() {
            TextStyle {
                weight: 400,
                ..base
            }
        } else {
            base
        }
    }

    fn draw_base(&self, f: &mut Frame, g: Geo, rows: &[Row]) {
        let p = self.palette;
        f.fill_rectangle(
            Point::ORIGIN,
            Size::new(g.w, HEAD + g.rows as f32 * g.row_h),
            c(p.surface),
        );
        for col in 0..7 {
            let label = WD_SHORT[(col + self.week_start) % 7];
            paint::text(
                f,
                label,
                Point::new(col as f32 * g.col_w + 8.0, 6.0),
                ts::LABEL,
                c(p.text_muted),
            );
        }
        paint::hline(f, 0.0, g.w, HEAD - 1.0, c(p.line_strong));
        for (r, row) in rows.iter().enumerate() {
            for col in 0..7 {
                let d = add_days(row.w0, col as i64);
                let cell = g.cell(r, col);
                if wd(d) >= 5 {
                    paint::rect(f, cell, c(p.surface_sunken));
                }
                if col > 0 {
                    paint::vline(f, cell.x, cell.y, cell.y + cell.height, c(p.line));
                }
                let today = d == self.now.date();
                let nr = self.number_rect(&g, r, col, d);
                if today {
                    paint::rrect(f, nr, radius::FULL.min(11.0), c(p.today_fill));
                    paint::rrect_inset(f, nr, 11.0, c(p.cal_green_mark), 1.0);
                }
                let color = if d.month() != self.month.month() && !today {
                    c(p.text_faint)
                } else {
                    c(p.text)
                };
                paint::text_aligned(
                    f,
                    self.number_label(d),
                    Point::new(nr.x + nr.width / 2.0, nr.y + 11.0),
                    self.number_style(d),
                    color,
                    Alignment::Center,
                    Vertical::Center,
                );
                if col == 0 && wd(d) < 5 {
                    paint::text_aligned(
                        f,
                        format!("W{}", iso_week(add_days(d, 3))),
                        Point::new(cell.x + cell.width - 6.0, cell.y + 7.0),
                        ts::TIME,
                        c(p.text_muted),
                        Alignment::Right,
                        Vertical::Top,
                    );
                }
                if row.hidden[col] > 0 {
                    let mr = self.more_rect(&g, r, col, row.hidden[col]);
                    paint::text(
                        f,
                        format!("+{} more", row.hidden[col]),
                        Point::new(mr.x + 6.0, mr.y + 2.0),
                        ts::LABEL,
                        c(p.text),
                    );
                }
            }
            paint::hline(
                f,
                0.0,
                g.w,
                HEAD + (r + 1) as f32 * g.row_h - 1.0,
                c(p.line),
            );
            for it in &row.shown {
                let inst = self.inst(it);
                let rect = self.chip_rect(&g, r, it);
                let time = if inst.all_day {
                    String::new()
                } else {
                    fmt_time(inst.start, self.h24)
                };
                if it.task {
                    paint::task_row(f, p, rect, inst, &time);
                    continue;
                }
                let look = EventLook {
                    title: &inst.title,
                    time: &time,
                    time_short: "",
                    location: "",
                    description: "",
                    color: inst.color,
                    recurring: false,
                    continues_before: it.before,
                    continues_after: it.after,
                    ghost: false,
                };
                paint::event_chip(f, p, rect, &look, it.bar, false);
                if Some(&inst.id) == self.selected {
                    paint::outline(f, rect, radius::SM, c(p.text), 2.0, 1.0);
                }
            }
        }
    }

    fn hit(&self, g: &Geo, rows: &[Row], pt: Point) -> Target {
        if pt.y < HEAD {
            return Target::Nothing;
        }
        let r = (((pt.y - HEAD) / g.row_h) as usize).min(g.rows - 1);
        let col = ((pt.x / g.col_w) as usize).min(6);
        let row = &rows[r];
        for it in row.shown.iter().rev() {
            let rect = self.chip_rect(g, r, it);
            if rect.contains(pt) {
                let id = self.inst(it).id.clone();
                return match it.task {
                    false => Target::Chip(id),
                    true if pt.x < rect.x + paint::TICK_W => Target::Tick(id),
                    true => Target::Task(id),
                };
            }
        }
        let d = add_days(row.w0, col as i64);
        if row.hidden[col] > 0 && self.more_rect(g, r, col, row.hidden[col]).contains(pt) {
            return Target::More(d);
        }
        if self.number_rect(g, r, col, d).contains(pt) {
            return Target::Number(d);
        }
        Target::Cell(d)
    }
}

impl Program<GridMsg> for MonthGrid<'_> {
    type State = MonthState;

    fn update(
        &self,
        state: &mut MonthState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<GridMsg>> {
        let g = self.geo(bounds.size());
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let rows = self.rows(&g);
                let hover = cursor.position_in(bounds).map(|p| self.hit(&g, &rows, p));
                if hover != state.hover {
                    state.hover = hover;
                    return Some(canvas::Action::request_redraw());
                }
                None
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                state.hover = None;
                Some(canvas::Action::request_redraw())
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pt = cursor.position_in(bounds)?;
                let rows = self.rows(&g);
                let target = self.hit(&g, &rows, pt);
                let now = Instant::now();
                let twice = state.last_up.as_ref().is_some_and(|(t, tg, at)| {
                    now.duration_since(*t) < Duration::from_millis(350)
                        && *tg == target
                        && at.distance(pt) < 6.0
                });
                state.last_up = if twice {
                    None
                } else {
                    Some((now, target.clone(), pt))
                };
                let msg = match (target, twice) {
                    (Target::Chip(id), true) => GridMsg::Open(id),
                    (Target::Chip(id), false) => {
                        let rect = rows.iter().enumerate().find_map(|(r, row)| {
                            row.shown
                                .iter()
                                .find(|it| self.inst(it).id == id)
                                .map(|it| self.chip_rect(&g, r, it))
                        });
                        let rect = rect.map(|r| {
                            Rectangle::new(Point::new(r.x + bounds.x, r.y + bounds.y), r.size())
                        });
                        GridMsg::Select(Some(id), rect)
                    }
                    (Target::Tick(id), _) => {
                        let task = self.tasks.iter().find(|t| t.id == id)?;
                        let done = task.task.as_ref().is_some_and(|t| t.is_done());
                        GridMsg::TaskDone(id, !done)
                    }
                    (Target::Task(id), _) => GridMsg::OpenTask(id),
                    (Target::Number(d) | Target::More(d), _) => GridMsg::DayClick(d),
                    (Target::Cell(d), true) => GridMsg::Create {
                        start: start_of_day(d),
                        end: start_of_day(add_days(d, 1)),
                        all_day: true,
                    },
                    (Target::Cell(_), false) => GridMsg::Select(None, None),
                    (Target::Nothing, _) => return None,
                };
                Some(canvas::Action::publish(msg).and_capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &MonthState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        if state.rev.get() != self.rev {
            state.cache.clear();
            state.rev.set(self.rev);
        }
        let g = self.geo(bounds.size());
        let rows = self.rows(&g);
        let base = state
            .cache
            .draw(renderer, bounds.size(), |f| self.draw_base(f, g, &rows));
        let mut over = Frame::new(renderer, bounds.size());
        let p = self.palette;
        match &state.hover {
            Some(Target::Chip(id) | Target::Tick(id) | Target::Task(id)) => {
                for (r, row) in rows.iter().enumerate() {
                    for it in row.shown.iter().filter(|it| self.inst(it).id == *id) {
                        let rect = self.chip_rect(&g, r, it);
                        if it.bar {
                            paint::rrect_inset(
                                &mut over,
                                rect,
                                radius::SM,
                                c(self.inst(it).color.mark(p)),
                                1.0,
                            );
                        } else {
                            paint::rrect(
                                &mut over,
                                rect,
                                radius::SM,
                                crate::style::with_alpha(p.text, 0.08),
                            );
                        }
                    }
                }
            }
            Some(Target::Number(d)) if *d != self.now.date() => {
                if let Some((r, col)) = rows.iter().enumerate().find_map(|(r, row)| {
                    let k = day_diff(row.w0, *d);
                    (0..7).contains(&k).then_some((r, k as usize))
                }) {
                    let nr = self.number_rect(&g, r, col, *d);
                    paint::rrect(&mut over, nr, 11.0, c(p.fill_hover));
                    let color = if d.month() != self.month.month() {
                        c(p.text_faint)
                    } else {
                        c(p.text)
                    };
                    paint::text_aligned(
                        &mut over,
                        self.number_label(*d),
                        Point::new(nr.x + nr.width / 2.0, nr.y + 11.0),
                        self.number_style(*d),
                        color,
                        Alignment::Center,
                        Vertical::Center,
                    );
                }
            }
            Some(Target::More(d)) => {
                if let Some((r, col)) = rows.iter().enumerate().find_map(|(r, row)| {
                    let k = day_diff(row.w0, *d);
                    (0..7).contains(&k).then_some((r, k as usize))
                }) {
                    let n = rows[r].hidden[col];
                    let mr = self.more_rect(&g, r, col, n);
                    paint::rrect(&mut over, mr, radius::SM, c(p.fill_hover));
                    paint::text(
                        &mut over,
                        format!("+{n} more"),
                        Point::new(mr.x + 6.0, mr.y + 2.0),
                        ts::LABEL,
                        c(p.text),
                    );
                }
            }
            _ => {}
        }
        vec![base, over.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &MonthState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        match (&state.hover, cursor.position_in(bounds)) {
            (None | Some(Target::Nothing | Target::Cell(_)), _) | (_, None) => {
                mouse::Interaction::default()
            }
            _ => mouse::Interaction::Pointer,
        }
    }
}
