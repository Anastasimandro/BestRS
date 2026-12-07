package io.bestrs

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Base64
import android.util.Log
import android.webkit.JavascriptInterface
import android.webkit.WebView
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * Task 18b-ii: PO tokens for the signed-in web player, without Premium.
 *
 * Why this exists: the signed-in WEB_REMIX `/player` URL is cut at ~1 MiB unless the
 * request carries a BotGuard PO token. The token is minted by running Google's own
 * JavaScript VM, and BgUtils' own note is explicit: it *"does not bypass BotGuard; you
 * still need a runtime environment that meets its checks"*. A bare JS engine does not
 * meet those checks; a browser does. This is the same conclusion BitChord/Metrolist
 * reached, and the same tool they use — a headless WebView — not because their UI is slow
 * but because it is the only runtime BotGuard accepts.
 *
 * Not BitChord's cost model: the WebView here is created only while a token is needed,
 * loads a LOCAL page (`res/raw/potoken_page.html`) with `blockNetworkLoads = true`, and is
 * destroyed on sign-out/expiry. The two BotGuard HTTP calls are made by this file over
 * `HttpURLConnection` (no new dependency); the WebView only runs the JS.
 *
 * Adapted, not copied (BitChord `PoTokenWebView.kt`, GPL-3.0): no kotlinx-coroutines, no
 * OkHttp, no okio. The flow is the same; the orchestration uses a Handler and latches so
 * the shared Rust backend can simply call [PoToken.mint] and block on it.
 *
 * Threading: Rust calls [PoToken.mint] from its backend thread. The WebView is created
 * and driven on the main looper; the @JavascriptInterface callbacks arrive on the
 * WebView's JavaBridge thread, and the caller blocks on a latch until the token is ready.
 * One token at a time ([PoToken.mint] is synchronized); the minter is reused, so only the
 * first token pays the BotGuard initialisation.
 */
object PoToken {
    private const val TAG = "bestrs"

    // The WAA/BotGuard public API key and request key, as BgUtils and BitChord use them.
    private const val GOOGLE_API_KEY = "AIzaSyDyT5W0Jh49F30Pqqtyfdf7pDLFKLJoAnw"
    private const val REQUEST_KEY = "O43z0dpjhgX20SCx4KAo"
    private const val CREATE_URL = "https://www.youtube.com/api/jnn/v1/Create"
    private const val GENERATE_IT_URL = "https://www.youtube.com/api/jnn/v1/GenerateIT"

    // Desktop Chrome UA: BotGuard expects a real browser's string, not the WebView's.
    internal const val USER_AGENT =
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36"

    @Volatile
    private var minter: PoTokenMinter? = null

    /**
     * A PO token bound to [identifier] (a video id for a content-bound token, or the
     * visitor data for a session-bound one), or null when BotGuard could not run (no
     * WebView provider, no network, or a challenge Google refused). Null is not fatal:
     * the caller simply sends no token, exactly as before this task.
     *
     * Called from Rust's backend thread; blocks until the token is minted.
     */
    @JvmStatic
    fun mint(context: Context, identifier: String): String? {
        synchronized(this) {
            return try {
                var current = minter
                if (current == null || current.isExpired() || current.isDead()) {
                    runCatching { current?.close() }
                    current = PoTokenMinter(context.applicationContext)
                    minter = current
                }
                current.mint(identifier)
            } catch (t: Throwable) {
                Log.w(TAG, "potoken: minting failed: ${t.message}")
                runCatching { minter?.close() }
                minter = null
                null
            }
        }
    }

    /** Drops the minter (sign-out): the next token starts from a fresh BotGuard run. */
    @JvmStatic
    fun reset() {
        synchronized(this) {
            runCatching { minter?.close() }
            minter = null
        }
    }
}

/**
 * One loaded BotGuard page. Created on demand by [PoToken], reused while its integrity
 * token is valid, torn down when it expires or dies. All WebView calls are on the main
 * looper; the caller blocks on [initLatch]/`tokenLatch`.
 */
class PoTokenMinter(context: Context) {
    private val app = context.applicationContext
    private val main = Handler(Looper.getMainLooper())

    private val initLatch = CountDownLatch(1)
    @Volatile private var initError: String? = null
    @Volatile private var ready = false
    @Volatile private var dead = false
    @Volatile private var expiryMs = Long.MAX_VALUE
    @Volatile private var webView: WebView? = null

    private val mintLock = Any()
    private var tokenLatch = CountDownLatch(1)
    @Volatile private var token: String? = null

