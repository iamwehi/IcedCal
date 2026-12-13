//! What the window remembers between sessions (spec 3, "Settings to keep").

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
    #[serde(with = "theme_name")]
    pub theme: ThemeId,
    pub days: u32,
    pub hour_height: f32,
    pub sidebar: bool,
    /// 0 = Monday … 6 = Sunday.
    pub week_start: usize,
    pub h24: bool,
    pub view: View,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: ThemeId::Dark,
            days: 7,
            hour_height: crate::theme::size::HOUR_H_DEFAULT,
            sidebar: true,
            week_start: 0,
            h24: true,
            view: View::Grid,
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

mod theme_name {
    use super::ThemeId;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(t: &ThemeId, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(super::theme_key(*t))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<ThemeId, D::Error> {
        let name = String::deserialize(d)?;
        Ok(ThemeId::ALL
            .into_iter()
            .find(|t| super::theme_key(*t) == name)
            .unwrap_or(ThemeId::Dark))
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
