// Everforest Calendar: design tokens as plain Rust. Generated from tokens.json; do not edit by hand.
// No dependencies. Colours are sRGB 0-255 with alpha 0.0-1.0; aliases are already resolved per theme.
// Lengths are logical pixels (f32). Map `Rgba` onto your toolkit's colour type in one place.

#![allow(dead_code)]

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self { r, g, b, a }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThemeId {
    Dark,
    DarkHard,
    DarkSoft,
    Light,
    LightHard,
    LightSoft,
}

impl ThemeId {
    pub const ALL: [ThemeId; 6] = [
        ThemeId::Dark,
        ThemeId::DarkHard,
        ThemeId::DarkSoft,
        ThemeId::Light,
        ThemeId::LightHard,
        ThemeId::LightSoft,
    ];
    pub const fn label(self) -> &'static str {
        match self {
            ThemeId::Dark => "Dark",
            ThemeId::DarkHard => "Dark Hard",
            ThemeId::DarkSoft => "Dark Soft",
            ThemeId::Light => "Light",
            ThemeId::LightHard => "Light Hard",
            ThemeId::LightSoft => "Light Soft",
        }
    }
    pub const fn is_dark(self) -> bool {
        matches!(self, ThemeId::Dark | ThemeId::DarkHard | ThemeId::DarkSoft)
    }
    pub const fn palette(self) -> &'static Palette {
        match self {
            ThemeId::Dark => &DARK,
            ThemeId::DarkHard => &DARK_HARD,
            ThemeId::DarkSoft => &DARK_SOFT,
            ThemeId::Light => &LIGHT,
            ThemeId::LightHard => &LIGHT_HARD,
            ThemeId::LightSoft => &LIGHT_SOFT,
        }
    }
}

