//! Android settings (task 17): the choices behind the Settings page, and the one file
//! they persist to.
//!
//! This module is pure data — `serde` and paths, no JNI and no Slint — so it is declared
//! in `lib.rs` for the host too (`#[cfg(any(target_os = "android", test))]`) and its
//! tests run in the normal `cargo test` suite (02 §12). The cdylib owns the live copy,
//! applies the theme and writes the one file into `filesDir` (02 §8: settings persist
//! there, and survive a reboot and an app update).
//!
//! What lives here is the v1 Android surface the task names — appearance (theme and
//! mode), playback, quality and downloads — plus its labels. A setting that a later task
//! consumes (playback, downloads) is stored now and takes effect when that task lands;
//! the page says nothing it cannot keep. Account, battery, about and licences are
//! runtime state and data, built here but not persisted.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::android_theme;

/// The file under `filesDir` the settings live in.
pub const FILE: &str = "settings.json";

/// Light, dark, or whatever the phone is in. The desktop has the same three; Android
/// reads the system's night mode once at startup (`platform::ui_configuration`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    System,
    Light,
    Dark,
}

/// Everything the Settings page persists. `#[serde(default)]` fills any field a future
/// version adds (or an older file lacks) from [`Settings::default`], so an upgrade never
/// makes the file unreadable.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The chosen theme preset's id (`theme::preset_or_default` maps an unknown one).
    pub theme_id: String,
    pub mode: Mode,
    pub autoplay: bool,
    pub gapless: bool,
    pub skip_silence: bool,
    pub hide_explicit: bool,
    pub show_podcasts: bool,
    /// Animated covers on Now Playing, when Apple Music has a clip. Off by default: it
    /// sends each song's title and artist to Apple Music.
    pub animated_covers: bool,
    pub high_quality_audio: bool,
    pub download_wifi_only: bool,
    pub download_liked: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            // Apple Music is the app's default theme (D13, 07 §2.2).
            theme_id: android_theme::DEFAULT_ID.to_owned(),
            mode: Mode::System,
            // The desktop's defaults for the same toggles.
            autoplay: true,
            gapless: true,
            skip_silence: false,
            hide_explicit: false,
            show_podcasts: true,
            animated_covers: false,
            high_quality_audio: false,
            download_wifi_only: true,
            download_liked: false,
        }
    }
}

impl Settings {
    /// Whether the app draws dark pages: the mode, with the phone's own answer for
    /// `System` (07 §2.2). Read once at startup; a later system change applies from the
    /// next start, as on the desktop.
    pub fn effective_dark(&self, system_dark: bool) -> bool {
        match self.mode {
            Mode::System => system_dark,
            Mode::Light => false,
            Mode::Dark => true,
        }
    }
}

/// The path the settings file is read from and written to.
pub fn path(dir: &Path) -> std::path::PathBuf {
    dir.join(FILE)
}

/// Reads the settings, or the defaults when the file is missing or unreadable. A broken
/// file is logged and replaced by the defaults rather than failing startup; the next save
/// rewrites it.
pub fn load(dir: &Path) -> Settings {
    let path = path(dir);
    match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice::<Settings>(&bytes) {
            Ok(settings) => settings,
            Err(e) => {
                log::warn!("settings: {} couldn't be read ({e}); using the defaults", path.display());
                Settings::default()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(e) => {
            log::warn!("settings: couldn't open {}: {e}", path.display());
            Settings::default()
        }
    }
}

/// Writes the settings atomically: a temporary file, then a rename over the old one, so a
/// process death mid-write leaves the previous file rather than a truncated one.
pub fn save(dir: &Path, settings: &Settings) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = path(dir);
    let bytes = serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, &path)
}

// --- the toggles ------------------------------------------------------------------

