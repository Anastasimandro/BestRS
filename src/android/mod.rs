//! Android-only platform glue. The desktop never compiles any of this tree: it is
//! declared with `#[cfg(target_os = "android")]` in `lib.rs`, and the `bestrs-android`
//! crate reaches it as `ytm_rs::android::…` (02 §1).
//!
//! `platform` holds what the system hands Rust over JNI: the app's folders now; the
//! controller, the image pipeline and the refresh-rate request arrive with their tasks
//! (11 and 20/08). `diagnostics` holds the log, the panic files and the share sheet (05).

pub mod diagnostics;
pub mod platform;
