//! Uploading music from the phone (task 25): Kotlin's file picker hands the picked
//! files' paths over JNI and this turns them into the same `Req::Upload` the desktop's
//! "Upload music" sends (02 §4).
//!
//! The files are chosen with the Storage Access Framework (`UploadActivity`, no storage
//! permission, D9) and copied into the app's cache directory first: Rust reads real
//! paths, and a `content://` URI is not one. The copy is temporary — the controller
//! deletes it once `Resp::Uploaded` says the bytes went up.
//!
//! Like `login.rs`, this module is pure Rust — a sink of `Req`s set once at startup —
//! so the host compiles it and its test runs in `cargo test` (02 §12); only the JNI
//! method that calls [`on_files`] lives in the cdylib. The call runs on the picker's
//! worker thread, which is why it goes through a `Send` sink to the backend (as the
//! sign-in cookie does) instead of touching the controller's single-threaded state.

use std::path::PathBuf;
use std::sync::OnceLock;

use crate::backend::Req;

/// Where picked files go: the live backend's request channel. The same shape the
/// sign-in bridge uses (`android::login::Sink`), so there is one kind of sink in the app.
pub type Sink = std::sync::Arc<dyn Fn(Req) + Send + Sync>;

static SINK: OnceLock<Sink> = OnceLock::new();

/// Wired once from `android_main`, next to the sign-in bridge. Set once; a second call
/// is ignored (there is one backend per process).
pub fn install(sink: Sink) {
    let _ = SINK.set(sink);
}

/// The picker returned: its paths (one per line, as Kotlin sends them) become one
/// [`Req::Upload`], which the backend sends file by file and answers with
/// `Resp::Uploaded`. A state event — once per pick, never per frame (02 §4).
pub fn on_files(joined: String) {
    let files: Vec<PathBuf> = joined
        .split('\n')
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .collect();
    if files.is_empty() {
        log::warn!("uploads: the picker returned no files; nothing is sent");
        return;
    }
    // The count only; the paths are where the user keeps their music, not a secret, but
    // the log does not need their names either.
    log::info!("uploads: {} file(s) picked, sending them to the account", files.len());
    match SINK.get() {
        Some(sink) => sink(Req::Upload(files)),
        None => log::warn!("uploads: no backend sink installed yet"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The sink is process-wide, so this is the module's only test and it installs it
    /// first (`OnceLock`), like `login.rs`'s equivalent.
    #[test]
    fn picked_paths_become_one_upload_request() {
        let seen: std::sync::Arc<Mutex<Vec<Req>>> = Default::default();
        install({
            let seen = seen.clone();
            std::sync::Arc::new(move |req| seen.lock().unwrap().push(req))
        });

        on_files(String::new());
        on_files("\n  \n".to_owned());
        assert!(seen.lock().unwrap().is_empty(), "an empty pick sends nothing");

        on_files("/a/one.mp3\n/a/two.flac\n".to_owned());
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1, "one pick is one request");
        match &seen[0] {
            Req::Upload(files) => {
                assert_eq!(files.len(), 2);
                assert_eq!(files[0], PathBuf::from("/a/one.mp3"));
                assert_eq!(files[1], PathBuf::from("/a/two.flac"));
            }
            _ => panic!("the pick must become an upload"),
        }
    }
}