/// One boolean row of the page. The order of [`Toggle::ALL`] is the order the page shows
/// them and the index the `.slint` callbacks carry, so adding a row is one place.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Toggle {
    Autoplay,
    Gapless,
    SkipSilence,
    HideExplicit,
    ShowPodcasts,
    AnimatedCovers,
    HighQualityAudio,
    DownloadWifiOnly,
    DownloadLiked,
}

impl Toggle {
    /// Every toggle, in page order: Playback (six), Quality (one), Downloads (two).
    pub const ALL: [Toggle; 9] = [
        Toggle::Autoplay,
        Toggle::Gapless,
        Toggle::SkipSilence,
        Toggle::HideExplicit,
        Toggle::ShowPodcasts,
        Toggle::AnimatedCovers,
        Toggle::HighQualityAudio,
        Toggle::DownloadWifiOnly,
        Toggle::DownloadLiked,
    ];
    pub const PLAYBACK: [Toggle; 6] = [
        Toggle::Autoplay,
        Toggle::Gapless,
        Toggle::SkipSilence,
        Toggle::HideExplicit,
        Toggle::ShowPodcasts,
        Toggle::AnimatedCovers,
    ];
    pub const QUALITY: [Toggle; 1] = [Toggle::HighQualityAudio];
    pub const DOWNLOADS: [Toggle; 2] = [Toggle::DownloadWifiOnly, Toggle::DownloadLiked];

    /// The position in [`Toggle::ALL`], the key the page sends back.
    pub fn index(self) -> i32 {
        Self::ALL.iter().position(|t| *t == self).expect("every variant is in ALL") as i32
    }

    /// The toggles from a key the page sent, ignoring one outside the table.
    pub fn from_index(index: i32) -> Option<Toggle> {
        usize::try_from(index).ok().and_then(|i| Self::ALL.get(i).copied())
    }

    /// The value in `settings`.
    pub fn get(self, settings: &Settings) -> bool {
        match self {
            Toggle::Autoplay => settings.autoplay,
            Toggle::Gapless => settings.gapless,
            Toggle::SkipSilence => settings.skip_silence,
            Toggle::HideExplicit => settings.hide_explicit,
            Toggle::ShowPodcasts => settings.show_podcasts,
            Toggle::AnimatedCovers => settings.animated_covers,
            Toggle::HighQualityAudio => settings.high_quality_audio,
            Toggle::DownloadWifiOnly => settings.download_wifi_only,
            Toggle::DownloadLiked => settings.download_liked,
        }
    }

    /// Flips the value in `settings`.
    pub fn flip(self, settings: &mut Settings) {
        let on = !self.get(settings);
        match self {
            Toggle::Autoplay => settings.autoplay = on,
            Toggle::Gapless => settings.gapless = on,
            Toggle::SkipSilence => settings.skip_silence = on,
            Toggle::HideExplicit => settings.hide_explicit = on,
            Toggle::ShowPodcasts => settings.show_podcasts = on,
            Toggle::AnimatedCovers => settings.animated_covers = on,
            Toggle::HighQualityAudio => settings.high_quality_audio = on,
            Toggle::DownloadWifiOnly => settings.download_wifi_only = on,
            Toggle::DownloadLiked => settings.download_liked = on,
        }
    }