/// Every colour token. Field docs repeat the usage note from the design system.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// Everforest bg_dim. The deepest ground: sidebar, weekend columns. Reach it through `surface-sunken`.
    pub bg_dim: Rgba,
    /// Everforest bg0. The default ground. Reach it through `surface`.
    pub bg0: Rgba,
    /// Everforest bg1. Field and control fills. Reach it through `surface-raised`.
    pub bg1: Rgba,
    /// Everforest bg2. Neutral event fill in dark themes (`cal-grey-fill`). Equals bg_dim in the light themes, so never rely on it against `surface-sunken`.
    pub bg2: Rgba,
    /// Everforest bg3. Kept for palette completeness; no calendar role.
    pub bg3: Rgba,
    /// Everforest bg4. Kept for palette completeness; no calendar role.
    pub bg4: Rgba,
    /// Everforest bg5. Kept for palette completeness; no calendar role.
    pub bg5: Rgba,
    /// Everforest bg_visual. A time range being dragged out or a draft event. Reach it through `selection`.
    pub bg_visual: Rgba,
    /// Everforest bg_red. Event fill for a red calendar and the destructive-confirm fill. Text on it is `text`.
    pub bg_red: Rgba,
    /// Everforest bg_yellow. Event fill for a yellow calendar. Text on it is `text`.
    pub bg_yellow: Rgba,
    /// Everforest bg_green. Event fill for a green calendar and the today marker. Text on it is `text`.
    pub bg_green: Rgba,
    /// Everforest bg_blue. Event fill for a blue calendar. Text on it is `text`.
    pub bg_blue: Rgba,
    /// Everforest bg_purple. Event fill for a purple calendar. Text on it is `text`.
    pub bg_purple: Rgba,
    /// Everforest fg. All primary text. Reach it through `text`.
    pub fg: Rgba,
    /// Everforest red. Marks only: the now line, the red calendar's start cap, the delete icon. Never text.
    pub red: Rgba,
    /// Everforest orange. Unassigned; kept for palette completeness. Never text.
    pub orange: Rgba,
    /// Everforest yellow. The yellow calendar's start cap. Never text: 2.1:1 on the light grounds.
    pub yellow: Rgba,
    /// Everforest green. The green calendar's start cap; the primary button fill in dark themes. Never text.
    pub green: Rgba,
    /// Everforest aqua. Unassigned; kept for palette completeness. Never text.
    pub aqua: Rgba,
    /// Everforest blue. The blue calendar's start cap. Never text.
    pub blue: Rgba,
    /// Everforest purple. The purple calendar's start cap. Never text.
    pub purple: Rgba,
    /// Everforest grey0. Kept for palette completeness; no calendar role.
    pub grey0: Rgba,
    /// Everforest grey1. Inactive text only (`text-faint`): days outside the month, disabled controls. Below 4.5:1 by design, so never for anything that must be read.
    pub grey1: Rgba,
    /// Everforest grey2. Secondary text and control borders in dark themes (`text-muted`, `border-control`).
    pub grey2: Rgba,
    /// The ground of the time grid, month grid, toolbar, popovers and dialogs.
    pub surface: Rgba,
    /// Sidebar and weekend columns. One step below `surface`.
    pub surface_sunken: Rgba,
    /// Fill of text fields, selects, the segmented control track and key caps. Text on it is `text`, never `text-muted`.
    pub surface_raised: Rgba,
    /// All text that must be read, on `surface`, `surface-sunken`, `surface-raised`, `fill-hover`, `selection`, `today-fill` and every `cal-*-fill`. 4.5:1 or better on each in Dark, Dark Hard, Light and Light Hard. The upstream values fall just short in two themes and are kept exact: Dark Soft reaches 4.45:1 on the green and blue fills, Light Soft 4.2 to 4.4:1 on everything but `surface`. Offer those two as softer options, not as the default.
    pub text: Rgba,
    /// Secondary text on `surface` and `surface-sunken` only: hour labels, weekday names, helper lines. Dark themes use grey2 (4.6:1 or better); the light themes have no grey that reaches 4.5:1, so it equals `text` there and hierarchy comes from weight and size.
    pub text_muted: Rgba,
    /// Inactive text only: days outside the shown month, disabled controls, placeholder text. 2.1 to 4.9:1 by design, so never for anything that must be read.
    pub text_faint: Rgba,
    /// Half-hour and quarter-hour lines in the time grid. fg at 7%.
    pub line_faint: Rgba,
    /// Hour lines, day separators, month cell borders. fg at 14%.
    pub line: Rgba,
    /// Week boundaries when more than seven days show, panel dividers, popover and dialog borders. fg at 30%.
    pub line_strong: Rgba,
    /// The 1px border of text fields, selects, checkboxes and quiet buttons. 3:1 or better against `surface` and `surface-raised` in every theme. Dark themes use grey2; the light greys fall short, so light themes use fg.
    pub border_control: Rgba,
    /// Hover fill for ghost buttons, rows and day cells that sit on `surface` or `surface-sunken`; also the band behind the visible days in the mini month. Text on it is `text`.
    pub fill_hover: Rgba,
    /// Hover fill for controls that already sit on `surface-raised` (fields, quiet buttons). Text on it is `text`.
    pub fill_hover_raised: Rgba,
    /// Fill of the one primary button per surface (New event, Save). Green in dark themes; the light greens cannot carry text, so light themes use fg.
    pub primary: Rgba,
    /// Text and icons on `primary`. 4.6:1 or better in every theme.
    pub on_primary: Rgba,
    /// A time range being dragged out, and a draft event before it is saved. Text on it is `text`.
    pub selection: Rgba,
    /// Pill behind today's date in day headers, the month grid and the mini month. Always paired with weight 700.
    pub today_fill: Rgba,
    /// The current-time line and its dot. 3:1 or better on `surface` in every theme but Light Soft (2.7:1); the time itself is always written in the gutter as well.
    pub now: Rgba,
    /// Keyboard focus ring: 2px solid, 2px offset. 4.1:1 or better on every ground in every theme.
    pub focus: Rgba,
    /// Layer behind a dialog. Dark: bg_dim (hard) at 60%. Light: fg at 35%.
    pub scrim: Rgba,
    /// Event fill for a red calendar. Text on it is `text`.
    pub cal_red_fill: Rgba,
    /// Start cap and legend swatch for a red calendar. A mark, never text; the calendar's name is always shown beside it in the popover and sidebar.
    pub cal_red_mark: Rgba,
    /// Event fill for a yellow calendar. Text on it is `text`.
    pub cal_yellow_fill: Rgba,
    /// Start cap and legend swatch for a yellow calendar. A mark, never text; the calendar's name is always shown beside it in the popover and sidebar.
    pub cal_yellow_mark: Rgba,
    /// Event fill for a green calendar. Text on it is `text`.
    pub cal_green_fill: Rgba,
    /// Start cap and legend swatch for a green calendar. A mark, never text; the calendar's name is always shown beside it in the popover and sidebar.
    pub cal_green_mark: Rgba,
    /// Event fill for a blue calendar. Text on it is `text`.
    pub cal_blue_fill: Rgba,
    /// Start cap and legend swatch for a blue calendar. A mark, never text; the calendar's name is always shown beside it in the popover and sidebar.
    pub cal_blue_mark: Rgba,
    /// Event fill for a purple calendar. Text on it is `text`.
    pub cal_purple_fill: Rgba,
    /// Start cap and legend swatch for a purple calendar. A mark, never text; the calendar's name is always shown beside it in the popover and sidebar.
    pub cal_purple_mark: Rgba,
    /// Event fill for the neutral calendar. Always drawn with a 1px `line-strong` outline so it separates from the ground.
    pub cal_grey_fill: Rgba,
    /// Start cap and legend swatch for the neutral calendar.
    pub cal_grey_mark: Rgba,
}

