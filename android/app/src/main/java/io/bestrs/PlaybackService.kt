package io.bestrs

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.support.v4.media.session.MediaSessionCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import android.util.Log

/**
 * Task 22: the foreground service that owns the `MediaSession` and its `MediaStyle`
 * notification (D11).
 *
 * Rust owns the queue and the engine; this service owns what Android needs to show them
 * on the lock screen and route headset, Bluetooth and notification controls. It is a
 * plain started service from launch, and goes foreground only when playback actually
 * begins (10 §3), so a restored queue never puts a notification on screen at startup.
 *
 * The notification and the lock screen report position by interpolating from the last
 * `onPlaybackState`, never by polling Rust (02 §4). Every control calls the matching
 * `native*` state event, which the UI thread runs on the next frame.
 *
 * The `PARTIAL_WAKE_LOCK` that task 06 held from Rust lives here now: it is taken while
 * playing and released after a short grace, so a gapless handoff does not flicker it.
 * Nothing here uses Google Play Services; framework `MediaSession` is not GMS (10 §7).
 */
class PlaybackService : Service() {
    companion object {
        private const val TAG = "bestrs"
        private const val CHANNEL_ID = "playback"
        private const val NOTIFICATION_ID = 22
        private const val GRACE_MS = 3_000L

        private const val ACTION_PLAY = "io.bestrs.action.PLAY"
        private const val ACTION_PAUSE = "io.bestrs.action.PAUSE"
        private const val ACTION_NEXT = "io.bestrs.action.NEXT"
        private const val ACTION_PREVIOUS = "io.bestrs.action.PREVIOUS"
        private const val ACTION_STOP = "io.bestrs.action.STOP"

        @Volatile
        private var instance: PlaybackService? = null

        /** Whether this process still has a service and its session. */
        internal fun isRunning(): Boolean = instance != null

        internal fun trackChanged(title: String, artist: String, album: String, artPath: String, durationMs: Long) {
            instance?.applyTrack(title, artist, album, artPath, durationMs)
        }

        internal fun playbackStateChanged(state: Int, positionMs: Long) {
            instance?.applyState(state, positionMs)
        }

        internal fun queueChanged(size: Int, index: Int) {
            instance?.applyQueue(size, index)
        }

        /** The notification permission was just granted; show what is already playing. */
        internal fun refresh() {
            instance?.applyState(
                if (instance?.playing == true) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED,
                instance?.positionMs ?: 0L,
            )
        }
    }

    private val main = Handler(Looper.getMainLooper())
    private lateinit var session: MediaSession
    private lateinit var audioManager: AudioManager
    private lateinit var notifications: NotificationManager
    private lateinit var power: PowerManager
    private lateinit var wakeLock: PowerManager.WakeLock

    private var focusRequest: AudioFocusRequest? = null
    private var focusHeld = false
    private var focusLossPending = false
    private var notificationPermissionAsked = false
    private var foreground = false
    /// Set when `nativeInit` said no Rust player exists in this process: a sticky restart
    /// of a dead app must not loop, so `onStartCommand` answers not-sticky.
    private var zombie = false

    private var playing = false
    private var positionMs = 0L
    private var currentTitle = ""
    private var currentArtist = ""
    private var currentAlbum = ""
    private var currentDurationMs = 0L
    private var queueSize = 0
    private var queueIndex = 0

    private var artPath = ""
    private var art: Bitmap? = null

    private val releaseWakeLock = Runnable {
        if (!playing && wakeLock.isHeld) {
            wakeLock.release()
            Log.i(TAG, "media: the wake lock is released (paused)")
        }
    }

    private val focusListener = AudioManager.OnAudioFocusChangeListener { change ->
        when (change) {
            AudioManager.AUDIOFOCUS_LOSS -> {
                focusLossPending = false
                abandonFocus()
                MediaSessionController.nativeAudioFocus(change)
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                // Rust pauses, but a gain must resume: it sets the same state back.
                focusLossPending = true
                MediaSessionController.nativeAudioFocus(change)
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> MediaSessionController.nativeAudioFocus(change)
            AudioManager.AUDIOFOCUS_GAIN -> {
                focusLossPending = false
                focusHeld = true
                MediaSessionController.nativeAudioFocus(change)
            }
        }
    }

    private val noisyReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
                Log.i(TAG, "media: headphones unplugged, pausing")
                MediaSessionController.nativePause()
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        instance = this
        audioManager = getSystemService(AudioManager::class.java)
        notifications = getSystemService(NotificationManager::class.java)
        power = getSystemService(PowerManager::class.java)
        wakeLock = power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "$packageName:playback").apply {
            setReferenceCounted(false)
        }
        createChannel()