    /// The row's title, through `tr!` like every string the app shows.
    pub fn title(self) -> &'static str {
        match self {
            Toggle::Autoplay => crate::tr!("android-settings-autoplay"),
            Toggle::Gapless => crate::tr!("android-settings-gapless"),
            Toggle::SkipSilence => crate::tr!("android-settings-skip-silence"),
            Toggle::HideExplicit => crate::tr!("android-settings-hide-explicit"),
            Toggle::ShowPodcasts => crate::tr!("android-settings-show-podcasts"),
            Toggle::AnimatedCovers => crate::tr!("settings-animated-covers"),
            Toggle::HighQualityAudio => crate::tr!("android-settings-high-quality"),
            Toggle::DownloadWifiOnly => crate::tr!("android-settings-download-wifi"),
            Toggle::DownloadLiked => crate::tr!("android-settings-download-liked"),
        }
    }

    /// The sentence under the title.
    pub fn detail(self) -> &'static str {
        match self {
            Toggle::Autoplay => crate::tr!("android-settings-autoplay-desc"),
            Toggle::Gapless => crate::tr!("android-settings-gapless-desc"),
            Toggle::SkipSilence => crate::tr!("android-settings-skip-silence-desc"),
            Toggle::HideExplicit => crate::tr!("android-settings-hide-explicit-desc"),
            Toggle::ShowPodcasts => crate::tr!("android-settings-show-podcasts-desc"),
            Toggle::AnimatedCovers => crate::tr!("settings-animated-covers-desc"),
            Toggle::HighQualityAudio => crate::tr!("android-settings-high-quality-desc"),
            Toggle::DownloadWifiOnly => crate::tr!("android-settings-download-wifi-desc"),
            Toggle::DownloadLiked => crate::tr!("android-settings-download-liked-desc"),
        }
    }
}

/// One toggle row as the page binds it: the key it sends back, its two strings and its
/// current value.
#[derive(Clone, PartialEq, Debug)]
pub struct ToggleView {
    pub key: i32,
    pub title: &'static str,
    pub detail: &'static str,
    pub on: bool,
}

/// Builds the rows of one section for the page.
pub fn toggle_views(section: &[Toggle], settings: &Settings) -> Vec<ToggleView> {
    section
        .iter()
        .map(|t| ToggleView { key: t.index(), title: t.title(), detail: t.detail(), on: t.get(settings) })
        .collect()
}

// --- labels -----------------------------------------------------------------------

/// The page's own text, built once at startup like every other page's (the `.slint` file
/// carries no English). Runtime values (the account state, the battery state, the
/// version, the theme names) are written separately by the cdylib.
pub struct Labels {
    pub title: &'static str,
    pub account: &'static str,
    pub signed_in: &'static str,
    pub not_signed_in: &'static str,
    pub account_signed_in_detail: &'static str,
    pub account_signed_out_detail: &'static str,
    pub sign_in: &'static str,
    pub sign_out: &'static str,
    pub playback: &'static str,
    pub quality: &'static str,
    pub downloads: &'static str,
    pub appearance: &'static str,
    pub mode: &'static str,
    pub mode_detail: &'static str,
    pub theme: &'static str,
    pub theme_detail: &'static str,
    pub battery: &'static str,
    pub battery_detail: &'static str,
    pub battery_exempt: &'static str,
    pub battery_optimized: &'static str,
    pub battery_open: &'static str,
    pub about: &'static str,
    pub about_tagline: &'static str,
    pub licences: &'static str,
    pub licences_detail: &'static str,
    pub save_failed: &'static str,
    pub done: &'static str,
}

pub fn labels() -> Labels {
    Labels {
        title: crate::tr!("android-settings-title"),
        account: crate::tr!("android-settings-account"),
        signed_in: crate::tr!("android-settings-signed-in"),
        not_signed_in: crate::tr!("android-settings-not-signed-in"),
        account_signed_in_detail: crate::tr!("android-settings-account-signed-in-desc"),
        account_signed_out_detail: crate::tr!("android-settings-account-signed-out-desc"),
        sign_in: crate::tr!("android-settings-sign-in"),
        sign_out: crate::tr!("android-settings-sign-out"),
        playback: crate::tr!("android-settings-playback"),
        quality: crate::tr!("android-settings-quality"),
        downloads: crate::tr!("android-settings-downloads"),
        appearance: crate::tr!("android-settings-appearance"),
        mode: crate::tr!("android-settings-mode"),
        mode_detail: crate::tr!("android-settings-mode-desc"),
        theme: crate::tr!("android-settings-theme"),
        theme_detail: crate::tr!("android-settings-theme-desc"),
        battery: crate::tr!("android-settings-battery"),
        battery_detail: crate::tr!("android-settings-battery-desc"),
        battery_exempt: crate::tr!("android-settings-battery-exempt"),
        battery_optimized: crate::tr!("android-settings-battery-optimized"),
        battery_open: crate::tr!("android-settings-battery-open"),
        about: crate::tr!("android-settings-about"),
        // Reuses the desktop About tagline: the same app, the same one sentence.
        about_tagline: crate::tr!("settings-about-tagline"),
        licences: crate::tr!("android-settings-licences"),
        licences_detail: crate::tr!("android-settings-licences-desc"),
        save_failed: crate::tr!("android-settings-failed"),
        done: crate::tr!("android-settings-done"),
    }
}

