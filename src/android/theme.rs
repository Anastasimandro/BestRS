//! Android's design tokens (07 §2, §7): one `Palette` per preset, light and dark.
//!
//! The 30 presets of `assets/themes/presets/` stay the one source of truth for a theme's
//! identity and colour. They are desktop presets, though: they describe lyrics, cover
//! layout and web-like chrome, and only some of them name base colours at all (`accent`,
//! `background.solid`, `app.menu_color`, `app.text_color`). This module reads those few
//! fields and completes the rest with the same rule the desktop already uses for a theme
//! file (`theme.rs`'s `FileTheme::filled`): surfaces step off the background toward the
//! text, dimmer text steps back toward the background. A preset that names no colour
//! therefore looks like Apple Music; it keeps its name and its place in the list.
//!
//! Why the file is also declared on the host (see `lib.rs`): it is pure data — no JNI, no
//! Slint, no egui — so these tests run in the normal suite instead of only on a phone
//! (02 §12). The cdylib reads the tokens and writes them into Slint's `Palette` global.

use std::sync::OnceLock;

use serde::Deserialize;

/// The theme the app starts on (D13): Apple Music Refine (`apple-music-v3`), light or
/// dark. Task 08 wrote the design-document Apple Music as the default and left the Refine
/// switch as a follow-up; task 25b needs the preset the desktop Refine identity is built
/// on, so the follow-up lands here.
pub const DEFAULT_ID: &str = "apple-music-v3";

/// One colour, straight from a preset file or derived from one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn with_alpha(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// `#rrggbbaa`, the form used in the logs and in the Slint literals.
    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
    }

    /// As `0xAARRGGBB`, what `slint::Color::from_argb_encoded` takes.
    pub const fn argb(self) -> u32 {
        ((self.a as u32) << 24) | ((self.r as u32) << 16) | ((self.g as u32) << 8) | self.b as u32
    }
}

const BLACK: Rgba = Rgba::new(0, 0, 0);
const WHITE: Rgba = Rgba::new(255, 255, 255);

/// Every colour a screen may draw with (07 §2.1). Measures (radii, spacing) do not vary
/// with a preset: they are the constants below, set once on the `Palette` global.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tokens {
    pub accent: Rgba,
    pub accent_pressed: Rgba,
    pub background: Rgba,
    pub surface: Rgba,
    pub surface_elevated: Rgba,
    /// The floating player bar (`chrome.bar_color`): #1e1e1e in Refine, lighter than the
    /// menus. Its own token because the bar is the one surface that is never a menu.
    pub bar: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_tertiary: Rgba,
    pub separator: Rgba,
    pub control_fill: Rgba,
}

/// Corner radii and the spacing unit, in dp (07 §2.2).
pub const RADIUS_S: f32 = 8.0;
pub const RADIUS_M: f32 = 12.0;
pub const RADIUS_L: f32 = 16.0;
pub const RADIUS_XL: f32 = 24.0;
pub const SPACING_UNIT: f32 = 4.0;

// --- Apple Music, from 07 §2.2 -------------------------------------------------
//
// `accent-pressed`, `text-tertiary` and `control-fill` are in the token list but not in
// that document's value table; the values below are the iOS ones they stand for, and the
// pressed accent is the accent taken 15 % toward black. Task 08 is where the table says
// these are tuned.
//
// The accent is 07 §2.2's #FA2D48, not the preset file's #fa586a: the design document is
// the Android decision, and the file's value is the desktop theme's.

const APPLE_ACCENT: Rgba = Rgba::new(0xFA, 0x2D, 0x48);
const APPLE_ACCENT_PRESSED: Rgba = Rgba::new(0xD4, 0x26, 0x3D);

const APPLE_DARK: Tokens = Tokens {
    accent: APPLE_ACCENT,
    accent_pressed: APPLE_ACCENT_PRESSED,
    background: BLACK,
    surface: Rgba::new(0x1C, 0x1C, 0x1E),
    surface_elevated: Rgba::new(0x2C, 0x2C, 0x2E),
    bar: Rgba::new(0x1C, 0x1C, 0x1E),
    text_primary: WHITE,
    text_secondary: Rgba::new(0x8E, 0x8E, 0x93),
    text_tertiary: Rgba::new(0x63, 0x63, 0x66),
    separator: Rgba::new(0x38, 0x38, 0x3A),
    control_fill: Rgba::with_alpha(0xFF, 0xFF, 0xFF, 0x1A),
};

