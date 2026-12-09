package io.bestrs

import android.app.NativeActivity
import android.os.Build
import android.view.View

/**
 * Hosts the Rust entry point. The manifest's `android.app.lib_name` names
 * `libbestrs_android.so`; NativeActivity loads it and calls `android_main`.
 *
 * Task 21 / D5: while the app is on screen it asks for the panel's **frame-rate category**
 * `HIGH`, so the compositor runs the window at 120 Hz on the reference panel instead of the
 * 60 Hz it falls back to for a `DEFAULT` category. The rate itself is requested from Rust
 * (`ANativeWindow_setFrameRate`, `src/android/frame_rate.rs`), but the NDK has no category
 * argument — the category only exists on the View API (API 35+), so this is the one piece
 * of D5 that has to be Kotlin (plan 02 §13, D5's "from Kotlin, in the Activity"). The vote
 * is dropped when the app leaves the screen (`onPause`), so a backgrounded app does not pin
 * the panel (07 §4.3: "120 when it shows").
 */
class MainActivity : NativeActivity() {
    override fun onResume() {
        super.onResume()
        // API 35 (VANILLA_ICE_CREAM) added `View.setRequestedFrameRate` and the category
        // constants; the compile/target SDK is 36, so they are present.
        if (Build.VERSION.SDK_INT >= 35) {
            window.decorView.setRequestedFrameRate(View.REQUESTED_FRAME_RATE_CATEGORY_HIGH)
        }
    }

    override fun onPause() {
        if (Build.VERSION.SDK_INT >= 35) {
            window.decorView.setRequestedFrameRate(View.REQUESTED_FRAME_RATE_CATEGORY_DEFAULT)
        }
        super.onPause()
    }
}