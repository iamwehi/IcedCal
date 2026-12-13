//! What the window remembers between sessions (spec 3, "Settings to keep"). Preferences
//! a person sets on purpose (theme, week start, clock) live in `config.toml` instead.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::theme::ThemeId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    Grid,
    Month,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub days: u32,
    pub hour_height: f32,
    pub sidebar: bool,
    pub view: View,
    /// The task list is open.
    pub tasks: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            days: 7,
            hour_height: crate::theme::size::HOUR_H_DEFAULT,
            sidebar: true,
            view: View::Grid,
            tasks: false,
        }
    }
}

impl Settings {
    pub fn path(dir: &Path) -> PathBuf {
        dir.join("settings.json")
    }

    pub fn load(dir: &Path) -> Settings {
        fs::read_to_string(Self::path(dir))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) {
        let res = serde_json::to_string_pretty(self)
            .map_err(std::io::Error::other)
            .and_then(|json| fs::write(Self::path(dir), json));
        if let Err(e) = res {
            eprintln!("icedcal: could not save settings: {e}");
        }
    }
}

/// Preferences an older `settings.json` kept, to seed a new `config.toml`.
#[derive(Debug, Default, Deserialize)]
pub struct Legacy {
    pub theme: Option<String>,
    pub week_start: Option<usize>,
    pub h24: Option<bool>,
}

impl Legacy {
    pub fn load(dir: &Path) -> Legacy {
        fs::read_to_string(Settings::path(dir))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
}

pub fn theme_key(t: ThemeId) -> &'static str {
    match t {
        ThemeId::Dark => "dark",
        ThemeId::DarkHard => "dark-hard",
        ThemeId::DarkSoft => "dark-soft",
        ThemeId::Light => "light",
        ThemeId::LightHard => "light-hard",
        ThemeId::LightSoft => "light-soft",
    }
}
