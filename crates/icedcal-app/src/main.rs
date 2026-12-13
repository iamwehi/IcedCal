//! IcedCal's window: the Everforest Calendar design, built with iced on `icedcal-core`.
//!
//! ```text
//! icedcal            events and settings kept in the data directory
//! icedcal --demo     a sample week in memory; nothing is saved
//! ```

mod app;
mod dates;
mod editor;
mod layout;
mod monthgrid;
mod paint;
mod rules;
mod seed;
mod settings;
mod snapshot;
mod store;
mod style;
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

fn main() -> iced::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("usage: icedcal [--demo]\n\n  --demo   show a sample week in memory; nothing is saved\n\nData lives in {} (set ICEDCAL_DATA_DIR to change it).",
            data_dir().map(|d| d.display().to_string()).unwrap_or_else(|| "nowhere".into()));
        return Ok(());
    }
    let demo = args.iter().any(|a| a == "--demo");
    let tz = local_tz();

    let (store, dir, settings) = if demo {
        let today = chrono::Utc::now().with_timezone(&tz).date_naive();
        (Store::in_memory(seed::calendars(), seed::entries(today, tz)), None, Settings::default())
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

    let boot = move || App::new(store.clone(), dir.clone(), settings.clone(), tz);
    let app = iced::application(boot, App::update, App::view);
    // Fonts go in before the first text is laid out; see `style::font_faces`.
    let app = style::font_faces().into_iter().fold(app, |app, face| app.font(face));
    app.title(|_: &App| String::from("IcedCal"))
        .theme(|a: &App| app_theme(a))
        .subscription(App::subscription)
        .default_font(style::sans(400))
        .window(iced::window::Settings {
            size: iced::Size::new(1440.0, 900.0),
            min_size: Some(iced::Size::new(960.0, 600.0)),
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
        a.theme.label().to_string(),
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
