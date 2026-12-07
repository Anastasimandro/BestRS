package io.bestrs

import android.app.Activity
import android.app.AlertDialog
import android.os.Bundle
import android.text.InputType
import android.util.Log
import android.view.Gravity
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.WebChromeClient
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.Toast

/**
 * Task 23: the sign-in window.
 *
 * A WebView pointed at YouTube Music through Google's sign-in, with the WebView markers
 * stripped from its user agent. Nothing is captured automatically: the user signs in,
 * picks the channel/profile they want on the page, and taps "Use this profile". The
 * youtube.com cookie header is then read off the WebView's jar and handed to Rust
 * (`LoginBridge.nativeCookie`), which validates it and saves the session through the same
 * path the desktop uses. A manual fallback — the `Cookie` header pasted by hand — covers a
 * phone with no usable WebView (D10).
 *
 * Waiting for that tap is deliberate (BitChord's note): capturing when the page first lands
 * on music.youtube.com races a multi-channel account's choice and can save the wrong
 * identity. The page can take its time; the window closes only when the user says so.
 *
 * The user agent is not cosmetic: with its default `; wv`/`Version/4.0` markers, or with a
 * made-up desktop string, Google answers "el navegador o la aplicación no es seguro" after
 * the password. BitChord's `TvSignIn.kt` documents the same wall and the way through:
 * keep the device's real Chrome mobile UA and strip only the two WebView tokens.
 *
 * This is Android's replacement for the desktop's `login.rs` child-process WebView (the
 * module matrix's REPLACE verdict): Rust still owns the session, Kotlin only owns the
 * browser. The WebView's jar is cleared on sign-out and again, awaited, before Google is
 * loaded, by [SessionStore] (D10's trap: the jar outlives the app's session).
 */
class LoginActivity : Activity() {
    private var webView: WebView? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val view = WebView(this).apply {
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            // Google recognises a WebView by the `; wv` and `Version/4.0` tokens and
            // refuses the password step as "not secure". Strip those two and keep the
            // device's real Chrome version, which is what Google's page accepts.
            settings.userAgentString = browserUserAgent(settings.userAgentString)
            clearCache(true)
            clearHistory()
            clearFormData()
            // Plain client: navigation stays inside this WebView (Google's flow, the
            // account/channel menu) and nothing is captured until the user asks.
            webViewClient = WebViewClient()
            webChromeClient = WebChromeClient()
        }
        webView = view

        val root = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        root.addView(view, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
        root.addView(
            Button(this).apply {
                text = getString(R.string.login_use_profile)
                setOnClickListener { capture() }
            },
        )
        root.addView(
            Button(this).apply {
                text = getString(R.string.login_paste_cookie)
                setOnClickListener { promptForCookie() }
            },
        )
        setContentView(root)

        // D10: clear the jar and wait for it. Loading while the removal is still queued
        // handed the page the old account's cookies on garnet (2026-12-07), so the clear's
        // completion is what triggers the load.
        SessionStore.clearGoogleCookies(
            this,
            Runnable { if (!isFinishing && !isDestroyed) view.loadUrl(LOGIN_URL) },
        )
    }

    /**
     * The user's confirmation: reads the signed-in cookies off the WebView's jar and hands
     * them to Rust. Called only from "Use this profile", never on page load — a page that
     * lands on music.youtube.com can still be mid-channel-choice.
     */
    private fun capture() {
        val cookie = CookieManager.getInstance().getCookie("https://music.youtube.com")
        if (cookie == null || !looksSignedIn(cookie)) {
            Toast.makeText(this, R.string.login_not_signed_in, Toast.LENGTH_SHORT).show()
            return
        }
        // The activity is about to finish; flushed here so the jar is on disk for the
        // next sign-in rather than written after the window is gone (BitChord's note).
        CookieManager.getInstance().flush()
        Log.i("bestrs", "login: the sign-in window has a session")
        LoginBridge.nativeCookie(cookie)
        finish()
    }

    /** The cookie Google sets on a signed-in page; a signed-out page carries no SAPISID. */
    private fun looksSignedIn(cookie: String): Boolean =
        cookie.contains("SAPISID") && (cookie.contains("SID=") || cookie.contains("__Secure-3PSID"))

    /** D10's manual fallback: paste the `Cookie` header by hand. */
    private fun promptForCookie() {
        val input = EditText(this).apply {
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            hint = getString(R.string.login_cookie_hint)
            minLines = 4
            gravity = Gravity.TOP
        }
        AlertDialog.Builder(this)
            .setTitle(getString(R.string.login_paste_cookie))
            .setView(input)
            .setPositiveButton(android.R.string.ok) { _, _ ->
                // Blank means "never mind": call nothing rather than hand Rust a null
                // string, which its JNI entry point would reject as an exception.
                val cookie = input.text?.toString()?.trim()
                if (!cookie.isNullOrEmpty()) {
                    LoginBridge.nativeCookie(cookie)
                    finish()
                }
            }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }

    override fun onDestroy() {
        // Detach and drop the WebView so its renderer is released with the window.
        webView?.let { view ->
            (view.parent as? ViewGroup)?.removeView(view)
            view.destroy()
        }
        webView = null
        super.onDestroy()
    }

    companion object {
        private const val LOGIN_URL =
            "https://accounts.google.com/ServiceLogin" +
                "?ltmpl=music&service=youtube&prompt=select_account" +
                "&continue=https%3A%2F%2Fmusic.youtube.com%2F"

        /**
         * The platform's Chrome mobile UA without the tokens that mark it as a WebView.
         * Google refuses the login when it sees `; wv`/`Version/4.0` (or a desktop string
         * that does not match the device); with them gone the page treats this as Chrome.
         * Editing the platform string, rather than substituting a constant, keeps the real
         * device and Chrome version in it.
         */
        private fun browserUserAgent(platform: String?): String {
            val cleaned = platform
                ?.replace("; wv", "")
                ?.replace(Regex("Version/[0-9.]+"), "")
                ?.replace("  ", " ")
                ?.trim()
            return cleaned?.takeIf { it.contains("Chrome/") } ?: FALLBACK_UA
        }

        private const val FALLBACK_UA =
            "Mozilla/5.0 (Linux; Android 14; K) AppleWebKit/537.36 (KHTML, like Gecko) " +
                "Chrome/140.0.0.0 Mobile Safari/537.36"
    }
}