pub const DARK: Palette = Palette {
    bg_dim: Rgba::new(35, 42, 46, 1.00),
    bg0: Rgba::new(45, 53, 59, 1.00),
    bg1: Rgba::new(52, 63, 68, 1.00),
    bg2: Rgba::new(61, 72, 77, 1.00),
    bg3: Rgba::new(71, 82, 88, 1.00),
    bg4: Rgba::new(79, 88, 94, 1.00),
    bg5: Rgba::new(86, 99, 95, 1.00),
    bg_visual: Rgba::new(84, 58, 72, 1.00),
    bg_red: Rgba::new(81, 64, 69, 1.00),
    bg_yellow: Rgba::new(77, 76, 67, 1.00),
    bg_green: Rgba::new(66, 80, 71, 1.00),
    bg_blue: Rgba::new(58, 81, 93, 1.00),
    bg_purple: Rgba::new(74, 68, 78, 1.00),
    fg: Rgba::new(211, 198, 170, 1.00),
    red: Rgba::new(230, 126, 128, 1.00),
    orange: Rgba::new(230, 152, 117, 1.00),
    yellow: Rgba::new(219, 188, 127, 1.00),
    green: Rgba::new(167, 192, 128, 1.00),
    aqua: Rgba::new(131, 192, 146, 1.00),
    blue: Rgba::new(127, 187, 179, 1.00),
    purple: Rgba::new(214, 153, 182, 1.00),
    grey0: Rgba::new(122, 132, 120, 1.00),
    grey1: Rgba::new(133, 146, 137, 1.00),
    grey2: Rgba::new(157, 169, 160, 1.00),
    surface: Rgba::new(45, 53, 59, 1.00),
    surface_sunken: Rgba::new(35, 42, 46, 1.00),
    surface_raised: Rgba::new(52, 63, 68, 1.00),
    text: Rgba::new(211, 198, 170, 1.00),
    text_muted: Rgba::new(157, 169, 160, 1.00),
    text_faint: Rgba::new(133, 146, 137, 1.00),
    line_faint: Rgba::new(211, 198, 170, 0.07),
    line: Rgba::new(211, 198, 170, 0.14),
    line_strong: Rgba::new(211, 198, 170, 0.30),
    border_control: Rgba::new(157, 169, 160, 1.00),
    fill_hover: Rgba::new(52, 63, 68, 1.00),
    fill_hover_raised: Rgba::new(61, 72, 77, 1.00),
    primary: Rgba::new(167, 192, 128, 1.00),
    on_primary: Rgba::new(35, 42, 46, 1.00),
    selection: Rgba::new(84, 58, 72, 1.00),
    today_fill: Rgba::new(66, 80, 71, 1.00),
    now: Rgba::new(230, 126, 128, 1.00),
    focus: Rgba::new(211, 198, 170, 1.00),
    scrim: Rgba::new(30, 35, 38, 0.60),
    cal_red_fill: Rgba::new(81, 64, 69, 1.00),
    cal_red_mark: Rgba::new(230, 126, 128, 1.00),
    cal_yellow_fill: Rgba::new(77, 76, 67, 1.00),
    cal_yellow_mark: Rgba::new(219, 188, 127, 1.00),
    cal_green_fill: Rgba::new(66, 80, 71, 1.00),
    cal_green_mark: Rgba::new(167, 192, 128, 1.00),
    cal_blue_fill: Rgba::new(58, 81, 93, 1.00),
    cal_blue_mark: Rgba::new(127, 187, 179, 1.00),
    cal_purple_fill: Rgba::new(74, 68, 78, 1.00),
    cal_purple_mark: Rgba::new(214, 153, 182, 1.00),
    cal_grey_fill: Rgba::new(61, 72, 77, 1.00),
    cal_grey_mark: Rgba::new(133, 146, 137, 1.00),
};

