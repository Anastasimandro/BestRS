//! Android downloads (task 24): the progress of the albums, playlists and selections being
//! saved, in the shape the Library's Downloads tab shows, plus the Wi-Fi-only gate.
//!
//! This is pure state — `Resp::Downloads` goes in, view rows come out — so it is declared
//! in `lib.rs` for the host too (`#[cfg(any(target_os = "android", test))]`) and its tests
//! run in the normal `cargo test` suite (02 §12). The controller owns the `Backend` and
//! sends the `Req`s; the actual files, the queue and the SAF export live elsewhere
//! (`src/downloads.rs`, `src/android/platform.rs`).

use crate::backend::DownloadRun;

/// One album, playlist or selection being downloaded, as a page row binds it.
#[derive(Clone, PartialEq, Debug)]
pub struct RunView {
    /// The album's/playlist's id, or `selection-N`: the key a cancel carries.
    pub key: String,
    pub title: String,
    /// "12 of 30" while it runs, "Downloaded 30" once it is through.
    pub count: String,
    /// 0..1, for the progress bar.
    pub progress: f32,
    /// At least one song of the run could not be downloaded.
    pub failed: bool,
    pub cancelled: bool,
}

/// The runs on their way, newest-shown first as the backend sends them.
#[derive(Default)]
pub struct Downloads {
    runs: Vec<RunView>,
}

impl Downloads {
    pub fn new() -> Self {
        Self::default()
    }

    /// The runs as the page shows them.
    pub fn runs(&self) -> &[RunView] {
        &self.runs
    }

    /// Takes the runs the backend just sent (after a queue change or a song finishing).
    /// A run that is through is dropped here rather than left as a stale "Downloaded"
    /// card: its songs are listed in the tab from disk instead. The labels are built
    /// here, so the `.slint` file carries no English.
    pub fn on_runs(&mut self, runs: &[DownloadRun]) {
        self.runs = runs.iter().filter(|r| !r.finished()).map(run_view).collect();
    }

    /// Whether the run for `key` is still on its way (the collection page's button).
    pub fn active_for(&self, key: &str) -> bool {
        self.runs.iter().any(|r| r.key == key && !r.cancelled)
    }
}

fn run_view(r: &DownloadRun) -> RunView {
    let progress = if r.total == 0 { 0.0 } else { (r.done as f32 / r.total as f32).clamp(0.0, 1.0) };
    let count = crate::tr!("android-downloads-run-count", done = r.done as i64, total = r.total as i64);
    RunView { key: r.key.clone(), title: r.title.clone(), count, progress, failed: !r.failed.is_empty(), cancelled: r.cancelled }
}

/// Task 24's Wi-Fi-only gate (the settings' `download_wifi_only`, 10 §4): a download waits
/// on a metered connection (mobile data, a metered hotspot) unless the user turned the
/// setting off. Reading it is a couple of plain memory reads, never JNI.
pub fn wifi_blocked(settings: &crate::android_settings::Settings, metered: bool) -> bool {
    settings.download_wifi_only && metered
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::android_settings::Settings;

    fn run(key: &str, total: usize, done: usize, failed: Vec<String>, cancelled: bool) -> DownloadRun {
        DownloadRun { key: key.into(), title: format!("Title {key}"), total, done, failed, cancelled, ..Default::default() }
    }

    #[test]
    fn runs_become_rows_with_a_clamped_progress_and_a_count() {
        let mut d = Downloads::new();
        d.on_runs(&[run("PL1", 30, 12, Vec::new(), false), run("PL2", 7, 3, vec!["x".into()], false)]);
        let rows = d.runs();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].key, "PL1");
        assert!((rows[0].progress - 0.4).abs() < 1e-6);
        assert!(!rows[0].failed && !rows[0].cancelled);
        assert!(rows[1].failed, "a failed song marks the run");
        assert!(rows[1].count.contains('7'));
        // A run that is through vanishes from the cards: its songs are listed from disk.
        d.on_runs(&[run("PL2", 7, 7, Vec::new(), false)]);
        assert!(d.runs().is_empty());
    }

    #[test]
    fn a_run_with_nothing_to_do_is_already_through() {
        // `done >= total` is "finished", so a run with no songs is not a card (the backend
        // reports an empty list as an error, not a run; this is just the filter).
        let mut d = Downloads::new();
        d.on_runs(&[run("PL", 0, 0, Vec::new(), false)]);
        assert!(d.runs().is_empty());
    }

    #[test]
    fn a_run_is_active_until_it_is_cancelled() {
        let mut d = Downloads::new();
        d.on_runs(&[run("PL1", 10, 2, Vec::new(), false), run("PL2", 10, 0, Vec::new(), true)]);
        assert!(d.active_for("PL1"));
        assert!(!d.active_for("PL2"), "a cancelled run no longer shows as downloading");
        assert!(!d.active_for("PL3"));
    }

    #[test]
    fn wifi_only_blocks_a_metered_connection_only() {
        let mut s = Settings::default();
        assert!(s.download_wifi_only, "the default is Wi-Fi only");
        assert!(wifi_blocked(&s, true), "metered + Wi-Fi only waits");
        assert!(!wifi_blocked(&s, false), "an unmetered connection is fine");
        s.download_wifi_only = false;
        assert!(!wifi_blocked(&s, true), "the user allowed mobile data");
    }
}