const APPLE_LIGHT: Tokens = Tokens {
    accent: APPLE_ACCENT,
    accent_pressed: APPLE_ACCENT_PRESSED,
    background: WHITE,
    surface: Rgba::new(0xF2, 0xF2, 0xF7),
    surface_elevated: WHITE,
    bar: WHITE,
    text_primary: BLACK,
    text_secondary: Rgba::new(0x6C, 0x6C, 0x70),
    text_tertiary: Rgba::new(0x8E, 0x8E, 0x93),
    separator: Rgba::new(0xC6, 0xC6, 0xC8),
    control_fill: Rgba::with_alpha(0x00, 0x00, 0x00, 0x14),
};

/// A preset as Android uses it: the name it shows and the tokens of both modes.
#[derive(Clone, PartialEq, Debug)]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub dark: Tokens,
    pub light: Tokens,
    /// The desktop's `app.all_bold`: Refine sets every role bold (700/800). Rust writes
    /// it into the `Typography` global; a preset that does not name it keeps the design
    /// document's weights.
    pub all_bold: bool,
}

impl Preset {
    pub fn tokens(&self, dark: bool) -> Tokens {
        if dark {
            self.dark
        } else {
            self.light
        }
    }
}

/// The presets, embedded so the APK needs no asset unpacking and no file lookup at
/// startup. The stems are checked against the files and each file's own `id` by the tests.
const FILES: &[(&str, &str)] = &[
    ("ad-nextgen", include_str!("../../assets/themes/presets/ad-nextgen.json")),
    ("apple-music-v3", include_str!("../../assets/themes/presets/apple-music-v3.json")),
    ("apple-music", include_str!("../../assets/themes/presets/apple-music.json")),
    ("burn", include_str!("../../assets/themes/presets/burn.json")),
    ("clarity-theme", include_str!("../../assets/themes/presets/clarity-theme.json")),
    ("classic", include_str!("../../assets/themes/presets/classic.json")),
    ("colorful-vocals", include_str!("../../assets/themes/presets/colorful-vocals.json")),
    ("darky", include_str!("../../assets/themes/presets/darky.json")),
    ("dynamic-background", include_str!("../../assets/themes/presets/dynamic-background.json")),
    ("eblp", include_str!("../../assets/themes/presets/eblp.json")),
    ("expressive", include_str!("../../assets/themes/presets/expressive.json")),
    ("fluent", include_str!("../../assets/themes/presets/fluent.json")),
    ("glassy-blur", include_str!("../../assets/themes/presets/glassy-blur.json")),
    ("lucid", include_str!("../../assets/themes/presets/lucid.json")),
    ("lyric-glow", include_str!("../../assets/themes/presets/lyric-glow.json")),
    ("material3", include_str!("../../assets/themes/presets/material3.json")),
    ("minimal", include_str!("../../assets/themes/presets/minimal.json")),
    ("minimalism-music", include_str!("../../assets/themes/presets/minimalism-music.json")),
    ("modern-player", include_str!("../../assets/themes/presets/modern-player.json")),
    ("opacity-based-karaoke", include_str!("../../assets/themes/presets/opacity-based-karaoke.json")),
    ("recover-theme", include_str!("../../assets/themes/presets/recover-theme.json")),
    ("spicy-for-ytm", include_str!("../../assets/themes/presets/spicy-for-ytm.json")),
    ("spinning-record", include_str!("../../assets/themes/presets/spinning-record.json")),
    ("spotifont", include_str!("../../assets/themes/presets/spotifont.json")),
    ("spotlight", include_str!("../../assets/themes/presets/spotlight.json")),
    ("sustain", include_str!("../../assets/themes/presets/sustain.json")),
    ("thejosueps-equal-tweaks-id", include_str!("../../assets/themes/presets/thejosueps-equal-tweaks-id.json")),
    ("wolfthee-theme-bytm", include_str!("../../assets/themes/presets/wolfthee-theme-bytm.json")),
    ("youtube-tv-theme", include_str!("../../assets/themes/presets/youtube-tv-theme.json")),
    ("ytm-rs", include_str!("../../assets/themes/presets/ytm-rs.json")),
];