pub const DARK_HARD: Palette = Palette {
    bg_dim: Rgba::new(30, 35, 38, 1.00),
    bg0: Rgba::new(39, 46, 51, 1.00),
    bg1: Rgba::new(46, 56, 60, 1.00),
    bg2: Rgba::new(55, 65, 69, 1.00),
    bg3: Rgba::new(65, 75, 80, 1.00),
    bg4: Rgba::new(73, 81, 86, 1.00),
    bg5: Rgba::new(79, 91, 88, 1.00),
    bg_visual: Rgba::new(76, 55, 67, 1.00),
    bg_red: Rgba::new(73, 59, 64, 1.00),
    bg_yellow: Rgba::new(69, 68, 60, 1.00),
    bg_green: Rgba::new(60, 72, 65, 1.00),
    bg_blue: Rgba::new(56, 75, 85, 1.00),
    bg_purple: Rgba::new(70, 63, 72, 1.00),
    fg: Rgba::new(211, 198, 170, 1.00),
    red: Rgba::new(230, 126, 128, 1.00),
    orange: Rgba::new(230, 152, 117, 1.00),
    yellow: Rgba::new(219, 188, 127, 1.00),
    green: Rgba::new(167, 192, 128, 1.00),
    aqua: Rgba::new(131, 192, 146, 1.00),
    blue: Rgba::new(127, 187, 179, 1.00),
    purple: Rgba::new(214, 153, 182, 1.00),
    grey0: Rgba::new(122, 132, 120, 1.00),
    grey1: Rgba::new(133, 146, 137, 1.00),
    grey2: Rgba::new(157, 169, 160, 1.00),
    surface: Rgba::new(39, 46, 51, 1.00),
    surface_sunken: Rgba::new(30, 35, 38, 1.00),
    surface_raised: Rgba::new(46, 56, 60, 1.00),
    text: Rgba::new(211, 198, 170, 1.00),
    text_muted: Rgba::new(157, 169, 160, 1.00),
    text_faint: Rgba::new(133, 146, 137, 1.00),
    line_faint: Rgba::new(211, 198, 170, 0.07),
    line: Rgba::new(211, 198, 170, 0.14),
    line_strong: Rgba::new(211, 198, 170, 0.30),
    border_control: Rgba::new(157, 169, 160, 1.00),
    fill_hover: Rgba::new(46, 56, 60, 1.00),
    fill_hover_raised: Rgba::new(55, 65, 69, 1.00),
    primary: Rgba::new(167, 192, 128, 1.00),
    on_primary: Rgba::new(30, 35, 38, 1.00),
    selection: Rgba::new(76, 55, 67, 1.00),
    today_fill: Rgba::new(60, 72, 65, 1.00),
    now: Rgba::new(230, 126, 128, 1.00),
    focus: Rgba::new(211, 198, 170, 1.00),
    scrim: Rgba::new(30, 35, 38, 0.60),
    cal_red_fill: Rgba::new(73, 59, 64, 1.00),
    cal_red_mark: Rgba::new(230, 126, 128, 1.00),
    cal_yellow_fill: Rgba::new(69, 68, 60, 1.00),
    cal_yellow_mark: Rgba::new(219, 188, 127, 1.00),
    cal_green_fill: Rgba::new(60, 72, 65, 1.00),
    cal_green_mark: Rgba::new(167, 192, 128, 1.00),
    cal_blue_fill: Rgba::new(56, 75, 85, 1.00),
    cal_blue_mark: Rgba::new(127, 187, 179, 1.00),
    cal_purple_fill: Rgba::new(70, 63, 72, 1.00),
    cal_purple_mark: Rgba::new(214, 153, 182, 1.00),
    cal_grey_fill: Rgba::new(55, 65, 69, 1.00),
    cal_grey_mark: Rgba::new(133, 146, 137, 1.00),
};

pub const DARK_SOFT: Palette = Palette {
    bg_dim: Rgba::new(41, 49, 54, 1.00),
    bg0: Rgba::new(51, 60, 67, 1.00),
    bg1: Rgba::new(58, 70, 76, 1.00),
    bg2: Rgba::new(67, 79, 85, 1.00),
    bg3: Rgba::new(77, 89, 96, 1.00),
    bg4: Rgba::new(85, 95, 102, 1.00),
    bg5: Rgba::new(93, 107, 102, 1.00),
    bg_visual: Rgba::new(92, 63, 79, 1.00),
    bg_red: Rgba::new(89, 70, 76, 1.00),
    bg_yellow: Rgba::new(85, 84, 74, 1.00),
    bg_green: Rgba::new(72, 88, 78, 1.00),
    bg_blue: Rgba::new(63, 88, 101, 1.00),
    bg_purple: Rgba::new(78, 73, 83, 1.00),
    fg: Rgba::new(211, 198, 170, 1.00),
    red: Rgba::new(230, 126, 128, 1.00),
    orange: Rgba::new(230, 152, 117, 1.00),
    yellow: Rgba::new(219, 188, 127, 1.00),
    green: Rgba::new(167, 192, 128, 1.00),
    aqua: Rgba::new(131, 192, 146, 1.00),
    blue: Rgba::new(127, 187, 179, 1.00),
    purple: Rgba::new(214, 153, 182, 1.00),
    grey0: Rgba::new(122, 132, 120, 1.00),
    grey1: Rgba::new(133, 146, 137, 1.00),
    grey2: Rgba::new(157, 169, 160, 1.00),
    surface: Rgba::new(51, 60, 67, 1.00),
    surface_sunken: Rgba::new(41, 49, 54, 1.00),
    surface_raised: Rgba::new(58, 70, 76, 1.00),
    text: Rgba::new(211, 198, 170, 1.00),
    text_muted: Rgba::new(157, 169, 160, 1.00),
    text_faint: Rgba::new(133, 146, 137, 1.00),
    line_faint: Rgba::new(211, 198, 170, 0.07),
    line: Rgba::new(211, 198, 170, 0.14),
    line_strong: Rgba::new(211, 198, 170, 0.30),
    border_control: Rgba::new(157, 169, 160, 1.00),
    fill_hover: Rgba::new(58, 70, 76, 1.00),
    fill_hover_raised: Rgba::new(67, 79, 85, 1.00),
    primary: Rgba::new(167, 192, 128, 1.00),
    on_primary: Rgba::new(41, 49, 54, 1.00),
    selection: Rgba::new(92, 63, 79, 1.00),
    today_fill: Rgba::new(72, 88, 78, 1.00),
    now: Rgba::new(230, 126, 128, 1.00),
    focus: Rgba::new(211, 198, 170, 1.00),
    scrim: Rgba::new(30, 35, 38, 0.60),
    cal_red_fill: Rgba::new(89, 70, 76, 1.00),
    cal_red_mark: Rgba::new(230, 126, 128, 1.00),
    cal_yellow_fill: Rgba::new(85, 84, 74, 1.00),
    cal_yellow_mark: Rgba::new(219, 188, 127, 1.00),
    cal_green_fill: Rgba::new(72, 88, 78, 1.00),
    cal_green_mark: Rgba::new(167, 192, 128, 1.00),
    cal_blue_fill: Rgba::new(63, 88, 101, 1.00),
    cal_blue_mark: Rgba::new(127, 187, 179, 1.00),
    cal_purple_fill: Rgba::new(78, 73, 83, 1.00),
    cal_purple_mark: Rgba::new(214, 153, 182, 1.00),
    cal_grey_fill: Rgba::new(67, 79, 85, 1.00),
    cal_grey_mark: Rgba::new(133, 146, 137, 1.00),
};

