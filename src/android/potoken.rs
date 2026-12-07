//! PO tokens on Android (task 18b-ii): minting a BotGuard token through Kotlin's headless
//! WebView, for the signed-in WEB_REMIX player without Premium.
//!
//! Why a WebView and not Rust: BotGuard is a JavaScript VM that refuses to produce a token
//! in an environment its checks reject (BgUtils' own note: *"it does not bypass BotGuard;
//! you still need a runtime environment that meets its checks"*). A browser meets them; a
//! bare JS engine does not. The headless WebView lives in Kotlin (`PoToken.kt`), loads a
//! local page, makes the two BotGuard HTTP calls itself and hands back one base64 token.
//! The backend stays the source of truth; this module is only the transport to that page,
//! exactly as `login.rs` is the transport to the sign-in WebView (02 §2, §9).
//!
//! This is the one Rust→Kotlin call: `mint` must run while the resolver is building a
//! player request, on the backend thread. `LoaderContext::FromObject` resolves the app
//! class through the Application's own class loader, so `FindClass` is not needed and the
//! call works off the UI thread (`platform::with_app`'s note says why that matters).
//!
//! Compiled only for Android (`src/android/mod.rs`); the desktop never sees it.

use jni::refs::LoaderContext;
use jni::JValue;

use crate::android::platform;

/// A PO token bound to `identifier`, or `None` when BotGuard could not run (no WebView
/// provider, no network, or a challenge Google refused). `None` is not fatal: the caller
/// then sends no token, exactly as before this task (the resolver still plays what it can).
///
/// `identifier` is a video id for a content-bound token (the one a player request needs),
/// or the visitor data for a session-bound one (a stream URL's `pot`). The token proves
/// origin; it carries no account secret and is not persisted.
///
/// Blocks the calling thread until Kotlin returns (BotGuard init can take seconds; a token
/// afterwards is fast). Never called per frame; once per resolved track (02 §4).
pub fn mint(identifier: &str) -> Option<String> {
    let identifier = identifier.to_owned();
    let result = platform::with_app(|env, app| {
        // The context object's own class loader is the boot loader: its class is a
        // framework one (`android.app.Application`). The app classes live under the
        // Context's class loader, which is what `Context.getClassLoader()` returns; ask
        // for that explicitly instead of deriving it from the object (which was the first,
        // wrong attempt: "failed to resolve Java class 'io/bestrs/PoToken'" on `garnet`).
        let loader = env
            .call_method(app, jni::jni_str!("getClassLoader"), jni::jni_sig!("()Ljava/lang/ClassLoader;"), &[])?
            .l()?;
        let loader = env.cast_local::<jni::objects::JClassLoader>(loader)?;
        let class = LoaderContext::Loader(&loader).load_class(env, jni::jni_str!("io.bestrs.PoToken"), true)?;
        let id = env.new_string(&identifier)?;
        let value = env
            .call_static_method(
                &class,
                jni::jni_str!("mint"),
                jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;"),
                &[JValue::from(app), JValue::from(&id)],
            )?
            .l()?;
        if value.as_raw().is_null() {
            return Ok(None);
        }
        let token = env.as_cast::<jni::objects::JString>(&value)?;
        Ok(Some(token.mutf8_chars(env)?.to_string()))
    });
    match result {
        Ok(Some(token)) => {
            // Length only: the token is not the account, but there is no reason to log it.
            log::info!("potoken: minted a {} char token for {identifier}", token.len());
            Some(token)
        }
        Ok(None) => {
            log::warn!("potoken: no token for {identifier} (BotGuard unavailable or refused)");
            None
        }
        Err(e) => {
            log::warn!("potoken: minting over JNI failed for {identifier}: {e:#}");
            None
        }
    }
}