/// The catalogue, parsed once. A file that fails to parse is logged and left out; the
/// tests below fail first if that ever happens.
pub fn presets() -> &'static [Preset] {
    static PRESETS: OnceLock<Vec<Preset>> = OnceLock::new();
    PRESETS.get_or_init(|| {
        FILES
            .iter()
            .filter_map(|(stem, json)| match parse(json, stem) {
                Ok(preset) => Some(preset),
                Err(e) => {
                    log::warn!("theme: preset {stem} couldn't be read: {e}");
                    None
                }
            })
            .collect()
    })
}

/// The preset with this id, or the default Refine when it is unknown: a saved theme that
/// this build no longer carries must not leave the app without one.
pub fn preset_or_default(id: &str) -> &'static Preset {
    presets()
        .iter()
        .find(|p| p.id == id)
        .or_else(|| presets().iter().find(|p| p.id == DEFAULT_ID))
        .unwrap_or_else(|| unreachable!("the default Refine preset is always embedded"))
}

/// The theme switcher's strings, in `share-log-label`'s style: the button's label, the
/// preset's name and the current mode's. The name is the theme's own data and passes
/// through as it comes; the rest are the app's strings, through `tr!` like every other
/// text the app shows (CONTRIBUTING). Debug builds only: the switcher is task 08's
/// proof on a phone while there is no Settings screen yet.
pub fn debug_labels(name: &str, dark: bool) -> (String, String, String) {
    (
        crate::tr!("ui-theme-debug-next").to_owned(),
        name.to_owned(),
        if dark { crate::tr!("ui-mode-dark") } else { crate::tr!("ui-mode-light") }.to_owned(),
    )
}

// --- reading the preset files --------------------------------------------------

