//! The design tokens (`theme.rs`, generated from the design system) mapped onto iced:
//! colours, the two faces, text styles, icons and the look of every control.

use std::collections::HashMap;
use std::sync::LazyLock;

use iced::font::{Family, Weight};
use iced::widget::{button, container, pick_list, scrollable, svg, text, text_editor, text_input};
use iced::{Background, Border, Color, Element, Font, Length, Pixels, Shadow, Theme, Vector};

use crate::colors::Tint;
use crate::theme::{self as tokens, Palette, Rgba, TextStyle, radius};

pub const SANS_BYTES: &[u8] =
    include_bytes!("../assets/fonts/AtkinsonHyperlegibleNext-Variable.ttf");
pub const MONO_BYTES: &[u8] =
    include_bytes!("../assets/fonts/AtkinsonHyperlegibleMono-Variable.ttf");

/// The weights the design uses, each registered as a face of its own.
const WEIGHTS: [u16; 6] = [300, 400, 500, 600, 700, 800];

/// The two variable fonts, once per weight in [`WEIGHTS`].
///
/// A variable font registers as one face at its default weight, and cosmic-text first
/// looks for a face of exactly the asked weight in *any* family: asked for 700, it takes
/// whichever installed font is bold (Menlo-Bold, on a Mac) before ours. A copy whose
/// OS/2 weight class says 700 is found first instead, and still drawn through the
/// `wght` axis at the asked weight.
pub fn font_faces() -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for bytes in [SANS_BYTES, MONO_BYTES] {
        for w in WEIGHTS {
            out.push(with_weight_class(bytes, w));
        }
    }
    out
}

fn with_weight_class(font: &[u8], weight: u16) -> Vec<u8> {
    let mut out = font.to_vec();
    let be16 = |at: usize| u16::from_be_bytes([font[at], font[at + 1]]) as usize;
    let be32 = |at: usize| {
        u32::from_be_bytes([font[at], font[at + 1], font[at + 2], font[at + 3]]) as usize
    };
    for t in 0..be16(4) {
        let rec = 12 + 16 * t;
        if &font[rec..rec + 4] == b"OS/2" {
            let at = be32(rec + 8) + 4; // usWeightClass
            out[at..at + 2].copy_from_slice(&weight.to_be_bytes());
        }
    }
    out
}

pub fn c(v: Rgba) -> Color {
    Color::from_rgba8(v.r, v.g, v.b, v.a)
}

pub fn with_alpha(v: Rgba, a: f32) -> Color {
    Color { a, ..c(v) }
}

fn weight(w: u16) -> Weight {
    match w {
        0..=250 => Weight::ExtraLight,
        251..=350 => Weight::Light,
        351..=450 => Weight::Normal,
        451..=550 => Weight::Medium,
        551..=650 => Weight::Semibold,
        651..=750 => Weight::Bold,
        _ => Weight::ExtraBold,
    }
}

pub fn sans(w: u16) -> Font {
    Font {
        family: Family::Name(tokens::FONT_SANS),
        weight: weight(w),
        ..Font::DEFAULT
    }
}

pub fn mono(w: u16) -> Font {
    Font {
        family: Family::Name(tokens::FONT_MONO),
        weight: weight(w),
        ..Font::DEFAULT
    }
}

pub fn font_of(s: TextStyle) -> Font {
    if s.mono {
        mono(s.weight)
    } else {
        sans(s.weight)
    }
}

/// Text in one of the design's styles.
pub fn styled<'a>(content: impl text::IntoFragment<'a>, s: TextStyle) -> iced::widget::Text<'a> {
    text(content)
        .size(s.size)
        .line_height(text::LineHeight::Absolute(Pixels(s.line_height)))
        .font(font_of(s))
}

/// The same style at another weight (600 is the resting weight; 700 marks state).
pub fn weighted(mut s: TextStyle, w: u16) -> TextStyle {
    s.weight = w;
    s
}

// -- shadows ----------------------------------------------------------------------------

pub fn shadow_pop(dark: bool) -> Shadow {
    Shadow {
        color: if dark {
            Color::from_rgba8(0, 0, 0, 0.28)
        } else {
            Color::from_rgba8(92, 106, 114, 0.18)
        },
        offset: Vector::new(0.0, 4.0),
        blur_radius: 16.0,
    }
}