/// The mode row's value, one of the three the button cycles through.
pub fn mode_label(mode: Mode) -> &'static str {
    match mode {
        Mode::System => crate::tr!("android-settings-mode-system"),
        Mode::Light => crate::tr!("android-settings-mode-light"),
        Mode::Dark => crate::tr!("android-settings-mode-dark"),
    }
}

/// The next mode the button moves to: System -> Light -> Dark -> System.
pub fn next_mode(mode: Mode) -> Mode {
    match mode {
        Mode::System => Mode::Light,
        Mode::Light => Mode::Dark,
        Mode::Dark => Mode::System,
    }
}

/// The version line, the app's string with the crate's version filled in.
pub fn version_label() -> String {
    crate::tr!("android-settings-version", version = env!("CARGO_PKG_VERSION"))
}

// --- about and licences ------------------------------------------------------------

/// One "about" credit: the desktop's About rows, reused so the Android page tells the
/// same story in the same words.
pub struct Credit {
    pub title: &'static str,
    pub detail: &'static str,
}

pub fn credits() -> Vec<Credit> {
    vec![
        Credit { title: crate::tr!("settings-lyrics"), detail: crate::tr!("settings-about-lyrics-sources") },
        Credit { title: crate::tr!("settings-themes"), detail: crate::tr!("settings-about-themes-credit") },
        Credit { title: crate::tr!("settings-background"), detail: crate::tr!("settings-about-background-credit") },
        Credit { title: crate::tr!("settings-fonts-and-icons"), detail: crate::tr!("settings-about-fonts-credit") },
    ]
}

/// One licence row. The name is a product name and the licence an SPDX identifier: both
/// are data, like a theme's name or a song's title, so they stay as they are rather than
/// going through `tr!`. The description above the list is the page's own text.
pub struct Licence {
    pub name: &'static str,
    pub licence: &'static str,
}

