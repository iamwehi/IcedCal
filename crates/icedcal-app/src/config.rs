//! `config.toml`: preferences, custom themes and accounts. People edit it by hand, and the
//! Settings dialog edits it too, through `toml_edit` so comments and layout survive.
//!
//! ```toml
//! theme = "dark"          # dark, dark-hard, dark-soft, light, light-hard, light-soft, or a key below
//! week_start = "monday"
//! clock = "24h"           # or "12h"
//!
//! [reminders]
//! notifications = true    # show reminders as notifications while IcedCal runs
//! timed = "15m"           # added to new events: "none", "10m", "1h", "1d", "1w" before
//! all_day = "none"        # added to new all-day events: "09:00" on the day, "1d 09:00"
//!
//! [themes.dusk]
//! name = "Dusk"           # shown in the theme list; the key if left out
//! base = "dark"           # the theme to start from
//! surface = "#232a2e"     # any colour token, as #rgb, #rrggbb or #rrggbbaa
//! green = "#9fc282"       # a base colour also moves the roles drawn from it
//!
//! [[accounts]]
//! name = "Fastmail"
//! url = "https://caldav.fastmail.com/"
//! username = "me@fastmail.com"
//! password = "app-password"
//! ```

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use toml_edit::{DocumentMut, Item, Table, value};

use crate::colors::parse_hex;
use crate::dates::WD_LONG;
use crate::reminders::{self, Defaults};
use crate::settings::theme_key;
use crate::theme::{Palette, Rgba, ThemeId};

macro_rules! palette_fields {
    ($($f:ident),* $(,)?) => {
        const FIELDS: &[&str] = &[$(stringify!($f)),*];

        fn field_mut<'a>(p: &'a mut Palette, name: &str) -> Option<&'a mut Rgba> {
            match name {
                $(stringify!($f) => Some(&mut p.$f),)*
                _ => None,
            }
        }
    };
}

palette_fields!(
    bg_dim,
    bg0,
    bg1,
    bg2,
    bg3,
    bg4,
    bg5,
    bg_visual,
    bg_red,
    bg_yellow,
    bg_green,
    bg_blue,
    bg_purple,
    fg,
    red,
    orange,
    yellow,
    green,
    aqua,
    blue,
    purple,
    grey0,
    grey1,
    grey2,
    surface,
    surface_sunken,
    surface_raised,
    text,
    text_muted,
    text_faint,
    line_faint,
    line,
    line_strong,
    border_control,
    fill_hover,
    fill_hover_raised,
    primary,
    on_primary,
    selection,
    today_fill,
    now,
    focus,
    scrim,
    cal_red_fill,
    cal_red_mark,
    cal_yellow_fill,
    cal_yellow_mark,
    cal_green_fill,
    cal_green_mark,
    cal_blue_fill,
    cal_blue_mark,
    cal_purple_fill,
    cal_purple_mark,
    cal_grey_fill,
    cal_grey_mark,
);

/// The Everforest base colours. Every other token is a role, and in each built-in theme
/// a role is one of these, sometimes at lower alpha.
const BASES: usize = 24;

fn get(p: &Palette, name: &str) -> Rgba {
    let mut copy = *p;
    *field_mut(&mut copy, name).expect("a palette field")
}

/// A theme from `[themes.<key>]`.
#[derive(Clone, Debug)]
pub struct CustomTheme {
    pub key: String,
    pub name: String,
    pub palette: &'static Palette,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountDef {
    pub name: String,
    pub url: String,
    pub username: String,
    pub password: String,
}

impl AccountDef {
    /// Stable while the server and user stay the same, so a rename keeps the local copy.
    pub fn id(&self) -> String {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in self
            .url
            .trim_end_matches('/')
            .bytes()
            .chain([b'\n'])
            .chain(self.username.bytes())
        {
            h ^= b as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
        }
        format!("{h:016x}")
    }
}