/// The fields Android takes from a desktop preset. Every other field is ignored on
/// purpose: lyrics, cover layout and web chrome have no Android equivalent in v1.
#[derive(Deserialize)]
struct Doc {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    accent: String,
    #[serde(default)]
    background: Background,
    #[serde(default)]
    app: App,
    #[serde(default)]
    chrome: Chrome,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Chrome {
    /// The floating player bar's solid, e.g. Refine's #1e1e1e.
    bar_color: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Background {
    /// The theme's flat background, or the colour its pages sit on. Empty when the theme
    /// lives on album art, which on Android arrives with the artwork (task 20).
    solid: String,
    solid_light: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct App {
    /// Menus and popups: the desktop's elevated surface.
    menu_color: String,
    text_color: String,
    text_dim: String,
    /// Refine's `all_bold`: every interface role uses the bold cut.
    all_bold: bool,
}

fn parse(json: &str, stem: &'static str) -> Result<Preset, serde_json::Error> {
    let doc: Doc = serde_json::from_str(json)?;
    // The id in the file is what a saved theme records; the stem is only a check.
    let id = if doc.id.is_empty() { stem.to_owned() } else { doc.id.clone() };
    let name = if doc.name.is_empty() { stem.to_owned() } else { doc.name.clone() };
    let named_accent = parse_hex(&doc.accent).unwrap_or(APPLE_ACCENT);
    Ok(Preset {
        dark: derive(named_accent, &doc, true),
        light: derive(named_accent, &doc, false),
        id,
        name,
        all_bold: doc.app.all_bold,
    })
}

/// One mode's tokens from a preset's own colours. `dark` picks the side, and with it the
/// background the preset has for it, if any.
fn derive(accent: Rgba, doc: &Doc, dark: bool) -> Tokens {
    let background = background_for(doc, dark);
    // A white accent on a white page (or a black one on black) is no accent: it is taken
    // toward the text colour just far enough to be seen, as the desktop does.
    let accent = visible_on(accent, background);
    // A preset's own text colour is kept only on the side it reads on: light text from a
    // dark preset would vanish on the light background this mode falls back to.
    let ink = parse_hex(&doc.app.text_color)
        .filter(|c| contrast(*c, background) >= MIN_TEXT_CONTRAST)
        .unwrap_or_else(|| if luminance(background) < 0.18 { WHITE } else { BLACK });
    // Same for a menu colour: it names the elevated surface of the side it was written for.
    let elevated = parse_hex(&doc.app.menu_color).filter(|c| sides_match(*c, background));
    let surface_elevated = elevated.unwrap_or_else(|| mix(background, ink, ELEVATED_STEP));
    // The floating player bar has its own colour (`chrome.bar_color`); when the preset
    // does not name one, or it belongs to the other mode, the elevated surface stands in.
    let bar = parse_hex(&doc.chrome.bar_color)
        .filter(|c| sides_match(*c, background))
        .unwrap_or(surface_elevated);
    Tokens {
        accent,
        accent_pressed: mix(accent, BLACK, 0.15),
        background,
        surface: mix(background, ink, SURFACE_STEP),
        surface_elevated,
        bar,
        text_primary: ink,
        text_secondary: parse_hex(&doc.app.text_dim)
            .filter(|c| contrast(*c, background) >= SECONDARY_CONTRAST)
            .unwrap_or_else(|| readable_fade(ink, background, SECONDARY_CONTRAST)),
        text_tertiary: readable_fade(ink, background, TERTIARY_CONTRAST),
        separator: mix(background, ink, SEPARATOR_STEP),
        control_fill: if dark { Rgba::with_alpha(0xFF, 0xFF, 0xFF, 0x1A) } else { Rgba::with_alpha(0x00, 0x00, 0x00, 0x14) },
    }
}

fn background_for(doc: &Doc, dark: bool) -> Rgba {
    let dark_side = parse_hex(&doc.background.solid).filter(|c| !sides_match(*c, WHITE));
    let light_side = parse_hex(&doc.background.solid_light)
        .or_else(|| parse_hex(&doc.background.solid).filter(|c| sides_match(*c, WHITE)));
    let own = if dark { dark_side } else { light_side };
    own.unwrap_or(if dark { APPLE_DARK.background } else { APPLE_LIGHT.background })
}

/// Whether a colour belongs on the same side (dark or light) as a reference one.
fn sides_match(c: Rgba, reference: Rgba) -> bool {
    (luminance(c) < 0.18) == (luminance(reference) < 0.18)
}

// --- colour maths ----------------------------------------------------------------

/// A preset's own text colour must at least be visible before it is trusted.
const MIN_TEXT_CONTRAST: f32 = 3.0;
/// An accent is drawn on buttons, chips and the transport: 3:1 against the page (07 §10).
const MIN_ACCENT_CONTRAST: f32 = 3.0;
const SECONDARY_CONTRAST: f32 = 4.5;
const TERTIARY_CONTRAST: f32 = 3.0;
const SURFACE_STEP: f32 = 0.06;
const ELEVATED_STEP: f32 = 0.11;
const SEPARATOR_STEP: f32 = 0.12;

/// `#rgb`, `#rrggbb` and `#rrggbbaa`, with or without the `#`. Symbolic values such as
/// `system` or `cover` are not colours and come back as `None`.
fn parse_hex(text: &str) -> Option<Rgba> {
    let s = text.trim().trim_start_matches('#');
    // Rebased below by bytes, so anything multibyte is out first: a theme file can
    // carry any string, and slicing one mid-character would panic.
    if !s.is_ascii() {
        return None;
    }
    let channel = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    match s.len() {
        3 => {
            let short = |i: usize| u8::from_str_radix(&s[i..=i], 16).ok().map(|v| v * 0x11);
            Some(Rgba::new(short(0)?, short(1)?, short(2)?))
        }
        6 => Some(Rgba::new(channel(0)?, channel(2)?, channel(4)?)),
        8 => Some(Rgba::with_alpha(channel(0)?, channel(2)?, channel(4)?, channel(6)?)),
        _ => None,
    }
}

/// `a` at `t` of the way toward `b`; the alpha is blended too.
fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let lerp = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Rgba { r: lerp(a.r, b.r), g: lerp(a.g, b.g), b: lerp(a.b, b.b), a: lerp(a.a, b.a) }
}

/// WCAG 2.x relative luminance.
fn luminance(c: Rgba) -> f32 {
    let lin = |v: u8| {
        let s = v as f32 / 255.0;
        if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// WCAG 2.x contrast between two opaque colours.
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The dimmest text colour that still reaches `ratio` against `background` (07 §10):
/// `ink` faded toward the background as far as the floor allows. An ink that starts
/// below the floor — a preset's own colour that barely reads — is lifted toward the
/// readable extreme instead, so the floor holds whatever the preset is.
fn readable_fade(ink: Rgba, background: Rgba, ratio: f32) -> Rgba {
    let raising = contrast(ink, background) < ratio;
    let far = if luminance(ink) >= luminance(background) { WHITE } else { BLACK };
    // t = 0 is `ink`; t = 1 is `far` when raising, `background` when dimming. Raising
    // keeps the smallest t that passes (lo fails, hi passes); fading keeps the largest
    // (lo passes, hi fails).
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..12 {
        let mid = (lo + hi) / 2.0;
        let blended = if raising { mix(ink, far, mid) } else { mix(ink, background, mid) };
        let passes = contrast(blended, background) >= ratio;
        if passes == raising { hi = mid } else { lo = mid }
    }
    mix(ink, if raising { far } else { background }, if raising { hi } else { lo })
}

/// The accent taken toward the text colour until it stands out from the page. Most
/// presets name no accent at all; the ones that name white were written for a dark page,
/// and on Android's light mode white on white is not a control.
fn visible_on(accent: Rgba, background: Rgba) -> Rgba {
    if contrast(accent, background) >= MIN_ACCENT_CONTRAST {
        return accent;
    }
    let ink = if luminance(background) < 0.18 { WHITE } else { BLACK };
    for step in 1..=20 {
        let blended = mix(accent, ink, step as f32 / 20.0);
        if contrast(blended, background) >= MIN_ACCENT_CONTRAST {
            return blended;
        }
    }
    ink
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The embedded preset by id — the same look-up `preset.rs`'s own tests do. Written
    /// as a helper so no test text spells the branch the desktop forbids: nothing
    /// outside `preset.rs` branches on a theme's id (`preset.rs`'s
    /// `nothing_branches_on_a_theme`), and this module never does in shipped code.
    fn find(id: &str) -> &'static Preset {
        presets().iter().find(|p| p.id == id).expect("the preset is embedded")
    }

    #[test]
    fn all_thirty_presets_load_with_their_own_identity() {
        let presets = presets();
        assert_eq!(presets.len(), FILES.len(), "every embedded preset parses");
        assert_eq!(presets.len(), 30, "the 30 presets of 07 §7.1");
        let mut ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 30, "no id repeats");
        for preset in presets {
            assert!(!preset.name.is_empty(), "{} has a name to show", preset.id);
        }
    }

    #[test]
    fn each_file_is_embedded_once_under_its_own_name() {
        let mut embedded: Vec<&str> = FILES.iter().map(|(stem, _)| *stem).collect();
        embedded.sort_unstable();
        let mut on_disk: Vec<String> = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/themes/presets"))
            .expect("the presets folder")
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .filter_map(|path| path.file_stem().and_then(|stem| stem.to_str()).map(str::to_owned))
            .collect();
        on_disk.sort_unstable();
        assert_eq!(embedded, on_disk, "a preset added or renamed on disk must be added here");
        for ((stem, _), preset) in FILES.iter().zip(presets()) {
            assert_eq!(*stem, preset.id, "{stem}.json declares another id");
        }
    }

    #[test]
    fn refine_is_the_default_and_uses_its_own_colours_and_bold() {
        let refine = preset_or_default(DEFAULT_ID);
        assert_eq!(refine.id, "apple-music-v3");
        assert_eq!(refine.name, "Apple Music Refine");
        // D13/task 08's follow-up: Refine is the default and keeps its own file colours,
        // derived through the same WCAG-safe path every other preset takes.
        assert!(refine.all_bold, "Refine draws every interface role bold");
        assert_eq!(refine.dark.accent, APPLE_ACCENT);
        assert_eq!(refine.dark.background, BLACK);
        assert_eq!(refine.dark.text_primary, WHITE);
        assert_eq!(refine.dark.surface, mix(BLACK, WHITE, SURFACE_STEP));
        assert_eq!(refine.dark.surface_elevated, Rgba::new(0x0A, 0x0A, 0x0A));
        assert_eq!(refine.dark.bar, Rgba::new(0x1E, 0x1E, 0x1E));
        assert_eq!(refine.light.background, WHITE);
        assert_eq!(refine.light.text_primary, BLACK);
        // Both modes share the accent; the two modes are not the same palette.
        assert_eq!(refine.dark.accent, refine.light.accent);
        assert_ne!(refine.dark.background, refine.light.background);
        // An unknown saved theme lands on the default instead of nothing.
        assert_eq!(preset_or_default("a-theme-that-was-removed").id, DEFAULT_ID);
    }

    #[test]
    fn text_stays_readable_in_every_preset_and_both_modes() {
        for preset in presets() {
            for dark in [true, false] {
                let t = preset.tokens(dark);
                let mode = if dark { "dark" } else { "light" };
                let on_background = |c: Rgba| contrast(c, t.background);
                assert!(
                    on_background(t.text_primary) >= 4.5,
                    "{} ({mode}): main text {:.1}:1",
                    preset.id,
                    on_background(t.text_primary)
                );
                assert!(
                    on_background(t.text_secondary) >= 4.5,
                    "{} ({mode}): secondary text {:.1}:1",
                    preset.id,
                    on_background(t.text_secondary)
                );
                assert!(
                    on_background(t.text_tertiary) >= 3.0,
                    "{} ({mode}): tertiary text {:.1}:1",
                    preset.id,
                    on_background(t.text_tertiary)
                );
                // The accent is drawn on buttons and the play controls, so it must be
                // distinguishable from the page too.
                assert!(on_background(t.accent) >= 3.0, "{} ({mode}): accent on background", preset.id);
            }
        }
    }

    #[test]
    fn a_preset_without_colours_falls_back_to_apple_musics_neutrals() {
        let doc: Doc = serde_json::from_str(r#"{"id":"bare","name":"Bare"}"#).unwrap();
        let dark = derive(APPLE_ACCENT, &doc, true);
        assert_eq!(dark.background, APPLE_DARK.background);
        assert_eq!(dark.text_primary, APPLE_DARK.text_primary);
        assert_eq!(dark.surface, mix(APPLE_DARK.background, WHITE, SURFACE_STEP));
        let light = derive(APPLE_ACCENT, &doc, false);
        assert_eq!(light.background, APPLE_LIGHT.background);
        assert_eq!(light.text_primary, APPLE_LIGHT.text_primary);
    }

    #[test]
    fn a_presets_own_colours_are_read_but_not_trusted_blindly() {
        // material3 names a dark background, a menu and a text colour.
        let material = find("material3");
        assert_eq!(material.dark.background, Rgba::new(0x1A, 0x11, 0x10));
        assert_eq!(material.dark.surface_elevated, Rgba::new(0x27, 0x1D, 0x1C));
        assert_eq!(material.dark.text_primary, Rgba::new(0xF1, 0xDE, 0xDC));
        // Its colours are for dark pages, so light mode does not reuse them.
        assert_eq!(material.light.background, APPLE_LIGHT.background);
        assert_eq!(material.light.text_primary, BLACK);

        // fluent is the only preset with a light background.
        let fluent = find("fluent");
        assert_eq!(fluent.light.background, Rgba::new(0xF3, 0xF3, 0xF3));
        assert_eq!(fluent.light.text_primary, BLACK);
    }

    #[test]
    fn colours_parse_only_when_they_are_colours() {
        assert_eq!(parse_hex("#fa2d48"), Some(Rgba::new(0xFA, 0x2D, 0x48)));
        assert_eq!(parse_hex("fa2d48"), Some(Rgba::new(0xFA, 0x2D, 0x48)));
        assert_eq!(parse_hex("#fff"), Some(WHITE));
        assert_eq!(parse_hex("#FFFFFF1A"), Some(Rgba::with_alpha(0xFF, 0xFF, 0xFF, 0x1A)));
        // Symbolic accents name a source, not a colour: `system` and `cover` fall back.
        assert_eq!(parse_hex("system"), None);
        assert_eq!(parse_hex("cover"), None);
        assert_eq!(parse_hex(""), None);
        assert_eq!(parse_hex("#12345"), None);
    }

    #[test]
    fn a_dimmer_text_colour_keeps_its_ratio() {
        let (ink, background) = (WHITE, BLACK);
        for ratio in [3.0, 4.5, 7.0] {
            let faded = readable_fade(ink, background, ratio);
            assert!(contrast(faded, background) >= ratio, "{ratio}");
            assert!(contrast(faded, background) < ratio + 0.2, "{ratio} is not overshot");
        }
        // An ink below the floor is lifted toward the readable extreme, not left failing.
        let lifted = readable_fade(Rgba::new(0x40, 0x40, 0x40), BLACK, 4.5);
        assert!(contrast(lifted, BLACK) >= 4.5, "{lifted:?}");
        assert!(luminance(lifted) < 1.0, "still grey, not pure white");
        assert_eq!(Rgba::new(0xFA, 0x2D, 0x48).argb(), 0xFFFA_2D48, "argb for slint::Color");
    }
}
