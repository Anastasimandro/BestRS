package io.bestrs

import android.Manifest
import android.app.NativeActivity
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import java.lang.ref.WeakReference

/**
 * Hosts the Rust entry point. The manifest's `android.app.lib_name` names
 * `libbestrs_android.so`; NativeActivity loads it and calls `android_main`.
 *
 * Task 21 / D5: the panel rate is requested from Rust (`src/android/frame_rate.rs`,
 * `ANativeWindow_setFrameRate`). The Android docs also point at `View.setRequestedFrameRate`
 * for the frame-rate *category*, but a NativeActivity has no `SurfaceView` in its decor
 * (the surface is the window's, created natively), so the View vote never reached the
 * presented layer — measured on `garnet` (2026-12-09): the layer stayed
 * `FrameRateCategory::Default`. The rate that matters came from fixing the artwork cache
 * (see `cached_artwork` in the cdylib); the Kotlin category vote was dropped as inert.
 *
 * Task 22: the Activity's own lifecycle is forwarded to the media bridge (the contract's
 * `nativeResume` / `nativeSuspend`), and it is the context that asks for the notification
 * permission the first time playback starts on Android 13+.
 */
class MainActivity : NativeActivity() {
    companion object {
        private const val REQUEST_NOTIFICATIONS = 22

        private var current = WeakReference<MainActivity>(null)

        /**
         * Called from the service (posted to the main thread) when playback first starts.
         * A denied permission does not stop playback; it only hides the notification.
         */
        @JvmStatic
        fun requestNotificationPermission() {
            val activity = current.get() ?: return
            if (Build.VERSION.SDK_INT < 33) return
            if (activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) ==
                PackageManager.PERMISSION_GRANTED
            ) {
                return
            }
            activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQUEST_NOTIFICATIONS)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        current = WeakReference(this)
    }

    override fun onResume() {
        super.onResume()
        // The native library is loaded by NativeActivity before this; the call only
        // queues a state event for the frame timer, so it is safe even before that
        // timer exists.
        runCatching { MediaSessionController.nativeResume() }
    }

    override fun onPause() {
        // The service keeps playing; this only says the Activity is no longer visible.
        runCatching { MediaSessionController.nativeSuspend() }
        super.onPause()
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == REQUEST_NOTIFICATIONS) {
            val granted = grantResults.isNotEmpty() &&
                grantResults[0] == PackageManager.PERMISSION_GRANTED
            MediaSessionController.onNotificationPermissionResult(granted)
        }
    }

    override fun onDestroy() {
        if (current.get() === this) current = WeakReference<MainActivity>(null)
        super.onDestroy()
    }
}