/// What `config.toml` says, after checking. Mistakes go to `problems`; whatever is
/// still usable is kept.
#[derive(Clone, Debug)]
pub struct Config {
    pub theme: String,
    pub week_start: usize,
    pub h24: bool,
    pub themes: Vec<CustomTheme>,
    pub accounts: Vec<AccountDef>,
    pub reminders: Defaults,
    pub problems: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            theme: "dark".into(),
            week_start: 0,
            h24: true,
            themes: Vec::new(),
            accounts: Vec::new(),
            reminders: Defaults::default(),
            problems: Vec::new(),
        }
    }
}

/// A theme the list offers: built in, or from the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeOption {
    pub key: String,
    pub name: String,
}

impl std::fmt::Display for ThemeOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

impl Config {
    pub fn palette(&self, key: &str) -> &'static Palette {
        if let Some(t) = ThemeId::ALL.into_iter().find(|t| theme_key(*t) == key) {
            return t.palette();
        }
        self.themes
            .iter()
            .find(|t| t.key == key)
            .map(|t| t.palette)
            .unwrap_or(ThemeId::Dark.palette())
    }

    pub fn theme_options(&self) -> Vec<ThemeOption> {
        ThemeId::ALL
            .into_iter()
            .map(|t| ThemeOption {
                key: theme_key(t).into(),
                name: t.label().into(),
            })
            .chain(self.themes.iter().map(|t| ThemeOption {
                key: t.key.clone(),
                name: t.name.clone(),
            }))
            .collect()
    }

    pub fn theme_name(&self, key: &str) -> String {
        self.theme_options()
            .into_iter()
            .find(|o| o.key == key)
            .map(|o| o.name)
            .unwrap_or_else(|| "Dark".into())
    }

    pub fn parse(text: &str) -> Result<Config, String> {
        let doc: DocumentMut = text
            .parse()
            .map_err(|e: toml_edit::TomlError| one_line(&e.to_string()))?;
        let mut cfg = Config::default();
        let mut problems = Vec::new();
        let str_of = |item: &Item, key: &str, problems: &mut Vec<String>| -> Option<String> {
            match item.get(key) {
                None => None,
                Some(v) => match v.as_str() {
                    Some(s) => Some(s.to_string()),
                    None => {
                        problems.push(format!("`{key}` should be text in quotes"));
                        None
                    }
                },
            }
        };
        let root = doc.as_item();

        if let Some(raw) = str_of(root, "week_start", &mut problems) {
            match WD_LONG
                .iter()
                .position(|d| d.eq_ignore_ascii_case(raw.trim()))
            {
                Some(i) => cfg.week_start = i,
                None => problems.push(format!("week_start: \"{raw}\" is not a weekday")),
            }
        }
        if let Some(raw) = str_of(root, "clock", &mut problems) {
            match raw.trim() {
                "24h" => cfg.h24 = true,
                "12h" => cfg.h24 = false,
                _ => problems.push(format!("clock: \"{raw}\" should be \"24h\" or \"12h\"")),
            }
        }

        if let Some(themes) = root.get("themes") {
            match themes.as_table_like() {
                None => problems.push("`themes` should be a table, as in [themes.mine]".into()),
                Some(t) => {
                    for (key, def) in t.iter() {
                        match custom_theme(key, def) {
                            Ok((theme, mut warnings)) => {
                                problems.append(&mut warnings);
                                cfg.themes.push(theme);
                            }
                            Err(e) => problems.push(e),
                        }
                    }
                }
            }
        }
        if let Some(raw) = str_of(root, "theme", &mut problems) {
            let known = cfg.theme_options().iter().any(|o| o.key == raw);
            if known {
                cfg.theme = raw;
            } else {
                problems.push(format!("theme: there is no theme \"{raw}\""));
            }
        }

        if let Some(accounts) = root.get("accounts") {
            match accounts.as_array_of_tables() {
                None => {
                    problems.push("`accounts` should be written as [[accounts]] sections".into())
                }
                Some(list) => {
                    for (i, t) in list.iter().enumerate() {
                        let item = Item::Table(t.clone());
                        let mut field =
                            |k: &str| str_of(&item, k, &mut problems).unwrap_or_default();
                        let acc = AccountDef {
                            name: field("name"),
                            url: field("url"),
                            username: field("username"),
                            password: field("password"),
                        };
                        let label = if acc.name.is_empty() {
                            format!("account {}", i + 1)
                        } else {
                            acc.name.clone()
                        };
                        if acc.url.trim().is_empty() {
                            problems.push(format!("{label}: `url` is missing"));
                        } else if url::Url::parse(acc.url.trim()).is_err() {
                            problems.push(format!("{label}: \"{}\" is not a URL", acc.url));
                        } else if cfg.accounts.iter().any(|a| a.id() == acc.id()) {
                            problems
                                .push(format!("{label}: the same server and user appear twice"));
                        } else {
                            cfg.accounts.push(AccountDef {
                                name: if acc.name.is_empty() {
                                    host_of(&acc.url)
                                } else {
                                    acc.name
                                },
                                ..acc
                            });
                        }
                    }
                }
            }
        }

        if let Some(r) = root.get("reminders") {
            match r.as_table_like() {
                None => problems.push("`reminders` should be a table, as in [reminders]".into()),
                Some(t) => {
                    for (k, v) in t.iter() {
                        match k {
                            "notifications" => match v.as_bool() {
                                Some(b) => cfg.reminders.notify = b,
                                None => problems
                                    .push("reminders.notifications should be true or false".into()),
                            },
                            "timed" | "all_day" => {
                                let parsed = match v.as_str() {
                                    None => Err("should be text in quotes".to_string()),
                                    Some(s) if k == "timed" => reminders::parse_timed(s),
                                    Some(s) => reminders::parse_all_day(s),
                                };
                                match (parsed, k) {
                                    (Ok(r), "timed") => cfg.reminders.timed = r,
                                    (Ok(r), _) => cfg.reminders.all_day = r,
                                    (Err(e), _) => problems.push(format!("reminders.{k}: {e}")),
                                }
                            }
                            _ => problems.push(format!("unknown setting `reminders.{k}`")),
                        }
                    }
                }
            }
        }

        for key in doc.as_table().iter().map(|(k, _)| k) {
            if ![
                "theme",
                "week_start",
                "clock",
                "themes",
                "accounts",
                "reminders",
            ]
            .contains(&key)
            {
                problems.push(format!("unknown setting `{key}`"));
            }
        }
        cfg.problems = problems;
        Ok(cfg)
    }
}

