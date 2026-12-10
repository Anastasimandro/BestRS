package io.bestrs

import android.content.Context
import android.content.Intent
import android.media.session.PlaybackState
import android.os.Handler
import android.os.Looper
import android.util.Log

/**
 * Task 22: the two-way bridge between Rust and the playback service.
 *
 * Rust owns the queue, the engine and the truth about what is playing (D11). This object
 * is the only Kotlin surface it talks to:
 *
 * - Rust -> Kotlin: [onTrackChanged], [onPlaybackState], [onQueueChanged], [onError] and
 *   [onSessionExpired] are state events, posted to the main thread because the session
 *   and the notification are main-thread objects. They run on a change only, never per
 *   frame: Kotlin interpolates the position itself (02 §4).
 * - Kotlin -> Rust: the `native*` methods are the nine state events of the contract. Each
 *   only queues a command; the UI thread drains the queue at the start of the next frame,
 *   so the controller stays single-threaded and no JNI call touches the engine directly.
 *
 * The `external fun`s are native instance methods of the object (no `@JvmStatic`), exactly
 * like [LoginBridge], so the Rust symbols are
 * `Java_io_bestrs_MediaSessionController_nativePlay` and so on. The library is the app's
 * own; loading it again is harmless and covers a service that starts before the Activity.
 */
object MediaSessionController {
    private const val TAG = "bestrs"
    private val main = Handler(Looper.getMainLooper())

    /**
     * The Application context, kept so a service the system stopped while the app sat idle
     * can be started again when playback begins. Rust calls [startSession] once at launch.
     */
    @Volatile
    private var appContext: Context? = null

    init {
        runCatching { System.loadLibrary("bestrs_android") }
    }

    /** Starts [PlaybackService]; Rust calls this once, while the app is in the foreground. */
    @JvmStatic
    fun startSession(context: Context) {
        appContext = context.applicationContext
        ensureService()
    }

    /**
     * Android stops an idle background service a few minutes after the app goes away; it
     * is restarted here if a state event arrives while it is gone. The service's
     * `nativeInit` then makes the Rust publisher resend the whole snapshot.
     */
    private fun ensureService() {
        if (PlaybackService.isRunning()) return
        val context = appContext ?: return
        runCatching { context.startService(Intent(context, PlaybackService::class.java)) }
            .onFailure { Log.w(TAG, "media: couldn't start the playback service: $it") }
    }

    @JvmStatic
    fun onTrackChanged(title: String, artist: String, album: String, artPath: String, durationMs: Long) {
        main.post { PlaybackService.trackChanged(title, artist, album, artPath, durationMs) }
    }

    @JvmStatic
    fun onPlaybackState(state: Int, positionMs: Long) {
        main.post {
            // Only playback brings a stopped service back: a paused snapshot must not
            // resurrect the notification after the user swiped the app away.
            if (state == PlaybackState.STATE_PLAYING) ensureService()
            PlaybackService.playbackStateChanged(state, positionMs)
        }
    }

    @JvmStatic
    fun onQueueChanged(size: Int, index: Int) {
        main.post { PlaybackService.queueChanged(size, index) }
    }

    @JvmStatic
    fun onError(message: String) {
        Log.w(TAG, "media: $message")
    }

    @JvmStatic
    fun onSessionExpired() {
        Log.w(TAG, "media: the account session expired; Settings offers a new sign-in")
    }

    /** Android 13+ asks the user once, when playback first starts (10 §3). */
    @JvmStatic
    fun requestNotificationPermission() {
        main.post { MainActivity.requestNotificationPermission() }
    }

    /** The dialog answered; with permission granted the media notification can appear. */
    @JvmStatic
    fun onNotificationPermissionResult(granted: Boolean) {
        if (granted) main.post { PlaybackService.refresh() }
    }

    // ------------------------------------------------------- Kotlin -> Rust state events

    /** Returns whether `android_main` is running in this process (see `PlaybackService`). */
    external fun nativeInit(config: String): Boolean
    external fun nativePlay()
    external fun nativePause()
    external fun nativeNext()
    external fun nativePrevious()
    external fun nativeSeek(positionMs: Long)
    external fun nativeSetVolume(volume: Float)
    external fun nativeAudioFocus(change: Int)
    external fun nativeResume()
    external fun nativeSuspend()
}
