//! What the window shows: toolbar, sidebar, the grid, and what floats above it.

use std::rc::Rc;

use iced::widget::{
    Column, button, canvas, column, container, mouse_area, opaque, pick_list, pin, row, scrollable,
    space, stack, text_input,
};
use iced::{Alignment, Background, Element, Length, Padding};
use icedcal_core::EditScope;

use crate::app::{App, MAX_DAYS, Message, SEARCH_ID, ScopeAction, ViewPick};
use crate::monthgrid::MonthGrid;
use crate::paint::text_width;
use crate::settings::View;
use crate::style::{self, Btn, button_style, c, icon, styled, weighted};
use crate::theme::{Palette, size, text as ts};
use crate::timegrid::{self, TimeGrid};
use crate::widgets;

const SEG_W: [f32; 3] = [56.0, 62.0, 68.0];
const DAYS_W: f32 = 74.0;
const HOURS_W: f32 = 62.0;
const SEARCH_W: f32 = 180.0;
const POP_W: f32 = 320.0;

fn new_event_width() -> f32 {
    12.0 + 16.0 + 6.0 + text_width("New event", weighted(ts::BODY_STRONG, 700)) + 12.0
}

/// Widths of everything right of the search field, with the gaps between them.
fn toolbar_right_width() -> f32 {
    let seg = SEG_W.iter().sum::<f32>() + 2.0 * 2.0 + 2.0 * 2.0 + 2.0;
    let stepper = |v: f32| 3.0 + 24.0 + 2.0 + v + 2.0 + 24.0 + 3.0 + 2.0;
    let zoom = stepper(DAYS_W) + 8.0 + stepper(HOURS_W);
    seg + zoom + 3.0 * 32.0 + new_event_width() + 6.0 * 8.0
}

impl App {
    pub fn view(&self) -> Element<'_, Message> {
        let p = self.palette();
        let mut main = row![];
        if self.sidebar {
            main = main.push(self.sidebar(p));
        }
        main = main.push(self.grid(p));
        if self.tasks_open {
            main = main.push(self.tasks_panel(p));
        }
        let base = column![self.toolbar(p), main]
            .width(Length::Fill)
            .height(Length::Fill);
        let mut layers: Vec<Element<'_, Message>> =
            vec![container(base).style(style::ground(c(p.surface))).into()];