fn custom_theme(key: &str, def: &Item) -> Result<(CustomTheme, Vec<String>), String> {
    let t = def
        .as_table_like()
        .ok_or_else(|| format!("themes.{key} should be a table"))?;
    if ThemeId::ALL.into_iter().any(|b| theme_key(b) == key) {
        return Err(format!(
            "themes.{key}: that name belongs to a built-in theme"
        ));
    }
    let mut warnings = Vec::new();
    let base_key = t.get("base").and_then(|v| v.as_str()).unwrap_or("dark");
    let base = match ThemeId::ALL.into_iter().find(|b| theme_key(*b) == base_key) {
        Some(b) => *b.palette(),
        None => {
            warnings.push(format!(
                "themes.{key}: base \"{base_key}\" is not a built-in theme; using dark"
            ));
            *ThemeId::Dark.palette()
        }
    };
    let mut overrides: Vec<(&str, Rgba)> = Vec::new();
    for (k, v) in t.iter() {
        if k == "base" || k == "name" {
            continue;
        }
        let field = k.replace('-', "_");
        let Some(&name) = FIELDS.iter().find(|f| **f == field) else {
            warnings.push(format!("themes.{key}: unknown colour `{k}`"));
            continue;
        };
        match v.as_str().and_then(parse_hex) {
            Some(c) => overrides.push((name, c)),
            None => warnings.push(format!(
                "themes.{key}.{k}: expected a colour like \"#a7c080\""
            )),
        }
    }
    let name = t
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| key.to_string());
    Ok((
        CustomTheme {
            key: key.to_string(),
            name,
            palette: intern(derive(&base, &overrides)),
        },
        warnings,
    ))
}

