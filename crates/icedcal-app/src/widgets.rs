//! The design system's small controls, built from iced widgets.

use chrono::{Datelike, NaiveDate};
use iced::widget::{Column, Row, button, column, container, row, space, stack, tooltip};
use iced::{Alignment, Background, Border, Color, Element, Length, Shadow};

use crate::colors::Tint;
use crate::dates::{WD_LETTER, add_days, first_of_month, fmt_month, iso_week, start_of_week};
use crate::style::{self, Btn, button_style, c, icon, styled, weighted};
use crate::theme::{Palette, TextStyle, radius, text as ts};

/// A square button holding one icon; the label is its tooltip.
pub fn icon_button<'a, M: Clone + 'a>(
    p: &'static Palette,
    name: &str,
    label: &'a str,
    on: Option<M>,
    active: bool,
) -> Element<'a, M> {
    let b = button(
        container(icon(
            name,
            16.0,
            c(if on.is_some() { p.text } else { p.text_faint }),
        ))
        .center(32),
    )
    .padding(0)
    .width(32)
    .height(32)
    .on_press_maybe(on)
    .style(button_style(p, Btn::Icon { active }));
    tip(p, b, label)
}

/// A 24px icon button, for popovers, steppers and the toast.
pub fn icon_button_sm<'a, M: Clone + 'a>(
    p: &'static Palette,
    name: &str,
    label: &'a str,
    on: Option<M>,
    raised: bool,
) -> Element<'a, M> {
    let b = button(
        container(icon(
            name,
            14.0,
            c(if on.is_some() { p.text } else { p.text_faint }),
        ))
        .center(24),
    )
    .padding(0)
    .width(24)
    .height(24)
    .on_press_maybe(on)
    .style(button_style(
        p,
        if raised {
            Btn::IconRaised
        } else {
            Btn::Icon { active: false }
        },
    ));
    tip(p, b, label)
}

pub fn tip<'a, M: 'a>(
    p: &'static Palette,
    content: impl Into<Element<'a, M>>,
    label: &'a str,
) -> Element<'a, M> {
    tooltip(
        content,
        container(styled(label, ts::CAPTION))
            .padding([4, 8])
            .style(style::panel(p, false)),
        tooltip::Position::Bottom,
    )
    .gap(4)
    .into()
}

/// A labelled button: verbs only. `kbd` is a shortcut hint after the label.
pub fn text_button<'a, M: Clone + 'a>(
    p: &'static Palette,
    kind: Btn,
    icon_name: Option<&str>,
    label: &'a str,
    kbd: Option<&'a str>,
    on: Option<M>,
) -> Element<'a, M> {
    let disabled = on.is_none();
    let fg = match kind {
        Btn::Primary if !disabled => c(p.on_primary),
        _ if disabled => c(p.text_faint),
        _ => c(p.text),
    };
    let weight = if kind == Btn::Primary || kind == Btn::Danger {
        700
    } else {
        600
    };
    let mut r = Row::new().spacing(6).align_y(Alignment::Center);
    if let Some(name) = icon_name {
        r = r.push(icon(name, 16.0, fg));
    }
    r = r.push(styled(label, weighted(ts::BODY_STRONG, weight)).color(fg));
    if let Some(k) = kbd {
        r = r.push(styled(k, ts::TIME).color(fg));
    }
    button(container(r).center_y(Length::Fill))
        .padding([0, 12])
        .height(32)
        .on_press_maybe(on)
        .style(button_style(p, kind))
        .into()
}

/// One choice out of a few.
pub fn segmented<'a, M: Clone + 'a>(
    p: &'static Palette,
    options: &[(&'a str, M, f32)],
    chosen: Option<usize>,
) -> Element<'a, M> {
    let mut r = Row::new().spacing(2);
    for (i, (label, msg, w)) in options.iter().enumerate() {
        let on = chosen == Some(i);
        let b = button(
            container(styled(
                *label,
                weighted(ts::BODY, if on { 700 } else { 500 }),
            ))
            .center(Length::Fill),
        )
        .padding(0)
        .width(*w)
        .height(26)
        .on_press(msg.clone())
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: if on {
                    Some(Background::Color(c(p.surface)))
                } else if hovered {
                    Some(Background::Color(c(p.fill_hover_raised)))
                } else {
                    None
                },
                text_color: c(p.text),
                border: Border {
                    color: if on {
                        c(p.border_control)
                    } else {
                        Color::TRANSPARENT
                    },
                    width: if on { 1.0 } else { 0.0 },
                    radius: radius::SM.into(),
                },
                shadow: Shadow::default(),
                snap: true,
            }
        });
        r = r.push(b);
    }
    container(r)
        .padding(2)
        .height(32)
        .style(style::track(p))
        .into()
}