pub fn shadow_dialog(dark: bool) -> Shadow {
    Shadow {
        color: if dark {
            Color::from_rgba8(0, 0, 0, 0.40)
        } else {
            Color::from_rgba8(92, 106, 114, 0.25)
        },
        offset: Vector::new(0.0, 16.0),
        blur_radius: 48.0,
    }
}

pub fn cal_mark(p: &Palette, col: Tint) -> Color {
    c(col.mark(p))
}

// -- icons ------------------------------------------------------------------------------

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICON_FILES: &[(&str, &[u8])] = &[
            $(($name, include_bytes!(concat!("../assets/icons/", $name, ".svg")))),*
        ];
    };
}

icons!(
    "bell",
    "calendar",
    "check",
    "chevron-down",
    "chevron-left",
    "chevron-right",
    "clock",
    "copy",
    "eye",
    "eye-off",
    "info",
    "keyboard",
    "list-checks",
    "map-pin",
    "minus",
    "move-horizontal",
    "move-vertical",
    "panel-left",
    "pencil",
    "plus",
    "repeat",
    "search",
    "settings",
    "text-align-start",
    "trash",
    "x",
);

/// Icon handles, re-inked: upstream draws at stroke 2 in a fixed grey; the design draws
/// at 1.75 in the colour of the text beside it (applied when drawn).
static ICONS: LazyLock<HashMap<&'static str, svg::Handle>> = LazyLock::new(|| {
    ICON_FILES
        .iter()
        .map(|(name, bytes)| {
            let src = String::from_utf8_lossy(bytes)
                .replace("stroke-width=\"2\"", "stroke-width=\"1.75\"")
                .replace("#859289", "#000000");
            (*name, svg::Handle::from_memory(src.into_bytes()))
        })
        .collect()
});

pub fn icon_handle(name: &str) -> svg::Handle {
    ICONS
        .get(name)
        .cloned()
        .unwrap_or_else(|| panic!("unknown icon {name}"))
}

/// An icon at `size` px in `color`.
pub fn icon<'a, M: 'a>(name: &str, size: f32, color: Color) -> Element<'a, M> {
    svg(icon_handle(name))
        .width(size)
        .height(size)
        .style(move |_, _| svg::Style { color: Some(color) })
        .into()
}

// -- controls ---------------------------------------------------------------------------

fn border(color: Color, width: f32, r: f32) -> Border {
    Border {
        color,
        width,
        radius: r.into(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    /// Raised fill with a control border: the default button.
    Quiet,
    /// One per surface.
    Primary,
    /// No fill until hovered.
    Ghost,
    /// Destructive confirmation.
    Danger,
    /// Square icon button; `active` shows it pressed in.
    Icon { active: bool },
    /// Icon button on a raised fill (steppers).
    IconRaised,
    /// A menu row.
    MenuItem,
}

pub fn button_style(
    p: &'static Palette,
    kind: Btn,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let disabled = matches!(status, button::Status::Disabled);
        let dark = !is_light(p);
        let base = button::Style {
            background: None,
            text_color: c(p.text),
            border: Border::default(),
            shadow: Shadow::default(),
            snap: true,
        };
        match kind {
            Btn::Quiet => button::Style {
                background: Some(Background::Color(c(if hovered && !disabled {
                    p.fill_hover_raised
                } else {
                    p.surface_raised
                }))),
                text_color: c(if disabled { p.text_faint } else { p.text }),
                border: border(
                    c(if disabled {
                        p.line_strong
                    } else {
                        p.border_control
                    }),
                    1.0,
                    radius::MD,
                ),
                ..base
            },
            Btn::Primary if disabled => button::Style {
                background: Some(Background::Color(c(p.surface_raised))),
                text_color: c(p.text_faint),
                border: border(c(p.line_strong), 1.0, radius::MD),
                ..base
            },
            Btn::Primary => button::Style {
                background: Some(Background::Color(c(p.primary))),
                text_color: c(p.on_primary),
                border: border(Color::TRANSPARENT, 0.0, radius::MD),
                shadow: if hovered {
                    shadow_pop(dark)
                } else {
                    Shadow::default()
                },
                ..base
            },
            Btn::Danger => button::Style {
                background: Some(Background::Color(c(p.cal_red_fill))),
                border: border(c(p.cal_red_mark), 1.0, radius::MD),
                shadow: if hovered {
                    shadow_pop(dark)
                } else {
                    Shadow::default()
                },
                ..base
            },
            Btn::Ghost => button::Style {
                background: hovered.then(|| Background::Color(c(p.fill_hover))),
                text_color: c(if disabled { p.text_faint } else { p.text }),
                border: border(Color::TRANSPARENT, 0.0, radius::MD),
                ..base
            },
            Btn::Icon { active } => button::Style {
                background: ((hovered || active) && !disabled)
                    .then(|| Background::Color(c(p.fill_hover))),
                text_color: c(if disabled { p.text_faint } else { p.text }),
                border: border(Color::TRANSPARENT, 0.0, radius::MD),
                ..base
            },
            Btn::IconRaised => button::Style {
                background: (hovered && !disabled)
                    .then(|| Background::Color(c(p.fill_hover_raised))),
                text_color: c(if disabled { p.text_faint } else { p.text }),
                border: border(Color::TRANSPARENT, 0.0, radius::SM),
                ..base
            },
            Btn::MenuItem => button::Style {
                background: hovered.then(|| Background::Color(c(p.fill_hover))),
                border: border(Color::TRANSPARENT, 0.0, radius::MD),
                ..base
            },
        }
    }
}

pub fn is_light(p: &Palette) -> bool {
    // Light grounds are bright; the dark themes' grounds are under 40% luminance.
    let s = p.surface;
    (s.r as u32 + s.g as u32 + s.b as u32) > 3 * 128
}

/// A filled panel: popovers, menus, dialogs, the toast.
pub fn panel(p: &'static Palette, dialog: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(c(p.text)),
        background: Some(Background::Color(c(p.surface))),
        border: border(c(p.line_strong), 1.0, radius::LG),
        shadow: if dialog {
            shadow_dialog(!is_light(p))
        } else {
            shadow_pop(!is_light(p))
        },
        snap: true,
    }
}