/// `base` with `overrides`, where a role left alone follows the base colour it was
/// drawn from (at its own alpha).
pub fn derive(base: &Palette, overrides: &[(&str, Rgba)]) -> Palette {
    let mut out = *base;
    for (name, c) in overrides {
        *field_mut(&mut out, name).expect("checked") = *c;
    }
    let set = |n: &str| overrides.iter().find(|(o, _)| *o == n).map(|(_, c)| *c);
    for role in &FIELDS[BASES..] {
        if set(role).is_some() {
            continue;
        }
        let was = get(base, role);
        let source = FIELDS[..BASES].iter().find(|b| {
            let bc = get(base, b);
            (bc.r, bc.g, bc.b) == (was.r, was.g, was.b)
        });
        if let Some(c) = source.and_then(|b| set(b)) {
            *field_mut(&mut out, role).expect("a role") = Rgba {
                a: was.a * c.a,
                ..c
            };
        }
    }
    out
}

/// Palettes live as long as the window, which wants `&'static`. Each distinct one is
/// kept once, so editing the file over and over does not pile them up.
fn intern(p: Palette) -> &'static Palette {
    static SEEN: Mutex<Vec<&'static Palette>> = Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = seen.iter().find(|q| ***q == p) {
        return found;
    }
    let leaked: &'static Palette = Box::leak(Box::new(p));
    seen.push(leaked);
    leaked
}

pub fn host_of(u: &str) -> String {
    url::Url::parse(u.trim())
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| "Account".into())
}

fn one_line(s: &str) -> String {
    s.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

// -- the file ---------------------------------------------------------------------------

/// Where the file is, and what was last read from it. Without a path (the demo) the
/// text is kept in memory, so Settings still works and nothing is written.
#[derive(Clone, Debug)]
pub struct ConfigFile {
    pub path: Option<PathBuf>,
    memory: String,
    seen: Option<SystemTime>,
}

const TEMPLATE: &str = r##"# IcedCal configuration. The Settings window edits this file too; comments stay.

theme = "dark"          # dark, dark-hard, dark-soft, light, light-hard, light-soft, or a theme below
week_start = "monday"
clock = "24h"           # or "12h"

[reminders]
notifications = true    # show reminders as notifications while IcedCal runs
timed = "15m"           # added to new events: "none", or how long before: "10m", "1h", "1d", "1w"
all_day = "none"        # added to new all-day events: "none", a time on the day ("09:00"),
                        # or days before at a time ("1d 09:00")

# A theme of your own. Start from a built-in one and change any colour token:
# the Everforest colours (bg0 … bg5, bg_dim, fg, red, orange, yellow, green, aqua,
# blue, purple, grey0 … grey2) or a role (surface, text, primary, cal_green_fill, …).
# Changing a base colour moves the roles drawn from it.
#
# [themes.dusk]
# name = "Dusk"
# base = "dark"
# surface = "#232a2e"
# green = "#9fc282"

# CalDAV accounts. Passwords are kept here as plain text; app passwords are a good idea.
#
# [[accounts]]
# name = "Fastmail"
# url = "https://caldav.fastmail.com/"
# username = "me@fastmail.com"
# password = "app-password"
"##;

impl ConfigFile {
    pub fn on_disk(path: PathBuf) -> Self {
        ConfigFile {
            path: Some(path),
            memory: String::new(),
            seen: None,
        }
    }

    /// Kept in memory, starting from `path`'s text if there is such a file.
    pub fn in_memory(path: Option<&Path>) -> Self {
        let memory = path
            .and_then(|p| fs::read_to_string(p).ok())
            .unwrap_or_else(|| TEMPLATE.to_string());
        ConfigFile {
            path: None,
            memory,
            seen: None,
        }
    }

    fn mtime(&self) -> Option<SystemTime> {
        fs::metadata(self.path.as_ref()?)
            .and_then(|m| m.modified())
            .ok()
    }

    /// Whether the file changed since it was last read.
    pub fn changed(&self) -> bool {
        self.path.is_some() && self.mtime() != self.seen
    }

    /// Read the file, creating it from the template (with `first` applied) if missing.
    pub fn load(&mut self, first: impl FnOnce(&mut DocumentMut)) -> Result<Config, String> {
        let Some(path) = self.path.clone() else {
            return Config::parse(&self.memory);
        };
        if !path.exists() {
            let mut doc: DocumentMut = TEMPLATE.parse().expect("the template parses");
            first(&mut doc);
            write_private(&path, &doc.to_string())
                .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
        }
        self.seen = self.mtime();
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        Config::parse(&text)
    }

    /// Change the file in place. Fails, writing nothing, if the file does not parse.
    pub fn edit(&mut self, f: impl FnOnce(&mut DocumentMut)) -> Result<(), String> {
        let Some(path) = self.path.clone() else {
            let mut doc: DocumentMut = self
                .memory
                .parse()
                .map_err(|e: toml_edit::TomlError| one_line(&e.to_string()))?;
            f(&mut doc);
            self.memory = doc.to_string();
            return Ok(());
        };
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => TEMPLATE.to_string(),
            Err(e) => return Err(format!("cannot read config.toml: {e}")),
        };
        let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
            format!(
                "config.toml has a mistake, so it was not changed: {}",
                one_line(&e.to_string())
            )
        })?;
        f(&mut doc);
        write_private(&path, &doc.to_string())
            .map_err(|e| format!("cannot write config.toml: {e}"))?;
        self.seen = self.mtime();
        Ok(())
    }
}