    init {
        main.post {
            try {
                val view = WebView(app)
                view.settings.javaScriptEnabled = true
                // The page needs no network of its own: Kotlin makes the two BotGuard calls.
                view.settings.blockNetworkLoads = true
                view.settings.userAgentString = PoToken.USER_AGENT
                view.addJavascriptInterface(this, "PoTokenBridge")
                webView = view
                val html = app.resources.openRawResource(R.raw.potoken_page)
                    .bufferedReader(Charsets.UTF_8).use { it.readText() }
                view.loadDataWithBaseURL("https://www.youtube.com", html, "text/html", "utf-8", null)
            } catch (t: Throwable) {
                fail("webview: ${t.message}")
            }
        }
        if (!initLatch.await(INIT_TIMEOUT_MS, TimeUnit.MILLISECONDS)) {
            dead = true
            close()
            throw IllegalStateException("BotGuard init timed out")
        }
        initError?.let {
            dead = true
            close()
            throw IllegalStateException(it)
        }
        ready = true
    }

    fun isDead(): Boolean = dead
    fun isExpired(): Boolean = System.currentTimeMillis() >= expiryMs

    /** Mints one token bound to [identifier]. Blocks the calling (Rust) thread. */
    @Synchronized
    fun mint(identifier: String): String? {
        if (dead || !ready) return null
        tokenLatch = CountDownLatch(1)
        token = null
        eval(
            "(function(){ try { var u8 = ${stringToU8(identifier)}; " +
                "obtainPoToken(u8).then(function(t){ PoTokenBridge.onObtainPoTokenResult(t.join(',')); }, " +
                "function(e){ PoTokenBridge.onObtainPoTokenError('' + ((e && e.message) ? e.message : e)); }); " +
                "} catch(e){ PoTokenBridge.onObtainPoTokenError('' + ((e && e.message) ? e.message : e)); } })()",
        )
        if (!tokenLatch.await(MINT_TIMEOUT_MS, TimeUnit.MILLISECONDS)) {
            dead = true
            return null
        }
        return token
    }

    fun close() {
        val view = webView
        webView = null
        if (view != null) {
            main.post {
                runCatching {
                    view.removeJavascriptInterface("PoTokenBridge")
                    view.loadUrl("about:blank")
                    view.destroy()
                }
            }
        }
    }

    // --- Javascript bridge -------------------------------------------------------------

    /** The local page loaded: fetch the challenge and inject it, which runs the VM. */
    @JavascriptInterface
    fun downloadAndRunBotguard() {
        try {
            val challenge = parseChallengeData(post(CREATE_URL, JSONArray().put(REQUEST_KEY).toString()))
            eval(
                "try { var data = $challenge; runBotGuard(data).then(function(result){ " +
                    "webPoSignalOutput = result.webPoSignalOutput; " +
                    "PoTokenBridge.onRunBotguardResult(result.botguardResponse); }, " +
                    "function(e){ PoTokenBridge.onJsInitializationError('' + ((e && e.message) ? e.message : e)); }); " +
                    "} catch(e){ PoTokenBridge.onJsInitializationError('' + ((e && e.message) ? e.message : e)); }",
            )
        } catch (t: Throwable) {
            fail("create: ${t.message}")
        }
    }

    /** The BotGuard response is in: ask for the integrity token, then create the minter. */
    @JavascriptInterface
    fun onRunBotguardResult(botguardResponse: String) {
        try {
            val body = JSONArray().put(REQUEST_KEY).put(botguardResponse).toString()
            val (integrityTokenU8, ttlSeconds) = parseIntegrityToken(post(GENERATE_IT_URL, body))
            // Leave a 10-minute margin before the integrity token expires.
            expiryMs = System.currentTimeMillis() + ttlSeconds.coerceAtLeast(0) * 1000L - 600_000L
            eval(
                "try { createPoTokenMinter(webPoSignalOutput, $integrityTokenU8).then(function(){ " +
                    "PoTokenBridge.onMinterCreated(); }, " +
                    "function(e){ PoTokenBridge.onJsInitializationError('' + ((e && e.message) ? e.message : e)); }); " +
                    "} catch(e){ PoTokenBridge.onJsInitializationError('' + ((e && e.message) ? e.message : e)); }",
            )
        } catch (t: Throwable) {
            fail("generateIT: ${t.message}")
        }
    }

    @JavascriptInterface
    fun onMinterCreated() {
        if (!dead) initLatch.countDown()
    }

    @JavascriptInterface
    fun onJsInitializationError(error: String) {
        fail(error)
    }

    @JavascriptInterface
    fun onObtainPoTokenResult(poTokenCsv: String) {
        token = runCatching { u8CsvToBase64Url(poTokenCsv) }.getOrNull()
        if (token == null) dead = true
        tokenLatch.countDown()
    }

    @JavascriptInterface
    fun onObtainPoTokenError(error: String) {
        Log.w(TAG, "potoken: generation failed: $error")
        dead = true
        tokenLatch.countDown()
    }

    // --- Helpers -----------------------------------------------------------------------

    private fun eval(js: String) {
        main.post { webView?.evaluateJavascript(js, null) }
    }

