package io.bestrs

/**
 * Task 23: the bridge from the sign-in WebView to Rust.
 *
 * Kotlin captures the youtube.com cookie header off the WebView's jar and hands it over;
 * Rust turns it into the same `Req::SetCookie` the desktop sign-in window uses, which
 * validates it and reads the account identity itself (`ytmapi::session_from_cookie`).
 * Kotlin does not parse `ytcfg`: the page config can drift, the shell's own answer cannot
 * (see `src/android/login.rs`). Adapted from BitChord's `auth/WebSession.kt` (GPL-3.0).
 *
 * The library is the app's own (`libbestrs_android.so`, the one the NativeActivity loads).
 * Loading it again is harmless and covers the case where the sign-in window is the first
 * thing the process opens.
 *
 * `external fun` here is a native instance method of the object (no `@JvmStatic`): Kotlin
 * generates it on `io.bestrs.LoginBridge`, so the Rust symbol is
 * `Java_io_bestrs_LoginBridge_nativeCookie` and its receiver is a `jobject`.
 */
object LoginBridge {
    init {
        runCatching { System.loadLibrary("bestrs_android") }
    }

    /** The captured youtube.com cookie header; blank or null is ignored by Rust. */
    external fun nativeCookie(cookie: String?)
}