/// Write through a temporary file, readable by the owner only: it holds passwords.
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path)
}

// -- edits ------------------------------------------------------------------------------

pub fn set_theme(doc: &mut DocumentMut, key: &str) {
    doc["theme"] = value(key);
}

pub fn set_week_start(doc: &mut DocumentMut, day: usize) {
    doc["week_start"] = value(WD_LONG[day % 7].to_lowercase());
}

pub fn set_clock(doc: &mut DocumentMut, h24: bool) {
    doc["clock"] = value(if h24 { "24h" } else { "12h" });
}

fn reminders_table(doc: &mut DocumentMut) -> &mut Table {
    if doc.get("reminders").and_then(Item::as_table).is_none() {
        doc["reminders"] = Item::Table(Table::new());
    }
    doc["reminders"].as_table_mut().expect("just made")
}

pub fn set_notify(doc: &mut DocumentMut, on: bool) {
    reminders_table(doc)["notifications"] = value(on);
}

/// The reminder added to new events, timed or all-day.
pub fn set_default_reminder(doc: &mut DocumentMut, all_day: bool, r: Option<&reminders::Reminder>) {
    let key = if all_day { "all_day" } else { "timed" };
    reminders_table(doc)[key] = value(reminders::setting(r));
}

/// Replace the account whose id is `old` (or add one when `None`), keeping any keys of
/// its section this window does not know.
pub fn put_account(doc: &mut DocumentMut, old: Option<&str>, acc: &AccountDef) {
    if doc
        .get("accounts")
        .and_then(Item::as_array_of_tables)
        .is_none()
    {
        doc["accounts"] = Item::ArrayOfTables(Default::default());
    }
    let list = doc["accounts"].as_array_of_tables_mut().expect("just made");
    let pos = old.and_then(|id| {
        list.iter()
            .position(|t| account_id_of(t).as_deref() == Some(id))
    });
    let mut fresh = Table::new();
    let t = match pos {
        Some(i) => list.get_mut(i).expect("in range"),
        None => &mut fresh,
    };
    t["name"] = value(acc.name.as_str());
    t["url"] = value(acc.url.as_str());
    t["username"] = value(acc.username.as_str());
    t["password"] = value(acc.password.as_str());
    if pos.is_none() {
        list.push(fresh);
    }
}

pub fn remove_account(doc: &mut DocumentMut, id: &str) {
    if let Some(list) = doc
        .get_mut("accounts")
        .and_then(Item::as_array_of_tables_mut)
    {
        list.retain(|t| account_id_of(t).as_deref() != Some(id));
    }
}

