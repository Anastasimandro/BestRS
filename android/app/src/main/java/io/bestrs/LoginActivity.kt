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

/**
 * Task 23: the sign-in window.
 *
 * A WebView with a desktop user agent (the web sign-in treats a mobile UA differently),
 * pointed at YouTube Music through Google's sign-in. When a signed-in page lands, the
 * youtube.com cookie header is read off the WebView's jar and handed to Rust
 * (`LoginBridge.nativeCookie`), which validates it and saves the session through the same
 * path the desktop uses. A manual fallback — the `Cookie` header pasted by hand — covers a
 * phone with no usable WebView (D10).
 *
 * This is Android's replacement for the desktop's `login.rs` child-process WebView (the
 * module matrix's REPLACE verdict): Rust still owns the session, Kotlin only owns the
 * browser. The WebView's jar is cleared on sign-out by [SessionStore], not here (D10's
 * trap: the jar outlives the app's session).
 */
class LoginActivity : Activity() {
    private var webView: WebView? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val view = WebView(this).apply {
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            // The same desktop UA the app's own web requests use (`webmusic::UA`).
            settings.userAgentString = DESKTOP_UA
            webViewClient = object : WebViewClient() {
                override fun onPageFinished(view: WebView, url: String) {
                    super.onPageFinished(view, url)
                    if (url.contains("music.youtube.com")) capture()
                }
            }
            webChromeClient = WebChromeClient()
        }
        webView = view

        val root = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        root.addView(view, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
        root.addView(
            Button(this).apply {
                text = getString(R.string.login_paste_cookie)
                setOnClickListener { promptForCookie() }
            },
        )
        setContentView(root)

        view.loadUrl("https://accounts.google.com/ServiceLogin?service=youtube&continue=https://music.youtube.com/")
    }

    /** Reads the signed-in cookies off the WebView's jar and hands them to Rust. */
    private fun capture() {
        val cookie = CookieManager.getInstance().getCookie("https://music.youtube.com") ?: return
        if (!looksSignedIn(cookie)) return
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
                LoginBridge.nativeCookie(input.text?.toString())
                finish()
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
        private const val DESKTOP_UA =
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36"
    }
}
