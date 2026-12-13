//! IcedCal's window: the Everforest Calendar design, built with iced on `icedcal-core`.
//!
//! ```text
//! icedcal            events and settings kept in the data directory
//! icedcal --demo     a sample week in memory; nothing is saved
//! ```

mod app;
mod app_sync;
mod colors;
mod config;
mod dates;
mod editor;
mod layout;
mod monthgrid;
mod notify;
mod paint;
mod reminders;
mod rules;
mod seed;
mod settings;
mod settings_ui;
mod snapshot;
mod store;
mod style;
mod sync;
mod tasks;
mod theme;
mod timegrid;
#[cfg(test)]
mod vectors;
mod view;
mod widgets;

use std::path::PathBuf;

use chrono_tz::Tz;

use app::App;
use settings::Settings;
use store::Store;

fn local_tz() -> Tz {
    iana_time_zone::get_timezone()
        .ok()
        .and_then(|name| name.parse().ok())
        .unwrap_or(Tz::UTC)
}

fn data_dir() -> Option<PathBuf> {
    std::env::var_os("ICEDCAL_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::data_dir().map(|d| d.join("IcedCal")))
}

/// `config.toml`: `ICEDCAL_CONFIG` if set; beside the data when `ICEDCAL_DATA_DIR` is
/// set (so a test setup stays in one place); else the platform's config directory.
fn config_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("ICEDCAL_CONFIG") {
        return Some(PathBuf::from(p));
    }
    if let Some(d) = std::env::var_os("ICEDCAL_DATA_DIR") {
        return Some(PathBuf::from(d).join("config.toml"));
    }
    dirs::config_dir().map(|d| d.join("IcedCal").join("config.toml"))
}

fn main() -> iced::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!(
            "usage: icedcal [--demo]\n\n  --demo   show a sample week in memory; nothing is saved\n\nSettings and accounts: {} (ICEDCAL_CONFIG)\nData: {} (ICEDCAL_DATA_DIR)",
            config_path()
                .map(|d| d.display().to_string())
                .unwrap_or_else(|| "nowhere".into()),
            data_dir()
                .map(|d| d.display().to_string())
                .unwrap_or_else(|| "nowhere".into())
        );
        return Ok(());
    }
    let demo = args.iter().any(|a| a == "--demo");
    let tz = local_tz();

    let (store, dir, settings) = if demo {
        let today = chrono::Utc::now().with_timezone(&tz).date_naive();
        (
            Store::in_memory(seed::calendars(), seed::entries(today, tz)),
            None,
            Settings::default(),
        )
    } else {
        let dir = data_dir().expect("no data directory on this system; set ICEDCAL_DATA_DIR");
        let store = match Store::open(&dir) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("icedcal: cannot open {}: {e}", dir.display());
                std::process::exit(1);
            }
        };
        let settings = Settings::load(&dir);
        (store, Some(dir), settings)
    };

    // The demo reads config.toml for its themes, and keeps any change in memory.
    let config = match (demo, config_path()) {
        (false, Some(path)) => config::ConfigFile::on_disk(path),
        (_, path) => config::ConfigFile::in_memory(path.as_deref()),
    };
    let boot = move || {
        App::new(
            store.clone(),
            dir.clone(),
            settings.clone(),
            tz,
            config.clone(),
        )
    };
    let app = iced::application(boot, App::update, App::view);
    // Fonts go in before the first text is laid out; see `style::font_faces`.
    let app = style::font_faces()
        .into_iter()
        .fold(app, |app, face| app.font(face));
    app.title(|_: &App| String::from("IcedCal"))
        .theme(|a: &App| app_theme(a))
        .subscription(App::subscription)
        .default_font(style::sans(400))
        .window(iced::window::Settings {
            size: iced::Size::new(1440.0, 900.0),
            min_size: Some(iced::Size::new(960.0, 600.0)),
            // Matches the .desktop file the packages install, so docks show its icon.
            #[cfg(target_os = "linux")]
            platform_specific: iced::window::settings::PlatformSpecific {
                application_id: String::from("io.github.iamwehi.IcedCal"),
                ..Default::default()
            },
            ..iced::window::Settings::default()
        })
        .antialiasing(true)
        .run()
}

/// iced's own theme, only for what the custom styles do not reach.
fn app_theme(a: &App) -> iced::Theme {
    let p = a.palette();
    let c = style::c;
    iced::Theme::custom(
        a.config.theme_name(&a.theme),
        iced::theme::Palette {
            background: c(p.surface),
            text: c(p.text),
            primary: c(p.primary),
            success: c(p.green),
            warning: c(p.yellow),
            danger: c(p.red),
        },
    )
}