/// The components BestRS ships or links on Android, with their licences. BestRS itself is
/// GPL-3.0 (the repo's LICENSE); these are the others the app carries.
pub fn licences() -> Vec<Licence> {
    vec![
        Licence { name: "BestRS", licence: "GPL-3.0-only" },
        Licence { name: "Slint", licence: "GPL-3.0-only / royalty-free" },
        Licence { name: "Skia", licence: "BSD-3-Clause" },
        Licence { name: "Inter", licence: "SIL OFL 1.1" },
        Licence { name: "Lucide", licence: "ISC" },
        Licence { name: "cpal / rodio", licence: "Apache-2.0" },
        Licence { name: "reqwest / rustls", licence: "MIT / Apache-2.0" },
        Licence { name: "Symphonia", licence: "MPL-2.0" },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bestrs-settings-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn defaults_are_the_apps_own() {
        let s = Settings::default();
        assert_eq!(s.theme_id, android_theme::DEFAULT_ID);
        assert_eq!(s.mode, Mode::System);
        assert!(s.autoplay && s.gapless && s.show_podcasts);
        assert!(!s.skip_silence && !s.hide_explicit && !s.high_quality_audio && !s.download_liked);
        assert!(s.download_wifi_only);
    }

    #[test]
    fn a_missing_file_means_the_defaults() {
        let dir = temp_dir("missing");
        assert_eq!(load(&dir), Settings::default());
    }

    #[test]
    fn settings_round_trip_through_the_file() {
        let dir = temp_dir("round-trip");
        let s = Settings {
            theme_id: "burn".into(),
            mode: Mode::Dark,
            high_quality_audio: true,
            download_wifi_only: false,
            autoplay: false,
            ..Settings::default()
        };
        save(&dir, &s).expect("the file is written");
        assert!(path(&dir).is_file(), "settings.json exists under the folder");
        assert_eq!(load(&dir), s, "what was written is what is read back");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_file_falls_back_and_the_next_save_repairs_it() {
        let dir = temp_dir("broken");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(path(&dir), b"{ not json").unwrap();
        assert_eq!(load(&dir), Settings::default(), "a broken file is not fatal");
        save(&dir, &Settings::default()).unwrap();
        assert_eq!(load(&dir), Settings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_from_an_older_version_keeps_what_it_has() {
        let dir = temp_dir("older");
        std::fs::create_dir_all(&dir).unwrap();
        // Only theme and mode: the rest must come from the defaults.
        std::fs::write(path(&dir), br#"{"theme_id":"burn","mode":"dark"}"#).unwrap();
        let s = load(&dir);
        assert_eq!(s.theme_id, "burn");
        assert_eq!(s.mode, Mode::Dark);
        assert!(s.autoplay, "missing fields fall back to the defaults");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mode_picks_the_side_the_page_draws() {
        let system = Settings { mode: Mode::System, ..Settings::default() };
        assert!(system.effective_dark(true));
        assert!(!system.effective_dark(false));
        let dark = Settings { mode: Mode::Dark, ..Settings::default() };
        assert!(dark.effective_dark(false), "Dark ignores a light phone");
        let light = Settings { mode: Mode::Light, ..Settings::default() };
        assert!(!light.effective_dark(true), "Light ignores a dark phone");
    }

    #[test]
    fn cycles_and_toggles_land_where_expected() {
        assert_eq!(next_mode(Mode::System), Mode::Light);
        assert_eq!(next_mode(Mode::Light), Mode::Dark);
        assert_eq!(next_mode(Mode::Dark), Mode::System);

        let mut s = Settings::default();
        for (i, toggle) in Toggle::ALL.iter().enumerate() {
            assert_eq!(toggle.index(), i as i32, "the key is the row's position");
            assert_eq!(Toggle::from_index(i as i32), Some(*toggle));
        }
        assert_eq!(Toggle::from_index(-1), None);
        assert_eq!(Toggle::from_index(99), None);

        let before = s.gapless;
        Toggle::Gapless.flip(&mut s);
        assert_eq!(s.gapless, !before);
        Toggle::Gapless.flip(&mut s);
        assert_eq!(s.gapless, before);
    }

    #[test]
    fn the_sections_add_up_to_every_toggle() {
        let sections: Vec<Toggle> =
            Toggle::PLAYBACK.iter().chain(&Toggle::QUALITY).chain(&Toggle::DOWNLOADS).copied().collect();
        assert_eq!(sections, Toggle::ALL.to_vec(), "no toggle is left out of a section and none repeats");
        let s = Settings::default();
        assert_eq!(toggle_views(&Toggle::PLAYBACK, &s).len(), 6);
        assert_eq!(toggle_views(&Toggle::QUALITY, &s).len(), 1);
        assert_eq!(toggle_views(&Toggle::DOWNLOADS, &s).len(), 2);
    }

    #[test]
    fn every_row_has_a_title_and_a_sentence() {
        for toggle in Toggle::ALL {
            assert!(!toggle.title().is_empty(), "{toggle:?} title");
            assert!(!toggle.detail().is_empty(), "{toggle:?} detail");
        }
        assert!(!version_label().is_empty());
        assert!(version_label().contains(env!("CARGO_PKG_VERSION")));
        assert_eq!(credits().len(), 4);
        assert!(licences().len() >= 4);
        for licence in licences() {
            assert!(!licence.name.is_empty() && !licence.licence.is_empty());
        }
    }
}