pub const LIGHT: Palette = Palette {
    bg_dim: Rgba::new(239, 235, 212, 1.00),
    bg0: Rgba::new(253, 246, 227, 1.00),
    bg1: Rgba::new(244, 240, 217, 1.00),
    bg2: Rgba::new(239, 235, 212, 1.00),
    bg3: Rgba::new(230, 226, 204, 1.00),
    bg4: Rgba::new(224, 220, 199, 1.00),
    bg5: Rgba::new(189, 195, 175, 1.00),
    bg_visual: Rgba::new(234, 237, 200, 1.00),
    bg_red: Rgba::new(253, 227, 218, 1.00),
    bg_yellow: Rgba::new(250, 237, 205, 1.00),
    bg_green: Rgba::new(240, 241, 210, 1.00),
    bg_blue: Rgba::new(233, 240, 233, 1.00),
    bg_purple: Rgba::new(250, 232, 226, 1.00),
    fg: Rgba::new(92, 106, 114, 1.00),
    red: Rgba::new(248, 85, 82, 1.00),
    orange: Rgba::new(245, 125, 38, 1.00),
    yellow: Rgba::new(223, 160, 0, 1.00),
    green: Rgba::new(141, 161, 1, 1.00),
    aqua: Rgba::new(53, 167, 124, 1.00),
    blue: Rgba::new(58, 148, 197, 1.00),
    purple: Rgba::new(223, 105, 186, 1.00),
    grey0: Rgba::new(166, 176, 160, 1.00),
    grey1: Rgba::new(147, 159, 145, 1.00),
    grey2: Rgba::new(130, 145, 129, 1.00),
    surface: Rgba::new(253, 246, 227, 1.00),
    surface_sunken: Rgba::new(239, 235, 212, 1.00),
    surface_raised: Rgba::new(244, 240, 217, 1.00),
    text: Rgba::new(92, 106, 114, 1.00),
    text_muted: Rgba::new(92, 106, 114, 1.00),
    text_faint: Rgba::new(147, 159, 145, 1.00),
    line_faint: Rgba::new(92, 106, 114, 0.07),
    line: Rgba::new(92, 106, 114, 0.14),
    line_strong: Rgba::new(92, 106, 114, 0.30),
    border_control: Rgba::new(92, 106, 114, 1.00),
    fill_hover: Rgba::new(244, 240, 217, 1.00),
    fill_hover_raised: Rgba::new(239, 235, 212, 1.00),
    primary: Rgba::new(92, 106, 114, 1.00),
    on_primary: Rgba::new(253, 246, 227, 1.00),
    selection: Rgba::new(234, 237, 200, 1.00),
    today_fill: Rgba::new(240, 241, 210, 1.00),
    now: Rgba::new(248, 85, 82, 1.00),
    focus: Rgba::new(92, 106, 114, 1.00),
    scrim: Rgba::new(92, 106, 114, 0.35),
    cal_red_fill: Rgba::new(253, 227, 218, 1.00),
    cal_red_mark: Rgba::new(248, 85, 82, 1.00),
    cal_yellow_fill: Rgba::new(250, 237, 205, 1.00),
    cal_yellow_mark: Rgba::new(223, 160, 0, 1.00),
    cal_green_fill: Rgba::new(240, 241, 210, 1.00),
    cal_green_mark: Rgba::new(141, 161, 1, 1.00),
    cal_blue_fill: Rgba::new(233, 240, 233, 1.00),
    cal_blue_mark: Rgba::new(58, 148, 197, 1.00),
    cal_purple_fill: Rgba::new(250, 232, 226, 1.00),
    cal_purple_mark: Rgba::new(223, 105, 186, 1.00),
    cal_grey_fill: Rgba::new(244, 240, 217, 1.00),
    cal_grey_mark: Rgba::new(147, 159, 145, 1.00),
};

