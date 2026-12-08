//! The panel refresh rate (D5, 07 §4). Android pins an app to 60 Hz unless it asks for the
//! panel's rate: on the reference `garnet` the display runs at 120 Hz but the app presented
//! at 60 (measured 2026-12-09: `dumpsys SurfaceFlinger --latency` gave a 16.7 ms median with
//! no request, and 8.33 ms once asked). Slint owns the `ANativeWindow` through
//! `android-activity`, so the cdylib hands that window here when android-activity creates it;
//! this module keeps it, the panel's highest rate (read once over JNI, never a hardcoded 120)
//! and whether the screen on show wants the high rate, and calls `ANativeWindow_setFrameRate`
//! only when that wish changes — never per frame (02 §4).
//!
//! The rate is asked for while the lyrics screen shows (07 §11: the karaoke sweep needs it)
//! and handed back to the system when it closes, so a static screen is not left at 120 (D5,
//! 07 §4.3: "120 when it shows", not "120 always"). A failure is logged, not fatal: the app
//! simply stays at the system rate, which is what a phone that cannot do more would give.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use ndk::native_window::{FrameRateCompatibility, NativeWindow};

/// The window android-activity created, between its `InitWindow` and `TerminateWindow`.
/// `None` means there is nothing to ask yet (before the first frame, or after teardown).
static WINDOW: Mutex<Option<NativeWindow>> = Mutex::new(None);
/// The panel's highest supported rate, as `f32` bits; 0 until the cdylib reads it.
static PANEL_HZ: AtomicU32 = AtomicU32::new(0);
/// Whether the screen on show wants the panel rate (the lyrics, 07 §11).
static WANT_HIGH: AtomicBool = AtomicBool::new(false);

/// The cdylib hands the window android-activity created, or `None` when it is being torn
/// down. Tells the window the current wish straight away, so the first lyrics frame is
/// already at the panel rate.
pub fn set_window(window: Option<NativeWindow>) {
    if let Ok(mut slot) = WINDOW.lock() {
        *slot = window;
    }
    apply();
}

/// Forgets the window (android-activity terminated it); the next `InitWindow` gives a new one.
pub fn clear_window() {
    if let Ok(mut slot) = WINDOW.lock() {
        *slot = None;
    }
}

/// The panel's highest supported rate, read once at startup (07 §4.2: ask for the panel
/// rate, never a hardcoded 120).
pub fn set_panel_hz(hz: f32) {
    PANEL_HZ.store(hz.to_bits(), Ordering::Relaxed);
}

/// The lyrics screen opened or closed: ask for the panel rate while it shows, hand the
/// choice back to the system when it goes (07 §4.3: the static screen needs no 120). Only
/// the change reaches `ANativeWindow_setFrameRate`.
pub fn set_high(on: bool) {
    if WANT_HIGH.swap(on, Ordering::Relaxed) != on {
        apply();
    }
}

/// Asks the window for the rate the current wish implies: the panel's while the lyrics show,
/// 0 (the system's choice) otherwise.
fn apply() {
    let hz = if WANT_HIGH.load(Ordering::Relaxed) {
        f32::from_bits(PANEL_HZ.load(Ordering::Relaxed))
    } else {
        0.0
    };
    // A panel rate the JNI read has not filled in yet: do not guess one.
    if hz.is_nan() || (hz > 0.0 && hz < 1.0) {
        return;
    }
    let Ok(slot) = WINDOW.lock() else { return };
    let Some(window) = slot.as_ref() else { return };
    // `FIXED_SOURCE`: the content is produced for this rate, so the system may switch the
    // display to match it (01 D4/D5). 0 Hz is the "let the system decide" reset.
    match window.set_frame_rate(hz, FrameRateCompatibility::FixedSource) {
        Ok(()) if hz > 0.0 => log::info!("frame rate: the panel rate {hz} Hz is requested (lyrics)"),
        Ok(()) => log::info!("frame rate: the system's rate is left to decide (lyrics closed)"),
        Err(e) => log::warn!("frame rate: couldn't request {hz} Hz: {e}"),
    }
}
