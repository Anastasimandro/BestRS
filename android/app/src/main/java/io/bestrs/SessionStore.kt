package io.bestrs

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.webkit.CookieManager
import android.webkit.WebStorage

/**
 * Task 23: the sign-in WebView's own cookie jar.
 *
 * Why it exists: the WebView's jar is separate from the app's session. Signing out forgets
 * the app's copy but leaves the browser's, and the next sign-in loads accounts.google.com,
 * is recognised at once and redirects straight through to the previous account — a sign-in
 * screen that cannot be used to sign in as anyone else (D10's documented trap).
 *
 * The whole jar is removed, not Google's cookies by name. Expiring them name by name does
 * not work for the cookies that matter: the modern auth cookies are `__Secure-`-prefixed
 * (Chromium rejects an expiry that lacks `Secure`) and some are partitioned, which a plain
 * `Set-Cookie` cannot address. On `garnet` (2026-12-07) a name-by-name clear left the
 * previous account signed in and the next Sign in reopened its page. This app has exactly
 * one WebView — the Google sign-in — so there is no other site's login to preserve.
 */
object SessionStore {
    private const val TAG = "bestrs"

    /**
     * Clears the browser's jar. Best effort: a phone with no WebView provider is a reason
     * for the next sign-in to be less convenient, not for signing out to crash.
     * `@JvmStatic` so Rust reaches it with one `call_static_method` (see `platform.rs`).
     *
     * Rust calls this from its backend thread, and `removeAllCookies` refuses a thread
     * without a Looper ("must be called on a thread with a running Looper", seen on
     * `garnet`). The sign-out clear is therefore posted to the main thread; until it runs,
     * the app's own session is already gone and the next [LoginActivity] still clears the
     * jar before loading Google.
     */
    @JvmStatic
    fun clearGoogleCookies(context: Context) {
        Handler(Looper.getMainLooper()).post {
            clearGoogleCookies(context, Runnable {})
        }
    }

    /**
     * Clears the browser's jar and runs [onDone] once it is empty. [LoginActivity] waits
     * for that callback before loading Google: loading while the removal is still queued
     * hands the page the old account's cookies — the race seen on `garnet`.
     */
    @JvmStatic
    fun clearGoogleCookies(
        @Suppress("UNUSED_PARAMETER") context: Context,
        onDone: Runnable,
    ) {
        val manager = runCatching { CookieManager.getInstance() }.getOrElse {
            Log.w(TAG, "login: no cookie manager to clear: ${it.message}")
            onDone.run()
            return
        }
        // Asynchronous, and the callback runs on this thread's looper (the UI thread).
        manager.removeAllCookies {
            runCatching {
                // The login flow also keeps state in localStorage; drop it with the cookies.
                WebStorage.getInstance().deleteAllData()
                manager.flush()
            }
            Log.d(TAG, "login: cleared the browser cookie jar")
            onDone.run()
        }
    }
}