/// A value with a minus and a plus: the control for both zoom axes.
#[allow(clippy::too_many_arguments)]
pub fn stepper<'a, M: Clone + 'a>(
    p: &'static Palette,
    axis_icon: &str,
    value: String,
    width: f32,
    dec: (&'a str, Option<M>),
    inc: (&'a str, Option<M>),
    disabled: bool,
) -> Element<'a, M> {
    let fg = c(if disabled { p.text_faint } else { p.text });
    let st = TextStyle {
        size: 13.0,
        line_height: 16.0,
        weight: 500,
        mono: true,
        letter_spacing_em: 0.0,
    };
    let val = row![icon(axis_icon, 14.0, fg), styled(value, st).color(fg)]
        .spacing(4)
        .align_y(Alignment::Center);
    container(
        row![
            icon_button_sm(p, "minus", dec.0, dec.1, true),
            container(val).center_x(width),
            icon_button_sm(p, "plus", inc.0, inc.1, true),
        ]
        .spacing(2)
        .align_y(Alignment::Center),
    )
    .padding([0, 3])
    .height(32)
    .center_y(32)
    .style(style::track(p))
    .into()
}

/// A calendar's checkbox: a filled box when shown, then its swatch and name.
pub fn calendar_check<'a, M: Clone + 'a>(
    p: &'static Palette,
    color: Tint,
    name: &'a str,
    checked: bool,
    on: M,
) -> Element<'a, M> {
    let boxed = container(if checked {
        icon("check", 12.0, c(p.surface))
    } else {
        space::horizontal().width(0).into()
    })
    .center(16)
    .style(move |_| container::Style {
        background: checked.then(|| Background::Color(c(p.text))),
        border: Border {
            color: if checked {
                c(p.text)
            } else {
                c(p.border_control)
            },
            width: 1.5,
            radius: radius::SM.into(),
        },
        ..container::Style::default()
    });
    button(
        row![boxed, style::swatch(p, color, 10.0), styled(name, ts::BODY)]
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .padding([4, 0])
    .width(Length::Fill)
    .on_press(on)
    .style(button_style(p, Btn::MenuItem))
    .into()
}

/// The All day switch.
pub fn switch<'a, M: Clone + 'a>(
    p: &'static Palette,
    label: &'a str,
    on: bool,
    msg: fn(bool) -> M,
) -> Element<'a, M> {
    let thumb = container(space::horizontal().width(0))
        .width(11)
        .height(11)
        .style(move |_| container::Style {
            background: Some(Background::Color(c(if on {
                p.surface
            } else {
                p.border_control
            }))),
            border: Border {
                radius: radius::FULL.into(),
                ..Border::default()
            },
            ..container::Style::default()
        });
    let track = container(if on {
        row![space::horizontal(), thumb]
    } else {
        row![thumb, space::horizontal()]
    })
    .padding([0, 2])
    .width(32)
    .height(18)
    .center_y(18)
    .style(move |_| container::Style {
        background: Some(Background::Color(c(if on {
            p.text
        } else {
            p.surface_raised
        }))),
        border: Border {
            color: c(if on { p.text } else { p.border_control }),
            width: 1.5,
            radius: radius::FULL.into(),
        },
        ..container::Style::default()
    });
    button(
        row![track, styled(label, ts::BODY)]
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .padding([0, 2])
    .height(32)
    .on_press(msg(!on))
    .style(button_style(p, Btn::MenuItem))
    .into()
}

/// One option of a radio group.
pub fn radio<'a, M: Clone + 'a>(
    p: &'static Palette,
    label: String,
    on: bool,
    msg: M,
) -> Element<'a, M> {
    let dot = container(if on {
        Element::from(
            container(space::horizontal().width(0))
                .width(8)
                .height(8)
                .style(move |_| container::Style {
                    background: Some(Background::Color(c(p.text))),
                    border: Border {
                        radius: radius::FULL.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }),
        )
    } else {
        space::horizontal().width(0).into()
    })
    .center(16)
    .style(move |_| container::Style {
        border: Border {
            color: c(if on { p.text } else { p.border_control }),
            width: 1.5,
            radius: radius::FULL.into(),
        },
        ..container::Style::default()
    });
    button(
        row![dot, styled(label, ts::BODY)]
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .padding([0, 4])
    .height(32)
    .on_press(msg)
    .style(button_style(p, Btn::MenuItem))
    .into()
}

/// A round weekday toggle in the custom repeat editor.
pub fn weekday_toggle<'a, M: Clone + 'a>(
    p: &'static Palette,
    letter: &'a str,
    name: &'a str,
    on: bool,
    msg: M,
) -> Element<'a, M> {
    let b = button(
        container(styled(letter, ts::BODY_STRONG).color(c(if on { p.surface } else { p.text })))
            .center(30),
    )
    .padding(0)
    .width(32)
    .height(32)
    .on_press(msg)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(c(if on {
                p.text
            } else if hovered {
                p.fill_hover_raised
            } else {
                p.surface_raised
            }))),
            text_color: c(p.text),
            border: Border {
                color: c(if on { p.text } else { p.border_control }),
                width: 1.0,
                radius: radius::FULL.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    });
    tip(p, b, name)
}

