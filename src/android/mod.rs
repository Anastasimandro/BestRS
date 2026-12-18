//! Android-only platform glue. The desktop never compiles any of this tree: it is
//! declared with `#[cfg(target_os = "android")]` in `lib.rs`, and the `bestrs-android`
//! crate reaches it as `ytm_rs::android::…` (02 §1).
//!
//! `platform` holds what the system hands Rust over JNI: the app's folders (03), the UI
//! configuration the token system needs (08) and the network (06-07); the wake lock moved
//! to Kotlin's playback service in task 22. `diagnostics` holds the log, the panic files
//! and the share sheet (05). `controller`
//! holds the shell's navigation state (09) and the `Req`/`Resp` bridge with Home (11);
//! `images` is the artwork pipeline and the precomputed blur (11).

/// Animated covers (the desktop's `canvas` and `video::Loop`, reused): the clip for the song
/// on Now Playing, decoded frame by frame into plain RGBA for the cdylib to hand to Slint.
pub mod cover_clip;
pub mod diagnostics;
pub mod keystore;
pub mod platform;
/// The panel refresh rate (task 21, D5): the `ANativeWindow` the cdylib hands over, the
/// panel's rate read once over JNI, and the request that gives the lyrics their 120 Hz.
pub mod frame_rate;
/// PO tokens (task 18b-ii): the BotGuard minter runs in Kotlin's headless WebView; this is
/// the one Rust→Kotlin call, made while the resolver builds a signed player request.
pub mod potoken;

/// The token catalogue (task 08). The file lives in `src/android/` but is declared in
/// `lib.rs` for the host too, so its tests run in `cargo test`; this re-export keeps the
/// `android::theme` path the rest of the port uses.
pub use crate::android_theme as theme;
/// The shell's navigation state (task 09), declared the same way for the same reason.
pub use crate::android_controller as controller;
/// The component library's strings (task 10): every visible label the gallery and the
/// shell's mini player show, through tr!.
pub use crate::android_components as components;
/// The artwork pipeline (task 11): download, decode at screen size, memory and disk
/// cache, and the precomputed blur of 07 §3.
pub use crate::android_images as images;
/// The Android settings (task 17): the persisted choices and the one file they live in,
/// declared in `lib.rs` for the host too so its tests run in the normal suite.
pub use crate::android_settings as settings;
/// The Android playback state (task 19): the queue, its repeat/shuffle, prefetch, gapless
/// stage-next and the session restored across launches. Declared in `lib.rs` for the host
/// too, so its state machine is tested in the normal suite.
pub use crate::android_playback as playback;
/// The Android sign-in routing (task 23): pure Rust, declared in `lib.rs` for the host
/// too so its test runs in the normal suite; the cdylib holds the JNI method.
pub use crate::android_login as login;
/// The media session bridge (task 22): the Kotlin command queue and the snapshot
/// publisher, declared in `lib.rs` for the host too so their state machines are tested in
/// the normal suite; the JNI entry points live in the cdylib.
pub use crate::android_media as media;
/// The Downloads page state (task 24): the run progress and the Wi-Fi-only gate, declared
/// in `lib.rs` for the host too so its rules are tested in the normal suite.
pub use crate::android_downloads as downloads;
/// The Now Playing heart (task 25): the rating read for the song on screen and the like
/// sent from the phone, declared in `lib.rs` for the host too so its rules are tested in
/// the normal suite.
pub use crate::android_ratings as ratings;
/// Uploading music from the phone (task 25): the picked files' paths routed into the one
/// `Req::Upload` the desktop uses, declared in `lib.rs` for the host too so its test runs
/// in the normal suite; the JNI entry point lives in the cdylib.
pub use crate::android_uploads as uploads;