pub fn ground(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(color)),
        ..container::Style::default()
    }
}

/// A raised track with a control border: segmented control, stepper.
pub fn track(p: &'static Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c(p.surface_raised))),
        border: border(c(p.border_control), 1.0, radius::MD),
        ..container::Style::default()
    }
}

pub fn text_input_style(
    p: &'static Palette,
    invalid: bool,
) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let focused = matches!(status, text_input::Status::Focused { .. });
        text_input::Style {
            background: Background::Color(c(p.surface_raised)),
            border: if invalid {
                border(c(p.cal_red_mark), 2.0, radius::MD)
            } else if focused {
                border(c(p.focus), 2.0, radius::MD)
            } else {
                border(c(p.border_control), 1.0, radius::MD)
            },
            icon: c(p.text),
            placeholder: c(p.text_faint),
            value: c(p.text),
            selection: c(p.selection),
        }
    }
}

/// A text input drawn without its own box, inside a field container.
pub fn bare_input(p: &'static Palette) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, _| text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        icon: c(p.text),
        placeholder: c(p.text_faint),
        value: c(p.text),
        selection: c(p.selection),
    }
}

pub fn field_box(p: &'static Palette, focused: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c(p.surface_raised))),
        border: if focused {
            border(c(p.focus), 2.0, radius::MD)
        } else {
            border(c(p.border_control), 1.0, radius::MD)
        },
        ..container::Style::default()
    }
}

/// A button that looks like an input: the date fields.
pub fn select_button(p: &'static Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| button::Style {
        background: Some(Background::Color(c(
            if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                p.fill_hover_raised
            } else {
                p.surface_raised
            },
        ))),
        text_color: c(p.text),
        border: border(c(p.border_control), 1.0, radius::MD),
        ..button::Style::default()
    }
}

pub fn text_editor_style(
    p: &'static Palette,
) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |_, status| text_editor::Style {
        background: Background::Color(c(p.surface_raised)),
        border: if matches!(status, text_editor::Status::Focused { .. }) {
            border(c(p.focus), 2.0, radius::MD)
        } else {
            border(c(p.border_control), 1.0, radius::MD)
        },
        placeholder: c(p.text_faint),
        value: c(p.text),
        selection: c(p.selection),
    }
}