        session = MediaSession(this, packageName).apply {
            setFlags(
                MediaSession.FLAG_HANDLES_MEDIA_BUTTONS or MediaSession.FLAG_HANDLES_TRANSPORT_CONTROLS,
            )
            setPlaybackToLocal(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build(),
            )
            setSessionActivity(openApp())
            setCallback(object : MediaSession.Callback() {
                override fun onPlay() = MediaSessionController.nativePlay()
                override fun onPause() = MediaSessionController.nativePause()
                override fun onStop() = MediaSessionController.nativePause()
                override fun onSkipToNext() = MediaSessionController.nativeNext()
                override fun onSkipToPrevious() = MediaSessionController.nativePrevious()
                override fun onSeekTo(pos: Long) = MediaSessionController.nativeSeek(pos)
            })
            isActive = true
        }

        // The receiver only listens to a system broadcast; not exported keeps other apps out.
        ContextCompat.registerReceiver(
            this,
            noisyReceiver,
            IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY),
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )

        // Rust marks the session ready here. The call needs no ndk-context (it only reads
        // the JNI string), so a service restarted alone does not crash; the answer says
        // whether `android_main` exists in this process. Without it there is no queue and
        // no engine to control, so a sticky restart of a dead process shuts itself down
        // instead of leaving an empty notification behind.
        val running = runCatching { MediaSessionController.nativeInit("{}") }.getOrDefault(false)
        if (!running) {
            Log.w(TAG, "media: no Rust player in this process; stopping the service")
            zombie = true
            stopSelf()
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_PLAY -> MediaSessionController.nativePlay()
            ACTION_PAUSE -> MediaSessionController.nativePause()
            ACTION_NEXT -> MediaSessionController.nativeNext()
            ACTION_PREVIOUS -> MediaSessionController.nativePrevious()
            ACTION_STOP -> {
                MediaSessionController.nativePause()
                stopSelf()
            }
        }
        return if (zombie) START_NOT_STICKY else START_STICKY
    }

    /** A started service, never bound; the MediaSession is the app's control channel. */
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onTaskRemoved(rootIntent: Intent?) {
        MediaSessionController.nativePause()
        stopSelf()
        super.onTaskRemoved(rootIntent)
    }

    override fun onDestroy() {
        instance = null
        main.removeCallbacks(releaseWakeLock)
        runCatching { unregisterReceiver(noisyReceiver) }
        abandonFocus()
        if (this::wakeLock.isInitialized && wakeLock.isHeld) wakeLock.release()
        if (this::session.isInitialized) {
            runCatching {
                session.isActive = false
                session.release()
            }
        }
        hideNotification()
        super.onDestroy()
    }

    // ------------------------------------------------------------- Rust -> Kotlin

    private fun applyTrack(title: String, artist: String, album: String, path: String, durationMs: Long) {
        if (title.isEmpty()) {
            currentTitle = ""
            currentArtist = ""
            currentAlbum = ""
            currentDurationMs = 0
            artPath = ""
            art = null
            session.setMetadata(null)
            hideNotification()
            return
        }
        currentTitle = title
        currentArtist = artist
        currentAlbum = album
        currentDurationMs = durationMs
        if (path != artPath) {
            artPath = path
            art = loadArt(path)
        }
        val metadata = MediaMetadata.Builder()
            .putString(MediaMetadata.METADATA_KEY_TITLE, title)
            .putString(MediaMetadata.METADATA_KEY_ARTIST, artist)
            .putString(MediaMetadata.METADATA_KEY_ALBUM, album)
            .putLong(MediaMetadata.METADATA_KEY_DURATION, durationMs)
        art?.let {
            metadata.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, it)
            metadata.putBitmap(MediaMetadata.METADATA_KEY_ART, it)
        }
        session.setMetadata(metadata.build())
        if (playing || foreground) showNotification()
    }

    private fun applyState(state: Int, positionMs: Long) {
        this.positionMs = positionMs
        playing = state == PlaybackState.STATE_PLAYING

        if (playing) {
            main.removeCallbacks(releaseWakeLock)
            if (!wakeLock.isHeld) {
                wakeLock.acquire()
                Log.i(TAG, "media: the wake lock is held (playing)")
            }
            requestFocus()
            askNotificationPermission()
        } else {
            main.removeCallbacks(releaseWakeLock)
            main.postDelayed(releaseWakeLock, GRACE_MS)
            // A pause the user asked for gives the focus back; a transient loss keeps it,
            // so the gain that follows can resume this player (02 §7).
            if (!focusLossPending) abandonFocus()
        }

        session.setPlaybackState(
            PlaybackState.Builder()
                .setActions(
                    PlaybackState.ACTION_PLAY or
                        PlaybackState.ACTION_PAUSE or
                        PlaybackState.ACTION_PLAY_PAUSE or
                        PlaybackState.ACTION_SKIP_TO_NEXT or
                        PlaybackState.ACTION_SKIP_TO_PREVIOUS or
                        PlaybackState.ACTION_SEEK_TO,
                )
                .setState(state, positionMs, if (playing) 1f else 0f)
                .build(),
        )

        if (currentTitle.isNotEmpty()) {
            showNotification()
        } else if (state == PlaybackState.STATE_STOPPED) {
            hideNotification()
        }
    }

    private fun applyQueue(size: Int, index: Int) {
        queueSize = size
        queueIndex = index
        // Rare (queue change), never per frame: useful in `adb logcat -s bestrs` while a
        // Bluetooth remote walks the queue.
        Log.d(TAG, "media: queue $queueSize songs, at ${queueIndex + 1}")
    }

    // ------------------------------------------------------------- focus and lock

    private fun requestFocus() {
        if (focusHeld) return
        val request = focusRequest ?: AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build(),
            )
            .setOnAudioFocusChangeListener(focusListener, main)
            .setWillPauseWhenDucked(false)
            .build()
            .also { focusRequest = it }
        val granted = audioManager.requestAudioFocus(request) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
        focusHeld = granted
        if (!granted) {
            Log.i(TAG, "media: another app holds the audio focus; pausing")
            MediaSessionController.nativePause()
        }
    }

    private fun abandonFocus() {
        val request = focusRequest ?: return
        if (focusHeld) {
            audioManager.abandonAudioFocusRequest(request)
            focusHeld = false
        }
    }

    private fun askNotificationPermission() {
        if (notificationPermissionAsked || Build.VERSION.SDK_INT < 33) return
        if (checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) {
            notificationPermissionAsked = true
            return
        }
        notificationPermissionAsked = true
        MediaSessionController.requestNotificationPermission()
    }

    // ------------------------------------------------------------------ notification

    private fun createChannel() {
        val channel = NotificationChannel(
            CHANNEL_ID,
            getString(R.string.playback_channel_name),
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            description = getString(R.string.playback_channel_description)
            setShowBadge(false)
            setSound(null, null)
            enableVibration(false)
            lockscreenVisibility = Notification.VISIBILITY_PUBLIC
        }
        notifications.createNotificationChannel(channel)
    }

    private fun showNotification() {
        if (currentTitle.isEmpty()) return
        val notification = buildNotification()
        if (!foreground) {
            try {
                ServiceCompat.startForeground(
                    this,
                    NOTIFICATION_ID,
                    notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK,
                )
                foreground = true
            } catch (e: Exception) {
                // Android 14 can refuse a background start; playback still works, it just
                // loses the foreground protection until the next state event from the app.
                Log.w(TAG, "media: could not go foreground: $e")
                return
            }
        } else {
            notifications.notify(NOTIFICATION_ID, notification)
        }
    }

    private fun hideNotification() {
        if (!this::notifications.isInitialized) return
        if (foreground) {
            ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
            foreground = false
        }
        notifications.cancel(NOTIFICATION_ID)
    }

    private fun buildNotification(): Notification {
        val playPause = if (playing) {
            NotificationCompat.Action(android.R.drawable.ic_media_pause, getString(R.string.playback_pause), serviceIntent(ACTION_PAUSE, 3))
        } else {
            NotificationCompat.Action(android.R.drawable.ic_media_play, getString(R.string.playback_play), serviceIntent(ACTION_PLAY, 2))
        }
        val builder = NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_launcher_foreground)
            .setContentTitle(currentTitle)
            .setContentText(currentArtist)
            .setSubText(currentAlbum.takeIf { it.isNotBlank() })
            .apply { art?.let { setLargeIcon(it) } }
            .setContentIntent(openApp())
            .setDeleteIntent(serviceIntent(ACTION_STOP, 5))
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setCategory(NotificationCompat.CATEGORY_TRANSPORT)
            .setShowWhen(false)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setOngoing(playing)
            .addAction(
                NotificationCompat.Action(
                    android.R.drawable.ic_media_previous,
                    getString(R.string.playback_previous),
                    serviceIntent(ACTION_PREVIOUS, 1),
                ),
            )
            .addAction(playPause)
            .addAction(
                NotificationCompat.Action(
                    android.R.drawable.ic_media_next,
                    getString(R.string.playback_next),
                    serviceIntent(ACTION_NEXT, 4),
                ),
            )
            .setStyle(
                androidx.media.app.NotificationCompat.MediaStyle()
                    .setMediaSession(MediaSessionCompat.Token.fromToken(session.sessionToken))
                    .setShowActionsInCompactView(0, 1, 2),
            )
        return builder.build()
    }

    private fun serviceIntent(action: String, requestCode: Int): PendingIntent {
        val intent = Intent(this, PlaybackService::class.java).setAction(action)
        return PendingIntent.getService(
            this,
            requestCode,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    private fun openApp(): PendingIntent {
        val intent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        return PendingIntent.getActivity(
            this,
            0,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    /** The 512 px cover the image pipeline already downloaded, or null while it is on its way. */
    private fun loadArt(path: String): Bitmap? {
        if (path.isEmpty()) return null
        return runCatching {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeFile(path, bounds)
            var sample = 1
            while (bounds.outWidth / (sample * 2) >= 512 && bounds.outHeight / (sample * 2) >= 512) {
                sample *= 2
            }
            BitmapFactory.decodeFile(path, BitmapFactory.Options().apply { inSampleSize = sample })
        }.getOrNull()
    }
}