/// Month navigator for the sidebar and the date fields. `band` marks the days the main
/// view shows; `selected` rings one day.
#[allow(clippy::too_many_arguments)]
pub fn mini_month<'a, M: Clone + 'a>(
    p: &'static Palette,
    month: NaiveDate,
    today: NaiveDate,
    band: Option<(NaiveDate, NaiveDate)>,
    selected: Option<NaiveDate>,
    weeks: bool,
    week_start: usize,
    on_pick: impl Fn(NaiveDate) -> M + 'a,
    on_month: impl Fn(i32) -> M + 'a,
) -> Element<'a, M> {
    let first = first_of_month(month);
    let grid_start = start_of_week(first, week_start);
    let cell_w = if weeks { (216.0 - 26.0) / 7.0 } else { 30.0 };
    let head = row![
        styled(fmt_month(first), weighted(ts::BODY, 700)).width(Length::Fill),
        icon_button_sm(
            p,
            "chevron-left",
            "Previous month",
            Some(on_month(-1)),
            false
        ),
        icon_button_sm(p, "chevron-right", "Next month", Some(on_month(1)), false),
    ]
    .spacing(2)
    .align_y(Alignment::Center);

    let muted = c(p.text_muted);
    let mut wd_row = Row::new();
    if weeks {
        wd_row = wd_row.push(
            container(styled("Wk", ts::LABEL).color(muted))
                .center_x(26)
                .center_y(20),
        );
    }
    for col in 0..7 {
        wd_row = wd_row.push(
            container(styled(WD_LETTER[(col + week_start) % 7], ts::LABEL).color(muted))
                .center_x(cell_w)
                .center_y(20),
        );
    }
    let mut grid = Column::new().spacing(2).push(wd_row);
    let in_band = |d: NaiveDate| band.is_some_and(|(a, b)| d >= a && d <= b);
    let lead = if weeks { 26.0 } else { 0.0 };
    for r in 0..6 {
        let mut line = Row::new();
        let row0 = add_days(grid_start, r * 7);
        if weeks {
            line = line.push(
                container(styled(iso_week(add_days(row0, 3)).to_string(), ts::TIME).color(muted))
                    .center_x(26)
                    .center_y(26),
            );
        }
        for col in 0..7 {
            let d = add_days(row0, col);
            let out = d.month() != first.month();
            let is_today = d == today;
            let is_sel = selected == Some(d);
            let num_st = TextStyle {
                size: 13.0,
                line_height: 16.0,
                weight: if is_today || is_sel { 700 } else { 400 },
                mono: false,
                letter_spacing_em: 0.0,
            };
            let fg = c(if out && !is_today && !is_sel {
                p.text_faint
            } else {
                p.text
            });
            let day = button(container(styled(d.day().to_string(), num_st).color(fg)).center(24))
                .padding(0)
                .on_press(on_pick(d))
                .style(move |_, status| {
                    let hovered =
                        matches!(status, button::Status::Hovered | button::Status::Pressed);
                    let (color, width) = if is_sel {
                        (c(p.text), 1.5)
                    } else if is_today {
                        (c(p.cal_green_mark), 1.0)
                    } else if hovered {
                        (c(p.border_control), 1.0)
                    } else {
                        (Color::TRANSPARENT, 0.0)
                    };
                    button::Style {
                        background: is_today.then(|| Background::Color(c(p.today_fill))),
                        text_color: c(p.text),
                        border: Border {
                            color,
                            width,
                            radius: radius::FULL.into(),
                        },
                        shadow: Shadow::default(),
                        snap: true,
                    }
                });
            line = line.push(container(day).center_x(cell_w).center_y(26));
        }
        // The shown days, as one band behind this week's numbers.
        let cols: Vec<i64> = (0..7).filter(|&col| in_band(add_days(row0, col))).collect();
        let line: Element<'a, M> = match (cols.first(), cols.last()) {
            (Some(&a), Some(&b)) => {
                let band_box = container(space())
                    .width((b - a + 1) as f32 * cell_w)
                    .height(26)
                    .style(move |_| container::Style {
                        background: Some(Background::Color(c(p.fill_hover))),
                        border: Border {
                            color: c(p.line_strong),
                            width: 1.0,
                            radius: 13.0.into(),
                        },
                        ..container::Style::default()
                    });
                // The stack takes the size of its first layer, so that one spans the whole
                // week: any narrower and the days after the band have no room.
                stack![
                    row![space().width(lead + a as f32 * cell_w), band_box]
                        .width(lead + 7.0 * cell_w),
                    line
                ]
                .into()
            }
            _ => line.into(),
        };
        grid = grid.push(line);
    }
    column![head, grid]
        .spacing(8)
        .width(if weeks { 216 } else { 7 * 30 })
        .into()
}