    private fun fail(error: String) {
        if (initError == null) initError = error
        dead = true
        initLatch.countDown()
        tokenLatch.countDown()
    }

    private fun post(url: String, body: String): String {
        val connection = URL(url).openConnection() as HttpURLConnection
        try {
            connection.requestMethod = "POST"
            connection.connectTimeout = 8_000
            connection.readTimeout = 12_000
            connection.doOutput = true
            connection.setRequestProperty("User-Agent", PoToken.USER_AGENT)
            connection.setRequestProperty("Accept", "application/json")
            connection.setRequestProperty("Content-Type", "application/json+protobuf")
            connection.setRequestProperty("x-goog-api-key", GOOGLE_API_KEY)
            connection.setRequestProperty("x-user-agent", "grpc-web-javascript/0.1")
            connection.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
            val code = connection.responseCode
            val stream = if (code in 200..299) connection.inputStream else connection.errorStream
            val text = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() } ?: ""
            if (code !in 200..299) throw IllegalStateException("HTTP $code: ${text.take(160)}")
            return text
        } finally {
            connection.disconnect()
        }
    }

    companion object {
        private const val TAG = "bestrs"
        private const val GOOGLE_API_KEY = "AIzaSyDyT5W0Jh49F30Pqqtyfdf7pDLFKLJoAnw"
        private const val REQUEST_KEY = "O43z0dpjhgX20SCx4KAo"
        private const val CREATE_URL = "https://www.youtube.com/api/jnn/v1/Create"
        private const val GENERATE_IT_URL = "https://www.youtube.com/api/jnn/v1/GenerateIT"
        private const val INIT_TIMEOUT_MS = 45_000L
        private const val MINT_TIMEOUT_MS = 15_000L

        /**
         * The Create endpoint answers with the challenge, possibly scrambled. Item 1 as a
         * string is base64 whose bytes, each +97, are the JSON array of the challenge;
         * otherwise item 0 is that array directly. The result is the JSON object the page's
         * `runBotGuard` expects (interpreter, program, globalName). Same parse as BgUtils.
         */
        private fun parseChallengeData(raw: String): String {
            val outer = JSONArray(raw)
            val challenge = if (outer.length() > 1 && outer.opt(1) is String) {
                JSONArray(descramble(outer.getString(1)))
            } else {
                outer.getJSONArray(0)
            }
            val safeScript = firstString(challenge.optJSONArray(1))
            val trustedUrl = firstString(challenge.optJSONArray(2))
            return JSONObject()
                .put("messageId", challenge.optString(0, ""))
                .put(
                    "interpreterJavascript",
                    JSONObject()
                        .put("privateDoNotAccessOrElseSafeScriptWrappedValue", safeScript ?: JSONObject.NULL)
                        .put("privateDoNotAccessOrElseTrustedResourceUrlWrappedValue", trustedUrl ?: JSONObject.NULL),
                )
                .put("interpreterHash", challenge.optString(3, ""))
                .put("program", challenge.optString(4, ""))
                .put("globalName", challenge.optString(5, ""))
                .put("clientExperimentsStateBlob", challenge.optString(7, ""))
                .toString()
        }

        /** GenerateIT answers `[integrityToken, ttlSeconds, …]`; the token is a Uint8Array in JS. */
        private fun parseIntegrityToken(raw: String): Pair<String, Long> {
            val outer = JSONArray(raw)
            val token = newUint8Array(base64Decode(outer.getString(0)))
            return token to outer.optLong(1, 0L)
        }

        private fun firstString(array: JSONArray?): String? {
            if (array == null) return null
            for (i in 0 until array.length()) {
                val value = array.opt(i)
                if (value is String) return value
            }
            return null
        }

        /** The scrambled challenge: base64 (YouTube alphabet), then +97 to every byte. */
        private fun descramble(scrambled: String): String {
            val bytes = base64Decode(scrambled)
            val shifted = ByteArray(bytes.size) { (bytes[it] + 97).toByte() }
            return String(shifted, Charsets.UTF_8)
        }

        private fun base64Decode(value: String): ByteArray {
            val standard = value.replace('-', '+').replace('_', '/').replace('.', '=')
            return Base64.decode(standard, Base64.DEFAULT)
        }

        private fun newUint8Array(bytes: ByteArray): String =
            "new Uint8Array([" + bytes.joinToString(",") { (it.toInt() and 0xFF).toString() } + "])"

        private fun stringToU8(value: String): String = newUint8Array(value.toByteArray(Charsets.UTF_8))

        /** "97,98,99" (a JS Uint8Array's toString) to the base64-url PO token alphabet. */
        private fun u8CsvToBase64Url(csv: String): String {
            val parts = csv.split(',')
            val bytes = ByteArray(parts.size) { parts[it].trim().toInt().toByte() }
            return Base64.encodeToString(bytes, Base64.NO_WRAP).replace('+', '-').replace('/', '_')
        }
    }
}