pub fn pick_list_style(
    p: &'static Palette,
    bare: bool,
) -> impl Fn(&Theme, pick_list::Status) -> pick_list::Style {
    move |_, status| {
        let hovered = matches!(
            status,
            pick_list::Status::Hovered | pick_list::Status::Opened { .. }
        );
        pick_list::Style {
            text_color: c(p.text),
            placeholder_color: c(p.text_faint),
            handle_color: c(p.text),
            background: Background::Color(if bare {
                Color::TRANSPARENT
            } else if hovered {
                c(p.fill_hover_raised)
            } else {
                c(p.surface_raised)
            }),
            border: if bare {
                Border::default()
            } else {
                border(c(p.border_control), 1.0, radius::MD)
            },
        }
    }
}

pub fn menu_style(p: &'static Palette) -> impl Fn(&Theme) -> iced::overlay::menu::Style {
    move |_| iced::overlay::menu::Style {
        background: Background::Color(c(p.surface)),
        border: border(c(p.line_strong), 1.0, radius::LG),
        text_color: c(p.text),
        selected_text_color: c(p.text),
        selected_background: Background::Color(c(p.fill_hover)),
        shadow: shadow_pop(!is_light(p)),
    }
}

pub fn scrollable_style(
    p: &'static Palette,
) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |theme, status| {
        let mut s = scrollable::default(theme, status);
        let rail = scrollable::Rail {
            background: None,
            border: Border::default(),
            scroller: scrollable::Scroller {
                background: Background::Color(c(p.border_control)),
                border: border(Color::TRANSPARENT, 0.0, radius::FULL),
            },
        };
        s.vertical_rail = rail;
        s.horizontal_rail = rail;
        s.container = container::Style::default();
        s
    }
}

/// The swatch beside a calendar's name.
pub fn swatch<'a, M: 'a>(p: &'static Palette, col: Tint, size: f32) -> Element<'a, M> {
    container(iced::widget::Space::new())
        .width(size)
        .height(size)
        .style(move |_| container::Style {
            background: Some(Background::Color(cal_mark(p, col))),
            border: border(Color::TRANSPARENT, 0.0, radius::FULL),
            ..container::Style::default()
        })
        .into()
}

/// A key cap.
pub fn kbd<'a, M: 'a>(p: &'static Palette, label: &str) -> Element<'a, M> {
    container(styled(label.to_string(), tokens::text::TIME))
        .padding([1, 5])
        .height(20)
        .center_y(20)
        .style(move |_| container::Style {
            background: Some(Background::Color(c(p.surface_raised))),
            border: border(c(p.border_control), 1.0, radius::SM),
            shadow: Shadow {
                color: c(p.border_control),
                offset: Vector::new(0.0, 1.0),
                blur_radius: 0.0,
            },
            ..container::Style::default()
        })
        .into()
}

pub fn hairline<'a, M: 'a>(color: Color, horizontal: bool) -> Element<'a, M> {
    let r = container(iced::widget::Space::new()).style(ground(color));
    if horizontal {
        r.width(Length::Fill).height(1).into()
    } else {
        r.width(1).height(Length::Fill).into()
    }
}

#[cfg(test)]
mod tests {
    use iced::advanced::graphics::text::cosmic_text as ct;

    /// Every weight resolves to our fonts, with the machine's own fonts installed too.
    #[test]
    fn weights_stay_in_family() {
        let mut fs = ct::FontSystem::new();
        for face in super::font_faces() {
            fs.db_mut().load_font_data(face);
        }
        for (family, mono) in [
            (super::tokens::FONT_SANS, false),
            (super::tokens::FONT_MONO, true),
        ] {
            for w in super::WEIGHTS {
                let mut buf = ct::Buffer::new(&mut fs, ct::Metrics::new(16.0, 24.0));
                let attrs = ct::Attrs::new()
                    .family(ct::Family::Name(family))
                    .weight(ct::Weight(w));
                buf.set_text(
                    &mut fs,
                    "Call with 09:30",
                    &attrs,
                    ct::Shaping::Advanced,
                    None,
                );
                buf.shape_until_scroll(&mut fs, false);
                let run = buf.layout_runs().next().expect("a line");
                for g in run.glyphs {
                    let name = fs
                        .db()
                        .face(g.font_id)
                        .map(|f| f.post_script_name.clone())
                        .unwrap_or_default();
                    let want = if mono {
                        "AtkinsonHyperlegibleMono"
                    } else {
                        "AtkinsonHyperlegibleNext"
                    };
                    assert!(name.starts_with(want), "{family} {w}: drawn with {name}");
                }
            }
        }
    }
}