pub const LIGHT_HARD: Palette = Palette {
    bg_dim: Rgba::new(242, 239, 223, 1.00),
    bg0: Rgba::new(255, 251, 239, 1.00),
    bg1: Rgba::new(248, 245, 228, 1.00),
    bg2: Rgba::new(242, 239, 223, 1.00),
    bg3: Rgba::new(237, 234, 218, 1.00),
    bg4: Rgba::new(232, 229, 213, 1.00),
    bg5: Rgba::new(190, 197, 178, 1.00),
    bg_visual: Rgba::new(240, 242, 212, 1.00),
    bg_red: Rgba::new(255, 231, 222, 1.00),
    bg_yellow: Rgba::new(254, 242, 213, 1.00),
    bg_green: Rgba::new(243, 245, 217, 1.00),
    bg_blue: Rgba::new(236, 245, 237, 1.00),
    bg_purple: Rgba::new(252, 236, 237, 1.00),
    fg: Rgba::new(92, 106, 114, 1.00),
    red: Rgba::new(248, 85, 82, 1.00),
    orange: Rgba::new(245, 125, 38, 1.00),
    yellow: Rgba::new(223, 160, 0, 1.00),
    green: Rgba::new(141, 161, 1, 1.00),
    aqua: Rgba::new(53, 167, 124, 1.00),
    blue: Rgba::new(58, 148, 197, 1.00),
    purple: Rgba::new(223, 105, 186, 1.00),
    grey0: Rgba::new(166, 176, 160, 1.00),
    grey1: Rgba::new(147, 159, 145, 1.00),
    grey2: Rgba::new(130, 145, 129, 1.00),
    surface: Rgba::new(255, 251, 239, 1.00),
    surface_sunken: Rgba::new(242, 239, 223, 1.00),
    surface_raised: Rgba::new(248, 245, 228, 1.00),
    text: Rgba::new(92, 106, 114, 1.00),
    text_muted: Rgba::new(92, 106, 114, 1.00),
    text_faint: Rgba::new(147, 159, 145, 1.00),
    line_faint: Rgba::new(92, 106, 114, 0.07),
    line: Rgba::new(92, 106, 114, 0.14),
    line_strong: Rgba::new(92, 106, 114, 0.30),
    border_control: Rgba::new(92, 106, 114, 1.00),
    fill_hover: Rgba::new(248, 245, 228, 1.00),
    fill_hover_raised: Rgba::new(242, 239, 223, 1.00),
    primary: Rgba::new(92, 106, 114, 1.00),
    on_primary: Rgba::new(255, 251, 239, 1.00),
    selection: Rgba::new(240, 242, 212, 1.00),
    today_fill: Rgba::new(243, 245, 217, 1.00),
    now: Rgba::new(248, 85, 82, 1.00),
    focus: Rgba::new(92, 106, 114, 1.00),
    scrim: Rgba::new(92, 106, 114, 0.35),
    cal_red_fill: Rgba::new(255, 231, 222, 1.00),
    cal_red_mark: Rgba::new(248, 85, 82, 1.00),
    cal_yellow_fill: Rgba::new(254, 242, 213, 1.00),
    cal_yellow_mark: Rgba::new(223, 160, 0, 1.00),
    cal_green_fill: Rgba::new(243, 245, 217, 1.00),
    cal_green_mark: Rgba::new(141, 161, 1, 1.00),
    cal_blue_fill: Rgba::new(236, 245, 237, 1.00),
    cal_blue_mark: Rgba::new(58, 148, 197, 1.00),
    cal_purple_fill: Rgba::new(252, 236, 237, 1.00),
    cal_purple_mark: Rgba::new(223, 105, 186, 1.00),
    cal_grey_fill: Rgba::new(248, 245, 228, 1.00),
    cal_grey_mark: Rgba::new(147, 159, 145, 1.00),
};

