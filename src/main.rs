#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod cache;
mod features;
mod git;
mod i18n;
mod icons;
mod jobs;
#[cfg(test)]
mod perf_baseline;
mod persistence;
mod platform;
#[cfg(test)]
mod stage1_tests;
#[cfg(test)]
mod stage3_tests;
#[cfg(test)]
mod stage4_tests;
mod syntax;
mod theme;
mod ui;

use eframe::egui;

use app::{APP_NAME, GitDiffApp, load_app_icon};
use persistence::{AppSettings, Database};

fn main() -> eframe::Result<()> {
    let (db, settings, startup_error) = match Database::open() {
        Ok(db) => {
            let settings = db.load_settings();
            (db, settings, None)
        }
        Err(err) => (
            Database::open_in_memory().expect("No se pudo abrir SQLite en memoria"),
            AppSettings::default(),
            Some(err),
        ),
    };
    let init_size = match (settings.window_width, settings.window_height) {
        (Some(w), Some(h)) => [w as f32, h as f32],
        _ => [1360.0, 880.0],
    };

    i18n::set_current_lang(settings.language.resolve());

    if let Err(details) = git::check_git_installed() {
        platform::show_missing_git_dialog(&details);
        return Ok(());
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(init_size)
        .with_min_inner_size([800.0, 560.0]);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        persist_window: false,
        ..Default::default()
    };
    eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |cc| {
            Ok(Box::new(GitDiffApp::new_with_db(
                cc,
                db,
                settings,
                startup_error,
            )))
        }),
    )
}

#[cfg(test)]
mod tests {
    use crate::app::load_app_icon;

    #[test]
    fn embedded_app_icon_png_decodes() {
        let icon = load_app_icon().expect("assets/icon.png debe decodificarse correctamente");
        assert_eq!(icon.width, 512);
        assert_eq!(icon.height, 512);
        assert_eq!(icon.rgba.len(), 512 * 512 * 4);
        let alpha_at = |x: usize, y: usize| icon.rgba[(y * 512 + x) * 4 + 3];
        assert_eq!(alpha_at(0, 0), 0);
        assert_eq!(alpha_at(511, 0), 0);
        assert_eq!(alpha_at(0, 511), 0);
        assert_eq!(alpha_at(511, 511), 0);
        assert_eq!(alpha_at(256, 256), 255);
    }
}
