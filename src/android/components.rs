//! The component library's strings (task 10).
//!
//! The `.slint` components take every visible label as an in-property; this module is
//! where the shared library fills them through `tr!`, because `$crate::i18n` is private
//! to the crate and the `bestrs-android` cdylib cannot call the macro (the same
//! arrangement task 05 used for the share-log button).
//!
//! The gallery strings are debug-only in practice: release builds never push the
//! gallery page, so they are only read before `window.run()` and cost one allocation
//! per run. The shell labels (play/pause/next) are used by the mini player's debug slot
//! today and by playback in tasks 18-20.

/// Every string the debug component gallery shows, in the order the `.slint` global
/// expects. Keeping them in one struct keeps the call site in `android_main` readable.
pub struct GalleryLabels {
    pub title: &'static str,
    pub track_row: &'static str,
    pub shelf: &'static str,
    pub collapsing_header: &'static str,
    pub chip: &'static str,
    pub sheet: &'static str,
    pub slider: &'static str,
    pub skeleton: &'static str,
    pub snackbar: &'static str,
    pub tab_bar: &'static str,
    pub mini_player: &'static str,
    pub demo_title: &'static str,
    pub demo_artist: &'static str,
    pub demo_duration: &'static str,
    pub demo_section: &'static str,
    pub demo_subtitle: &'static str,
    pub demo_chip: &'static str,
    pub demo_sheet_title: &'static str,
    pub demo_row_title: &'static str,
    pub demo_row_detail: &'static str,
    pub demo_error: &'static str,
    pub demo_message: &'static str,
    pub demo_action: &'static str,
    pub menu: &'static str,
    pub see_all: &'static str,
    pub play: &'static str,
    pub pause: &'static str,
    pub shuffle: &'static str,
    pub close: &'static str,
    pub next: &'static str,
    pub loading: &'static str,
}

/// The gallery's five state captions, in `ComponentState` order.
pub fn gallery_state_labels() -> [&'static str; 5] {
    [
        crate::tr!("components-state-normal"),
        crate::tr!("components-state-pressed"),
        crate::tr!("components-state-disabled"),
        crate::tr!("components-state-loading"),
        crate::tr!("components-state-error"),
    ]
}

/// The labels the gallery shows for itself and its demo rows.
pub fn gallery_labels() -> GalleryLabels {
    GalleryLabels {
        title: crate::tr!("components-title"),
        track_row: crate::tr!("components-track-row"),
        shelf: crate::tr!("components-shelf"),
        collapsing_header: crate::tr!("components-collapsing-header"),
        chip: crate::tr!("components-chip"),
        sheet: crate::tr!("components-sheet"),
        slider: crate::tr!("components-slider"),
        skeleton: crate::tr!("components-skeleton"),
        snackbar: crate::tr!("components-snackbar"),
        tab_bar: crate::tr!("components-tab-bar"),
        mini_player: crate::tr!("components-mini-player"),
        demo_title: crate::tr!("components-demo-title"),
        demo_artist: crate::tr!("components-demo-artist"),
        demo_duration: crate::tr!("components-demo-duration"),
        demo_section: crate::tr!("components-demo-section"),
        demo_subtitle: crate::tr!("components-demo-subtitle"),
        demo_chip: crate::tr!("components-demo-chip"),
        demo_sheet_title: crate::tr!("components-demo-sheet-title"),
        demo_row_title: crate::tr!("components-demo-row-title"),
        demo_row_detail: crate::tr!("components-demo-row-detail"),
        demo_error: crate::tr!("components-demo-error"),
        demo_message: crate::tr!("components-demo-message"),
        demo_action: crate::tr!("components-demo-action"),
        menu: crate::tr!("components-menu"),
        see_all: crate::tr!("components-see-all"),
        play: crate::tr!("components-play"),
        pause: crate::tr!("components-pause"),
        shuffle: crate::tr!("components-shuffle"),
        close: crate::tr!("components-close"),
        next: crate::tr!("components-next"),
        loading: crate::tr!("components-loading"),
    }
}

/// The labels the shell's mini player and the debug gallery button need, already
/// turned into owned strings for the `Nav` global.
pub struct ShellLabels {
    pub play: String,
    pub pause: String,
    pub next: String,
    pub open_components: String,
}

pub fn shell_labels() -> ShellLabels {
    ShellLabels {
        play: crate::tr!("components-play").to_owned(),
        pause: crate::tr!("components-pause").to_owned(),
        next: crate::tr!("components-next").to_owned(),
        open_components: crate::tr!("components-open").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_gallery_string_is_filled() {
        let labels = gallery_labels();
        for (name, value) in [
            ("title", labels.title),
            ("track row", labels.track_row),
            ("shelf", labels.shelf),
            ("collapsing header", labels.collapsing_header),
            ("chip", labels.chip),
            ("sheet", labels.sheet),
            ("slider", labels.slider),
            ("skeleton", labels.skeleton),
            ("snackbar", labels.snackbar),
            ("tab bar", labels.tab_bar),
            ("mini player", labels.mini_player),
            ("demo title", labels.demo_title),
            ("demo artist", labels.demo_artist),
            ("demo duration", labels.demo_duration),
            ("demo section", labels.demo_section),
            ("demo subtitle", labels.demo_subtitle),
            ("demo chip", labels.demo_chip),
            ("demo sheet title", labels.demo_sheet_title),
            ("demo row title", labels.demo_row_title),
            ("demo row detail", labels.demo_row_detail),
            ("demo error", labels.demo_error),
            ("demo message", labels.demo_message),
            ("demo action", labels.demo_action),
            ("menu", labels.menu),
            ("see all", labels.see_all),
            ("play", labels.play),
            ("pause", labels.pause),
            ("shuffle", labels.shuffle),
            ("close", labels.close),
            ("next", labels.next),
            ("loading", labels.loading),
        ] {
            assert!(!value.is_empty(), "gallery label {name} is empty");
        }
        let states = gallery_state_labels();
        assert_eq!(states.len(), 5, "the gallery shows exactly five states");
        assert!(states.iter().all(|s| !s.is_empty()), "a state caption is empty");
    }

    #[test]
    fn shell_labels_are_filled() {
        let labels = shell_labels();
        assert!(!labels.play.is_empty());
        assert!(!labels.pause.is_empty());
        assert!(!labels.next.is_empty());
        assert!(!labels.open_components.is_empty());
    }
}