pub const LIGHT_SOFT: Palette = Palette {
    bg_dim: Rgba::new(229, 223, 197, 1.00),
    bg0: Rgba::new(243, 234, 211, 1.00),
    bg1: Rgba::new(234, 228, 202, 1.00),
    bg2: Rgba::new(229, 223, 197, 1.00),
    bg3: Rgba::new(221, 216, 190, 1.00),
    bg4: Rgba::new(216, 211, 186, 1.00),
    bg5: Rgba::new(185, 192, 171, 1.00),
    bg_visual: Rgba::new(225, 228, 189, 1.00),
    bg_red: Rgba::new(250, 219, 208, 1.00),
    bg_yellow: Rgba::new(241, 228, 197, 1.00),
    bg_green: Rgba::new(229, 230, 197, 1.00),
    bg_blue: Rgba::new(225, 231, 221, 1.00),
    bg_purple: Rgba::new(241, 221, 212, 1.00),
    fg: Rgba::new(92, 106, 114, 1.00),
    red: Rgba::new(248, 85, 82, 1.00),
    orange: Rgba::new(245, 125, 38, 1.00),
    yellow: Rgba::new(223, 160, 0, 1.00),
    green: Rgba::new(141, 161, 1, 1.00),
    aqua: Rgba::new(53, 167, 124, 1.00),
    blue: Rgba::new(58, 148, 197, 1.00),
    purple: Rgba::new(223, 105, 186, 1.00),
    grey0: Rgba::new(166, 176, 160, 1.00),
    grey1: Rgba::new(147, 159, 145, 1.00),
    grey2: Rgba::new(130, 145, 129, 1.00),
    surface: Rgba::new(243, 234, 211, 1.00),
    surface_sunken: Rgba::new(229, 223, 197, 1.00),
    surface_raised: Rgba::new(234, 228, 202, 1.00),
    text: Rgba::new(92, 106, 114, 1.00),
    text_muted: Rgba::new(92, 106, 114, 1.00),
    text_faint: Rgba::new(147, 159, 145, 1.00),
    line_faint: Rgba::new(92, 106, 114, 0.07),
    line: Rgba::new(92, 106, 114, 0.14),
    line_strong: Rgba::new(92, 106, 114, 0.30),
    border_control: Rgba::new(92, 106, 114, 1.00),
    fill_hover: Rgba::new(234, 228, 202, 1.00),
    fill_hover_raised: Rgba::new(229, 223, 197, 1.00),
    primary: Rgba::new(92, 106, 114, 1.00),
    on_primary: Rgba::new(243, 234, 211, 1.00),
    selection: Rgba::new(225, 228, 189, 1.00),
    today_fill: Rgba::new(229, 230, 197, 1.00),
    now: Rgba::new(248, 85, 82, 1.00),
    focus: Rgba::new(92, 106, 114, 1.00),
    scrim: Rgba::new(92, 106, 114, 0.35),
    cal_red_fill: Rgba::new(250, 219, 208, 1.00),
    cal_red_mark: Rgba::new(248, 85, 82, 1.00),
    cal_yellow_fill: Rgba::new(241, 228, 197, 1.00),
    cal_yellow_mark: Rgba::new(223, 160, 0, 1.00),
    cal_green_fill: Rgba::new(229, 230, 197, 1.00),
    cal_green_mark: Rgba::new(141, 161, 1, 1.00),
    cal_blue_fill: Rgba::new(225, 231, 221, 1.00),
    cal_blue_mark: Rgba::new(58, 148, 197, 1.00),
    cal_purple_fill: Rgba::new(241, 221, 212, 1.00),
    cal_purple_mark: Rgba::new(223, 105, 186, 1.00),
    cal_grey_fill: Rgba::new(234, 228, 202, 1.00),
    cal_grey_mark: Rgba::new(147, 159, 145, 1.00),
};

/// The six calendar colours an event can take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CalColor {
    Red,
    Yellow,
    Green,
    Blue,
    Purple,
    Grey,
}

impl Palette {
    /// (fill, mark) for a calendar colour. Text on the fill is always `self.text`.
    pub const fn cal(&self, c: CalColor) -> (Rgba, Rgba) {
        match c {
            CalColor::Red => (self.cal_red_fill, self.cal_red_mark),
            CalColor::Yellow => (self.cal_yellow_fill, self.cal_yellow_mark),
            CalColor::Green => (self.cal_green_fill, self.cal_green_mark),
            CalColor::Blue => (self.cal_blue_fill, self.cal_blue_mark),
            CalColor::Purple => (self.cal_purple_fill, self.cal_purple_mark),
            CalColor::Grey => (self.cal_grey_fill, self.cal_grey_mark),
        }
    }
}

pub mod space {
    /// Gap between side-by-side overlapping events; start-cap thickness is 3px, not a spacing step.
    pub const SHALF: f32 = 2.0;
    /// Inner padding of an event block; gap between an icon and its label.
    pub const S1: f32 = 4.0;
    /// Gap between controls in the toolbar; padding of chips and menu rows.
    pub const S2: f32 = 8.0;
    /// Padding of popovers; gap between form rows.
    pub const S3: f32 = 12.0;
    /// Sidebar and dialog padding.
    pub const S4: f32 = 16.0;
    /// Gap between dialog sections; cover margins.
    pub const S6: f32 = 24.0;
    /// Largest step: empty-state padding.
    pub const S8: f32 = 32.0;
}

pub mod radius {
    /// Event blocks, chips, checkboxes, key caps.
    pub const SM: f32 = 4.0;
    /// Buttons, fields, segmented control.
    pub const MD: f32 = 6.0;
    /// Popovers, dialogs, menus.
    pub const LG: f32 = 10.0;
    /// The today pill, calendar swatches, switch track.
    pub const FULL: f32 = 999.0;
}

