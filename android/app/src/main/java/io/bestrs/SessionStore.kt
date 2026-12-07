package io.bestrs

import android.content.Context
import android.util.Log
import android.webkit.CookieManager
import android.webkit.WebStorage

/**
 * Task 23: the sign-in WebView's own cookie jar.
 *
 * Adapted from BitChord's `auth/WebSession.kt` (GPL-3.0). Why it exists: the WebView's jar
 * is separate from the app's session. Signing out forgets the app's copy but leaves the
 * browser's, and the next sign-in loads accounts.google.com, is recognised at once and
 * redirects straight through to the previous account — a sign-in screen that cannot be
 * used to sign in as anyone else (D10's documented trap). So signing out also clears the
 * WebView's Google cookies.
 *
 * Google's cookies only, by name, rather than `removeAllCookies`: the same jar may hold
 * other logins, and there is no per-domain removal, so each Google cookie is overwritten
 * with an expired one.
 */
object SessionStore {
    private const val TAG = "bestrs"

    private val GOOGLE_ORIGINS = listOf(
        "https://music.youtube.com",
        "https://www.youtube.com",
        "https://youtube.com",
        "https://accounts.google.com",
        "https://www.google.com",
        "https://google.com",
    )

    /**
     * Clears Google's browser cookies. Best effort: a phone with no WebView provider is a
     * reason for the next sign-in to be less convenient, not for signing out to crash.
     * `@JvmStatic` so Rust reaches it with one `call_static_method` (see `platform.rs`).
     */
    @JvmStatic
    fun clearGoogleCookies(@Suppress("UNUSED_PARAMETER") context: Context) {
        val manager = runCatching { CookieManager.getInstance() }.getOrElse {
            Log.w(TAG, "login: no cookie manager to clear: ${it.message}")
            return
        }
        var cleared = 0
        GOOGLE_ORIGINS.forEach { origin ->
            val jar = manager.getCookie(origin) ?: return@forEach
            val host = origin.substringAfter("://")
            jar.split(';').forEach { entry ->
                val name = entry.substringBefore('=').trim()
                if (name.isEmpty()) return@forEach
                // Both the host-only and the domain-wide form: a cookie set on `.google.com`
                // is not removed by expiring it on the host.
                val expired = "$name=; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Max-Age=0"
                manager.setCookie(origin, "$expired; Path=/")
                manager.setCookie(origin, "$expired; Path=/; Domain=$host")
                manager.setCookie(origin, "$expired; Path=/; Domain=.$host")
                manager.setCookie(origin, "$expired; Path=/accounts")
                manager.setCookie(origin, "$expired; Path=/ServiceLogin")
                cleared++
            }
        }
        runCatching {
            // The login flow also keeps state in localStorage; drop it with the cookies.
            val storage = WebStorage.getInstance()
            GOOGLE_ORIGINS.forEach { storage.deleteOrigin(it) }
            manager.flush()
        }
        Log.d(TAG, "login: cleared $cleared browser cookies for Google")
    }
}
