//! Signing in on Android (task 23): the WebView `LoginActivity` captures the
//! youtube.com cookies and hands them back over JNI; this turns them into the same
//! `Req::SetCookie` the desktop sign-in window uses, so the account is validated,
//! saved and the UI refreshed by the one path that already exists (02 §9, D10).
//!
//! Kotlin captures the cookie header only. The identity (`DELEGATED_SESSION_ID`,
//! `SESSION_INDEX`, `VISITOR_DATA`) is read server-side by `ytmapi::session_from_cookie`
//! when the request is handled, exactly as on the desktop. BitChord reads the page's
//! `ytcfg` in Compose (`auth/WebSession.kt`); we deliberately do not: the page config
//! can drift, while the shell's own answer cannot, so parsing it here would add a
//! second, weaker source of truth. Adapted, not copied.
//!
//! This module is pure Rust — a sink of `Req`s set once at startup — so the host
//! compiles it and its test runs in `cargo test` (02 §12); only the JNI method that
//! calls [`on_cookie`] lives in the cdylib.

use std::sync::{Arc, OnceLock};

use crate::backend::Req;

/// Where a captured cookie (and a sign-out) goes: the live backend's request channel.
pub type Sink = Arc<dyn Fn(Req) + Send + Sync>;

static SINK: OnceLock<Sink> = OnceLock::new();

/// Wired once from `android_main`, before the window runs. Set once; a second call is
/// ignored (there is one backend per process).
pub fn install(sink: Sink) {
    let _ = SINK.set(sink);
}

/// The sign-in WebView captured a signed-in cookie header: sign in through the one path
/// the desktop uses, which validates it before it is saved (`backend::set_cookie`).
/// A state event, not a query: it does not run per frame (02 §4).
pub fn on_cookie(cookie: String) {
    let cookie = cookie.trim().to_owned();
    if cookie.is_empty() {
        log::warn!("login: the sign-in window returned no cookies");
        return;
    }
    // Length only, never the value: the cookie is the account.
    log::info!("login: captured a {} byte cookie header, signing in", cookie.len());
    send(Req::SetCookie(cookie));
}

/// The user signed out: forget the session. The WebView's own Google cookies are cleared
/// by Kotlin first (D10's trap: the jar is separate from the app's, and a stale one would
/// send the next sign-in straight back into the previous account).
pub fn on_sign_out() {
    send(Req::Logout);
}

fn send(req: Req) {
    match SINK.get() {
        Some(sink) => sink(req),
        None => log::warn!("login: no backend sink installed yet"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The cookie becomes a `Req::SetCookie` (trimmed) and a sign-out a `Req::Logout`;
    /// an empty capture sends nothing. The sink is process-wide, so this is its only
    /// test and it installs it first.
    #[test]
    fn a_captured_cookie_becomes_a_sign_in_request() {
        let seen: Arc<Mutex<Vec<Req>>> = Default::default();
        install({
            let seen = seen.clone();
            Arc::new(move |req| seen.lock().unwrap().push(req))
        });

        on_cookie(String::new());
        on_cookie("  SAPISID=abc; SID=xyz  ".to_owned());
        on_sign_out();

        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2, "the empty capture must send nothing");
        match &seen[0] {
            Req::SetCookie(cookie) => assert_eq!(cookie, "SAPISID=abc; SID=xyz"),
            _ => panic!("the first request was not a sign-in"),
        }
        assert!(matches!(seen[1], Req::Logout), "the second request must be a sign-out");
    }
}