pub mod size {
    /// Toolbar height.
    pub const TOOLBAR_H: f32 = 52.0;
    /// Sidebar width when open.
    pub const SIDEBAR_W: f32 = 248.0;
    /// The task list beside the grid.
    pub const TASKS_W: f32 = 320.0;
    /// Width of the hour-label gutter left of the day columns.
    pub const GUTTER_W: f32 = 56.0;
    /// Height of the day header row.
    pub const DAY_HEADER_H: f32 = 56.0;
    /// Height of one lane in the all-day strip and of one chip row in the month grid.
    pub const ALLDAY_ROW_H: f32 = 22.0;
    /// Height of buttons, fields and the segmented control.
    pub const CONTROL_H: f32 = 32.0;
    /// Height of compact icon buttons inside popovers and steppers.
    pub const CONTROL_H_SM: f32 = 24.0;
    /// Vertical zoom floor: one hour is 24px, a whole day is 576px.
    pub const HOUR_H_MIN: f32 = 24.0;
    /// Vertical zoom default.
    pub const HOUR_H_DEFAULT: f32 = 48.0;
    /// Vertical zoom ceiling: five minutes is 16px.
    pub const HOUR_H_MAX: f32 = 192.0;
    /// No event is drawn shorter than this, so every event keeps one line of text however far the hours are zoomed out.
    pub const EVENT_MIN_H: f32 = 16.0;
}

/// A text style. `mono` selects Atkinson Hyperlegible Mono, otherwise Atkinson Hyperlegible Next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub line_height: f32,
    pub weight: u16,
    pub mono: bool,
    pub letter_spacing_em: f32,
}

pub mod text {
    use super::TextStyle;
    /// The visible period in the toolbar. One per window.
    pub const TITLE: TextStyle = TextStyle {
        size: 20.0,
        line_height: 28.0,
        weight: 700,
        mono: false,
        letter_spacing_em: 0.00,
    };
    /// Dialog titles and the event title in the popover.
    pub const HEADING: TextStyle = TextStyle {
        size: 16.0,
        line_height: 24.0,
        weight: 700,
        mono: false,
        letter_spacing_em: 0.00,
    };
    /// The date in a day header. Weight 700 on today.
    pub const DAY_NUMBER: TextStyle = TextStyle {
        size: 20.0,
        line_height: 24.0,
        weight: 600,
        mono: false,
        letter_spacing_em: 0.00,
    };
    /// Descriptions, field values, menu items.
    pub const BODY: TextStyle = TextStyle {
        size: 14.0,
        line_height: 20.0,
        weight: 400,
        mono: false,
        letter_spacing_em: 0.00,
    };
    /// Button labels and emphasised values.
    pub const BODY_STRONG: TextStyle = TextStyle {
        size: 14.0,
        line_height: 20.0,
        weight: 600,
        mono: false,
        letter_spacing_em: 0.00,
    };
    /// The title inside an event block or chip.
    pub const EVENT_TITLE: TextStyle = TextStyle {
        size: 13.0,
        line_height: 16.0,
        weight: 600,
        mono: false,
        letter_spacing_em: 0.00,
    };
    /// Location and description excerpts inside tall event blocks; sidebar rows.
    pub const SMALL: TextStyle = TextStyle {
        size: 13.0,
        line_height: 18.0,
        weight: 400,
        mono: false,
        letter_spacing_em: 0.00,
    };
    /// Field labels, weekday names, section headers. Sentence case, never all caps.
    pub const LABEL: TextStyle = TextStyle {
        size: 12.0,
        line_height: 16.0,
        weight: 600,
        mono: false,
        letter_spacing_em: 0.02,
    };
    /// Helper lines and summaries. 12px is the floor: nothing in the product is set smaller.
    pub const CAPTION: TextStyle = TextStyle {
        size: 12.0,
        line_height: 16.0,
        weight: 400,
        mono: false,
        letter_spacing_em: 0.00,
    };
    /// Every clock time in the grid: hour labels, event times, the now label.
    pub const TIME: TextStyle = TextStyle {
        size: 12.0,
        line_height: 16.0,
        weight: 500,
        mono: true,
        letter_spacing_em: 0.00,
    };
    /// Time and number fields in the editor, zoom read-outs.
    pub const TIME_FIELD: TextStyle = TextStyle {
        size: 14.0,
        line_height: 20.0,
        weight: 500,
        mono: true,
        letter_spacing_em: 0.00,
    };
}

pub const FONT_SANS: &str = "Atkinson Hyperlegible Next";
pub const FONT_MONO: &str = "Atkinson Hyperlegible Mono";

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_theme_resolves() {
        for t in ThemeId::ALL {
            let p = t.palette();
            assert_eq!(p.surface, p.bg0);
            assert_eq!(p.text, p.fg);
            let (fill, _) = p.cal(CalColor::Green);
            assert_eq!(fill, p.bg_green);
        }
    }
}