fn account_id_of(t: &Table) -> Option<String> {
    let s = |k: &str| {
        t.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    Some(
        AccountDef {
            name: String::new(),
            url: s("url"),
            username: s("username"),
            password: String::new(),
        }
        .id(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_is_valid_and_quiet() {
        let c = Config::parse(TEMPLATE).unwrap();
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        assert_eq!((c.theme.as_str(), c.week_start, c.h24), ("dark", 0, true));
        assert_eq!(c.reminders, Defaults::default());
    }

    #[test]
    fn reminder_settings() {
        use crate::reminders::Reminder;
        let c = Config::parse(
            "[reminders]\nnotifications = false\ntimed = \"1h\"\nall_day = \"1d 18:00\"\n",
        )
        .unwrap();
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        assert!(!c.reminders.notify);
        assert_eq!(
            c.reminders.for_event(false),
            Some(&Reminder::Before {
                amount: 1,
                unit: reminders::Unit::Hours
            })
        );
        assert_eq!(
            c.reminders.for_event(true),
            Some(&Reminder::DayAt {
                days: 1,
                minutes: 18 * 60
            })
        );
        let c = Config::parse("[reminders]\ntimed = \"soon\"\nall_day = 9\nloud = true\n").unwrap();
        assert_eq!(c.problems.len(), 3, "{:?}", c.problems);
        assert_eq!(c.reminders, Defaults::default());

        // Settings writes the table, made if missing, without touching the rest.
        let mut doc: DocumentMut = "theme = \"light\" # mine\n".parse().unwrap();
        set_notify(&mut doc, false);
        set_default_reminder(
            &mut doc,
            true,
            Some(&Reminder::DayAt {
                days: 0,
                minutes: 540,
            }),
        );
        set_default_reminder(&mut doc, false, None);
        let text = doc.to_string();
        assert!(
            text.contains("# mine") && text.contains("[reminders]"),
            "{text}"
        );
        let c = Config::parse(&text).unwrap();
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        assert_eq!(
            (c.reminders.notify, c.reminders.timed.clone()),
            (false, None)
        );
        assert_eq!(
            c.reminders.all_day,
            Some(Reminder::DayAt {
                days: 0,
                minutes: 540
            })
        );
    }

    #[test]
    fn custom_theme_follows_its_base_colours() {
        let c = Config::parse(
            r##"
theme = "dusk"
[themes.dusk]
name = "Dusk"
base = "dark"
green = "#00ff00"
surface = "#101010"
"##,
        )
        .unwrap();
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        let p = c.palette("dusk");
        let g = Rgba::new(0, 255, 0, 1.0);
        // Roles that were the base green follow it; an explicit role wins.
        assert_eq!(p.cal_green_mark, g);
        assert_eq!(p.primary, g);
        assert_eq!(p.surface, Rgba::new(16, 16, 16, 1.0));
        // Untouched roles stay as in the base.
        assert_eq!(p.text, ThemeId::Dark.palette().text);
        assert_eq!(c.theme_name("dusk"), "Dusk");
    }

    #[test]
    fn mistakes_are_reported_not_fatal() {
        let c = Config::parse(
            r##"
theme = "nope"
clock = "25h"
colour = 1
[themes.x]
surfce = "#fff"
text = "white"
[[accounts]]
name = "A"
url = "not a url"
"##,
        )
        .unwrap();
        assert_eq!(c.problems.len(), 6, "{:?}", c.problems);
        assert_eq!(c.theme, "dark");
        assert!(c.accounts.is_empty());
        assert_eq!(c.themes.len(), 1);
        assert!(Config::parse("theme = ").is_err());
    }

    #[test]
    fn edits_keep_comments_and_replace_accounts() {
        let mut doc: DocumentMut = TEMPLATE.parse().unwrap();
        let a = AccountDef {
            name: "Home".into(),
            url: "https://dav.example.com/".into(),
            username: "me".into(),
            password: "pw".into(),
        };
        put_account(&mut doc, None, &a);
        set_theme(&mut doc, "light");
        let renamed = AccountDef {
            name: "House".into(),
            password: "pw2".into(),
            ..a.clone()
        };
        put_account(&mut doc, Some(&a.id()), &renamed);
        let text = doc.to_string();
        assert!(text.contains("# IcedCal configuration"));
        let c = Config::parse(&text).unwrap();
        assert_eq!(c.accounts, vec![renamed.clone()]);
        assert_eq!(c.theme, "light");
        remove_account(&mut doc, &renamed.id());
        assert!(Config::parse(&doc.to_string()).unwrap().accounts.is_empty());
    }
}
