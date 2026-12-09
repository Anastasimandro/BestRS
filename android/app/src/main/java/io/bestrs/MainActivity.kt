package io.bestrs

import android.app.NativeActivity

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
 */
class MainActivity : NativeActivity()