        if !self.modal_open()
            && let Some(pop) = self.popover(p)
        {
            layers.push(pop);
        }
        if !self.search.trim().is_empty() && !self.modal_open() {
            layers.push(self.search_menu(p));
        }
        if let Some(e) = &self.editor {
            let dialog = e
                .view(p, &self.store.calendars, self.now.date())
                .map(Message::Editor);
            layers.push(scrim(
                p,
                dialog,
                Some(Message::Editor(crate::editor::EditorMsg::Cancel)),
            ));
        }
        if self.scope.is_some() {
            layers.push(scrim(p, self.scope_dialog(p), None));
        }
        if self.settings_ui.is_some() {
            layers.push(scrim(
                p,
                self.settings_view(p),
                Some(Message::Settings(crate::settings_ui::SetMsg::Close)),
            ));
        }
        if self.shortcuts {
            layers.push(scrim(
                p,
                self.shortcut_sheet(p),
                Some(Message::Shortcuts(false)),
            ));
        }
        if let Some(t) = &self.toast {
            layers.push(self.toast(p, &t.message));
        }
        stack(layers)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn toolbar(&self, p: &'static Palette) -> Element<'_, Message> {
        let grid = self.view == View::Grid;
        let mut title = row![styled(self.title(), ts::TITLE)]
            .spacing(8)
            .align_y(Alignment::Center);
        if let Some(w) = self.week_label() {
            title = title.push(styled(w, ts::TIME).color(c(p.text_muted)));
        }
        let chosen = match (self.view, self.n) {
            (View::Month, _) => Some(2),
            (View::Grid, 1) => Some(0),
            (View::Grid, 7) => Some(1),
            _ => None,
        };
        let seg = widgets::segmented(
            p,
            &[
                ("Day", Message::PickView(ViewPick::Day), SEG_W[0]),
                ("Week", Message::PickView(ViewPick::Week), SEG_W[1]),
                ("Month", Message::PickView(ViewPick::Month), SEG_W[2]),
            ],
            chosen,
        );
        let pct = (self.hour_h / 48.0 * 100.0).round();
        let floor = self.hour_floor();
        let zoom = row![
            widgets::stepper(
                p,
                "move-horizontal",
                if self.n == 1 {
                    "1 day".into()
                } else {
                    format!("{} days", self.n)
                },
                DAYS_W,
                (
                    "Fewer days",
                    (grid && self.n > 1).then_some(Message::Days(-1))
                ),
                (
                    "More days",
                    (grid && self.n < MAX_DAYS).then_some(Message::Days(1))
                ),
                !grid,
            ),
            widgets::stepper(
                p,
                "move-vertical",
                format!("{pct}%"),
                HOURS_W,
                (
                    "Shorter hours",
                    (grid && self.hour_h > floor).then_some(Message::Hours(false))
                ),
                (
                    "Taller hours",
                    (grid && self.hour_h < size::HOUR_H_MAX).then_some(Message::Hours(true))
                ),
                !grid,
            ),
        ]
        .spacing(8);
        let search = stack![
            text_input("Search", &self.search)
                .id(SEARCH_ID)
                .on_input(Message::Search)
                .on_submit(Message::SearchPick(0))
                .size(14)
                .padding(Padding {
                    top: 6.0,
                    right: 10.0,
                    bottom: 6.0,
                    left: 32.0
                })
                .style(style::text_input_style(p, false)),
            container(icon("search", 16.0, c(p.text)))
                .padding(Padding {
                    left: 10.0,
                    ..Padding::ZERO
                })
                .center_y(32),
        ]
        .width(SEARCH_W);

        let bar = row![
            widgets::icon_button(
                p,
                "panel-left",
                if self.sidebar {
                    "Hide sidebar"
                } else {
                    "Show sidebar"
                },
                Some(Message::ToggleSidebar),
                self.sidebar
            ),
            widgets::text_button(p, Btn::Quiet, None, "Today", None, Some(Message::Today)),
            row![
                widgets::icon_button(
                    p,
                    "chevron-left",
                    "Previous",
                    Some(Message::Step(-1)),
                    false
                ),
                widgets::icon_button(p, "chevron-right", "Next", Some(Message::Step(1)), false),
            ],
            container(title)
                .padding(Padding {
                    left: 4.0,
                    ..Padding::ZERO
                })
                .clip(true),
            space::horizontal(),
            search,
            seg,
            zoom,
            widgets::icon_button(
                p,
                "list-checks",
                if self.tasks_open {
                    "Hide tasks"
                } else {
                    "Show tasks"
                },
                Some(Message::ToggleTasks),
                self.tasks_open
            ),
            widgets::icon_button(
                p,
                "keyboard",
                "Keyboard shortcuts",
                Some(Message::Shortcuts(true)),
                false
            ),
            widgets::icon_button(
                p,
                "settings",
                "Settings",
                Some(Message::OpenSettings),
                false
            ),
            container(widgets::text_button(
                p,
                Btn::Primary,
                Some("plus"),
                "New event",
                None,
                Some(Message::NewEvent)
            ))
            .width(new_event_width()),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        column![
            container(bar)
                .padding([0, 12])
                .height(size::TOOLBAR_H - 1.0)
                .center_y(size::TOOLBAR_H - 1.0),
            style::hairline(c(p.line_strong), true),
        ]
        .into()
    }

    fn sidebar(&self, p: &'static Palette) -> Element<'_, Message> {
        let band = (self.view == View::Grid).then(|| {
            (
                self.start,
                crate::dates::add_days(self.start, self.n as i64 - 1),
            )
        });
        let mini = widgets::mini_month(
            p,
            self.mini,
            self.now.date(),
            band,
            None,
            true,
            self.week_start,
            Message::MiniPick,
            Message::MiniMonth,
        );
        let mut cals = Column::new().spacing(2).push(
            row![
                styled("Calendars", ts::LABEL).color(c(p.text_muted)),
                space::horizontal(),
                widgets::icon_button_sm(
                    p,
                    "plus",
                    "New calendar",
                    Some(Message::NewCalendar),
                    false
                ),
            ]
            .align_y(Alignment::Center),
        );
        // With accounts, calendars come in groups: this computer's, then each account's.
        let grouped = !self.accounts.is_empty();
        let mut groups: Vec<(
            Option<&str>,
            Option<String>,
            Option<&crate::app::AccountState>,
        )> = vec![(None, None, None)];
        if grouped {
            groups[0].1 = Some("On this computer".into());
            groups.extend(
                self.accounts
                    .iter()
                    .map(|a| (Some(a.id.as_str()), Some(a.def.name.clone()), Some(a))),
            );
        }
        for (account, title, state) in groups {
            let mine: Vec<_> = self
                .store
                .calendars
                .iter()
                .filter(|c| c.account.as_deref() == account)
                .collect();
            if let Some(title) = title {
                if mine.is_empty() && account.is_none() {
                    continue;
                }
                let mut head =
                    row![styled(title, weighted(ts::CAPTION, 600)).color(c(p.text_muted))]
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .padding(Padding {
                            top: 8.0,
                            bottom: 2.0,
                            ..Padding::ZERO
                        });
                match state {
                    Some(a) if a.syncing => {
                        head = head.push(styled("Syncing…", ts::CAPTION).color(c(p.text_faint)))
                    }
                    Some(a) if a.error.is_some() => {
                        let tip = a.error.as_deref().unwrap_or_default();
                        head =
                            head.push(widgets::tip(p, icon("info", 14.0, c(p.cal_red_mark)), tip));
                    }
                    _ => {}
                }
                cals = cals.push(head);
            }
            for cal in mine {
                cals = cals.push(widgets::calendar_check(
                    p,
                    cal.color,
                    &cal.name,
                    cal.visible,
                    Message::ToggleCalendar(cal.id.clone()),
                ));
            }
        }
        let themes = self.config.theme_options();
        let current = themes.iter().find(|o| o.key == self.theme).cloned();
        let theme = column![
            styled("Theme", ts::LABEL).color(c(p.text_muted)),
            pick_list(themes, current, |t| Message::Theme(t.key))
                .font(style::sans(400))
                .text_size(14)
                .padding([6, 10])
                .width(Length::Fill)
                .style(style::pick_list_style(p, false))
                .menu_style(style::menu_style(p)),
        ]
        .spacing(4);
        let content = column![mini, cals, space::vertical(), theme]
            .spacing(24)
            .height(Length::Fill);
        row![
            container(
                scrollable(container(content).padding(16).height(Length::Shrink))
                    .height(Length::Fill)
                    .style(style::scrollable_style(p))
            )
            .width(size::SIDEBAR_W - 1.0)
            .height(Length::Fill)
            .style(style::ground(c(p.surface_sunken))),
            style::hairline(c(p.line_strong), false),
        ]
        .into()
    }

    fn grid(&self, p: &'static Palette) -> Element<'_, Message> {
        let selected = self.selected.as_ref().map(|(id, _)| id);
        match self.view {
            View::Grid => {
                let tg = Rc::new(TimeGrid::new(
                    &self.visible_days,
                    &self.instances,
                    &self.tasks,
                    self.hour_h,
                    self.scroll,
                    self.now,
                    self.h24,
                    self.week_start,
                    selected,
                    self.draft_ghost(),
                    p,
                    self.rev,
                ));
                let base = canvas(timegrid::Base(tg.clone()))
                    .width(Length::Fill)
                    .height(Length::Fill);
                let top = canvas(timegrid::Top(tg))
                    .width(Length::Fill)
                    .height(Length::Fill);
                Element::from(stack![base, top]).map(Message::Grid)
            }
            View::Month => {
                let mg = MonthGrid {
                    month: self.month,
                    instances: &self.instances,
                    tasks: &self.tasks,
                    now: self.now,
                    h24: self.h24,
                    week_start: self.week_start,
                    selected,
                    palette: p,
                    rev: self.rev,
                };
                Element::from(canvas(mg).width(Length::Fill).height(Length::Fill))
                    .map(Message::Grid)
            }
        }
    }

    fn popover(&self, p: &'static Palette) -> Option<Element<'_, Message>> {
        let inst = self.selected_instance()?;
        let (_, rect) = self.selected.as_ref()?;
        let rect = rect.or_else(|| self.rect_of(&inst.id))?;
        let cal = self.store.calendar(&inst.calendar);

        let row_of = |name: &str, body: Element<'static, Message>| -> Element<'static, Message> {
            row![
                container(icon(name, 16.0, c(p.text))).padding(Padding {
                    top: 2.0,
                    ..Padding::ZERO
                }),
                body
            ]
            .spacing(10)
            .into()
        };
        let mut col = Column::new().spacing(8);
        col = col.push(
            row![
                space::horizontal(),
                widgets::icon_button_sm(p, "pencil", "Edit", Some(Message::EditSelected), false),
                widgets::icon_button_sm(
                    p,
                    "copy",
                    "Duplicate",
                    Some(Message::DuplicateSelected),
                    false
                ),
                widgets::icon_button_sm(p, "trash", "Delete", Some(Message::DeleteSelected), false),
                widgets::icon_button_sm(p, "x", "Close", Some(Message::CloseSelection), false),
            ]
            .spacing(2),
        );
        let title = if inst.title.trim().is_empty() {
            "No title".to_string()
        } else {
            inst.title.clone()
        };
        let mut lines = 0.0;
        lines += (text_width(&title, ts::HEADING) / (POP_W - 32.0))
            .ceil()
            .max(1.0)
            * 24.0;
        col = col.push(styled(title, ts::HEADING));
        let when = crate::dates::fmt_when(inst.start, inst.end, inst.all_day, self.h24);
        col = col.push(row_of(
            "clock",
            styled(
                when,
                crate::theme::TextStyle {
                    size: 13.0,
                    line_height: 20.0,
                    weight: 500,
                    mono: true,
                    letter_spacing_em: 0.0,
                },
            )
            .into(),
        ));
        lines += 28.0;
        if let Some(rule) = &inst.rule_text {
            let s = if inst.changed {
                format!("{rule} (this one was changed)")
            } else {
                rule.clone()
            };
            lines += (text_width(&s, ts::BODY) / (POP_W - 58.0)).ceil().max(1.0) * 20.0 + 8.0;
            col = col.push(row_of("repeat", styled(s, ts::BODY).into()));
        }
        if !inst.alarms.is_empty() {
            let words: Vec<String> = inst
                .alarms
                .iter()
                .map(|a| {
                    let edge = icedcal_core::Related::Start;
                    crate::reminders::Reminder::from_alarm(a, inst.all_day, edge)
                        .describe(self.h24, self.tz, edge)
                })
                .collect();
            let s = words.join(", ");
            lines += (text_width(&s, ts::BODY) / (POP_W - 58.0)).ceil().max(1.0) * 20.0 + 8.0;
            col = col.push(row_of("bell", styled(s, ts::BODY).into()));
        }
        if !inst.location.is_empty() {
            lines += (text_width(&inst.location, ts::BODY) / (POP_W - 58.0))
                .ceil()
                .max(1.0)
                * 20.0
                + 8.0;
            col = col.push(row_of(
                "map-pin",
                styled(inst.location.clone(), ts::BODY).into(),
            ));
        }
        if let Some(cal) = cal {
            lines += 28.0;
            col = col.push(
                row![
                    container(style::swatch(p, cal.color, 10.0)).padding([5, 3]),
                    styled(cal.name.clone(), ts::BODY)
                ]
                .spacing(10),
            );
        }
        if !inst.description.is_empty() {
            let desc = scrollable(styled(inst.description.clone(), ts::BODY))
                .height(Length::Shrink)
                .style(style::scrollable_style(p));
            lines += 168.0;
            col = col.push(row_of(
                "text-align-start",
                container(desc).max_height(160).into(),
            ));
        }
        let pop = container(col)
            .width(POP_W)
            .padding(Padding {
                top: 8.0,
                right: 12.0,
                bottom: 16.0,
                left: 16.0,
            })
            .style(style::panel(p, false));

        // Beside the event with an 8px gap; flipped or overlapping if there is no room.
        let (ww, wh) = (self.window.width, self.window.height);
        let est_h = 8.0 + 24.0 + 8.0 + lines + 16.0;
        let mut x = rect.x + rect.width + 8.0;
        if x + POP_W > ww - 8.0 {
            x = rect.x - POP_W - 8.0;
        }
        if x < 8.0 {
            x = rect.x.clamp(8.0, (ww - POP_W - 8.0).max(8.0));
        }
        let y = rect.y.clamp(8.0, (wh - est_h - 8.0).max(8.0));
        Some(pin(opaque(pop)).x(x).y(y).into())
    }

    fn search_menu(&self, p: &'static Palette) -> Element<'_, Message> {
        let right = self.window.width - 12.0 - toolbar_right_width();
        let width = 380.0;
        let mut col = Column::new();
        if self.results.is_empty() {
            col = col.push(container(styled("Nothing matches.", ts::BODY)).padding(8));
        }
        for (i, hit) in self.results.iter().enumerate() {
            let title = if hit.instance.title.trim().is_empty() {
                "No title".to_string()
            } else {
                hit.instance.title.clone()
            };
            col = col.push(
                button(
                    row![
                        style::swatch(p, hit.instance.color, 10.0),
                        styled(title, ts::BODY)
                            .width(Length::Fill)
                            .wrapping(iced::widget::text::Wrapping::None),
                        styled(hit.when.clone(), ts::TIME),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .on_press(Message::SearchPick(i))
                .padding([0, 8])
                .height(32)
                .width(Length::Fill)
                .style(button_style(p, Btn::MenuItem)),
            );
        }
        let menu = container(col)
            .padding(4)
            .width(width)
            .style(style::panel(p, false));
        pin(opaque(menu))
            .x((right - width).max(8.0))
            .y(size::TOOLBAR_H - 6.0)
            .into()
    }

    fn scope_dialog(&self, p: &'static Palette) -> Element<'_, Message> {
        let ask = self
            .scope
            .as_ref()
            .expect("scope dialog without a question");
        let del = matches!(ask.action, ScopeAction::Delete);
        let task = ask.instance.task.is_some();
        let heading = match (&ask.action, task) {
            (ScopeAction::Delete, false) => "Delete repeating event",
            (ScopeAction::Move(_), false) => "Move repeating event",
            (ScopeAction::Edit { .. }, false) => "Change repeating event",
            (ScopeAction::Delete, true) => "Delete repeating task",
            (ScopeAction::Move(_), true) => "Move repeating task",
            (ScopeAction::Edit { .. }, true) => "Change repeating task",
        };
        let labels = if task {
            ["This one", "This and following ones", "All of them"]
        } else {
            ["This event", "This and following events", "All events"]
        };
        let mut opts = Column::new().spacing(2);
        for (scope, label) in [
            (EditScope::ThisOccurrence, labels[0]),
            (EditScope::ThisAndFollowing, labels[1]),
            (EditScope::AllOccurrences, labels[2]),
        ] {
            if scope == EditScope::ThisOccurrence && !ask.allow_this {
                continue;
            }
            opts = opts.push(widgets::radio(
                p,
                label.to_string(),
                ask.choice == scope,
                Message::ScopeChoice(scope),
            ));
        }
        let dialog = column![
            container(styled(heading, ts::HEADING))
                .padding(Padding {
                    top: 12.0,
                    left: 16.0,
                    right: 16.0,
                    bottom: 0.0
                })
                .height(48)
                .center_y(48),
            container(opts).padding(Padding {
                top: 8.0,
                right: 16.0,
                bottom: 16.0,
                left: 16.0
            }),
            style::hairline(c(p.line), true),
            container(
                row![
                    space::horizontal(),
                    widgets::text_button(
                        p,
                        Btn::Quiet,
                        None,
                        "Cancel",
                        None,
                        Some(Message::ScopeCancel)
                    ),
                    widgets::text_button(
                        p,
                        if del { Btn::Danger } else { Btn::Primary },
                        None,
                        if del { "Delete" } else { "Apply" },
                        None,
                        Some(Message::ScopeApply)
                    ),
                ]
                .spacing(8),
            )
            .padding([12, 16]),
        ];
        container(dialog)
            .width(400)
            .style(style::panel(p, true))
            .into()
    }

    fn shortcut_sheet(&self, p: &'static Palette) -> Element<'_, Message> {
        const GROUPS: [(&str, &[(&str, &str)]); 3] = [
            (
                "Move",
                &[
                    ("T", "Today"),
                    ("← / H", "Previous period"),
                    ("→ / L", "Next period"),
                    ("/", "Search"),
                ],
            ),
            (
                "Scale",
                &[
                    ("D", "One day"),
                    ("W", "One week"),
                    ("M", "Month"),
                    ("1 … 9", "That many days"),
                    ("[  ]", "Fewer or more days"),
                    ("−  +", "Shorter or taller hours"),
                    ("Ctrl wheel", "Hour height at the pointer"),
                    ("Ctrl Shift wheel", "Days at the pointer"),
                ],
            ),
            (
                "Events",
                &[
                    ("N", "New event"),
                    ("Shift N", "New task"),
                    ("Shift T", "Show or hide tasks"),
                    ("Enter", "Edit the selected event"),
                    ("Delete", "Delete the selected event"),
                    ("Ctrl Z", "Undo"),
                    ("Ctrl Enter", "Save, in the editor"),
                    ("Esc", "Close or deselect"),
                    ("\\", "Show or hide the sidebar"),
                    (",", "Settings"),
                    ("?", "This list"),
                ],
            ),
        ];
        let small = crate::theme::TextStyle {
            size: 13.0,
            line_height: 18.0,
            weight: 400,
            mono: false,
            letter_spacing_em: 0.0,
        };
        let mut cols = row![].spacing(24);
        for (gi, (group, items)) in GROUPS.iter().enumerate() {
            let mut col = Column::new().spacing(0).push(
                container(styled(*group, ts::LABEL).color(c(p.text_muted))).padding(Padding {
                    bottom: 4.0,
                    ..Padding::ZERO
                }),
            );
            for (keys, what) in items.iter() {
                let mut caps = row![].spacing(4).align_y(Alignment::Center);
                let parts: Vec<&str> = keys.split_whitespace().collect();
                for part in &parts {
                    if *part == "/" && keys.len() > 1 {
                        caps = caps.push(styled("or", ts::CAPTION));
                    } else if *part == "…" {
                        caps = caps.push(styled("to", ts::CAPTION));
                    } else {
                        caps = caps.push(style::kbd(p, part));
                    }
                }
                col = col.push(
                    row![styled(*what, small).width(Length::Fill), caps]
                        .spacing(12)
                        .align_y(Alignment::Center)
                        .height(28),
                );
            }
            cols = cols.push(container(col).width(Length::FillPortion([100, 135, 125][gi])));
        }
        let dialog = column![
            row![
                styled("Keyboard shortcuts", ts::HEADING),
                space::horizontal(),
                widgets::icon_button(p, "x", "Close", Some(Message::Shortcuts(false)), false)
            ]
            .align_y(Alignment::Center)
            .padding(Padding {
                top: 8.0,
                right: 8.0,
                bottom: 0.0,
                left: 16.0
            })
            .height(48),
            container(cols).padding(Padding {
                top: 8.0,
                right: 16.0,
                bottom: 16.0,
                left: 16.0
            }),
        ];
        container(dialog)
            .width(820)
            .style(style::panel(p, true))
            .into()
    }

    fn toast(&self, p: &'static Palette, message: &str) -> Element<'_, Message> {
        let mut r = row![styled(message.to_string(), ts::BODY_STRONG)]
            .spacing(12)
            .align_y(Alignment::Center);
        if self.can_undo() && self.toast.as_ref().is_some_and(|t| t.undo) {
            r = r.push(
                button(
                    row![
                        styled(
                            "Undo",
                            crate::theme::TextStyle {
                                size: 13.0,
                                ..ts::BODY_STRONG
                            }
                        ),
                        styled("Ctrl Z", ts::TIME)
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .on_press(Message::Undo)
                .padding([0, 8])
                .height(24)
                .style(button_style(p, Btn::Quiet)),
            );
        }
        r = r.push(widgets::icon_button_sm(
            p,
            "x",
            "Dismiss",
            Some(Message::DismissToast),
            false,
        ));
        let t = container(r)
            .padding(Padding {
                top: 8.0,
                right: 8.0,
                bottom: 8.0,
                left: 16.0,
            })
            .style(style::panel(p, false));
        container(opaque(t))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::End)
            .padding(Padding {
                bottom: 20.0,
                ..Padding::ZERO
            })
            .into()
    }
}

/// A dialog centred over the window on the scrim. Pressing the scrim sends `dismiss`.
fn scrim<'a>(
    p: &'static Palette,
    dialog: Element<'a, Message>,
    dismiss: Option<Message>,
) -> Element<'a, Message> {
    let layer = container(opaque(dialog))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(24)
        .center(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(c(p.scrim))),
            ..container::Style::default()
        });
    let mut area = mouse_area(layer);
    if let Some(m) = dismiss {
        area = area.on_press(m);
    }
    opaque(area)
}
