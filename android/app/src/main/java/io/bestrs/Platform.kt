package io.bestrs

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.PowerManager
import android.provider.Settings
import android.util.Log

/**
 * The Android-version and vendor differences, in one place (plan 02 §13, 10 §5).
 *
 * This is the battery half of the "don't cut my music" entry: whether the phone has
 * exempted BestRS from battery optimisation, and the vendor-chain intent that opens the
 * screen where the user can grant it. The vendor components change between versions and
 * disappear, so each is tried and the next is used when it fails; the standard exclusion
 * request and the generic battery list are the fallbacks (10 §5).
 *
 * The Rust end is one JNI call from `src/android/platform.rs` (task 17). It runs when
 * Settings is opened or its button is tapped, never per frame (02 §4).
 */
object Platform {
    private const val TAG = "bestrs"

    /** Whether the system ignores battery optimisation for this app. */
    @JvmStatic
    fun isIgnoringBatteryOptimizations(context: Context): Boolean {
        val power = context.getSystemService(Context.POWER_SERVICE) as? PowerManager ?: return false
        return power.isIgnoringBatteryOptimizations(context.packageName)
    }

    /**
     * Opens the best battery screen this phone has, and says whether one took it, so
     * Rust can tell "no activity" from "opened" instead of failing silently.
     */
    @JvmStatic
    fun openBatterySettings(context: Context): Boolean {
        // The vendor screens, best effort (10 §5). An explicit component that does not
        // exist throws, and the next is tried.
        val vendor = listOf(
            ComponentName("com.miui.securitycenter", "com.miui.permcenter.autostart.AutoStartManagementActivity"),
            ComponentName("com.huawei.systemmanager", "com.huawei.systemmanager.startupmgr.ui.StartupNormalAppListActivity"),
            ComponentName("com.coloros.safecenter", "com.coloros.safecenter.permission.startup.StartupAppListActivity"),
            ComponentName("com.vivo.permissionmanager", "com.vivo.permissionmanager.activity.BgStartUpManagerActivity"),
            ComponentName("com.asus.mobilemanager", "com.asus.mobilemanager.MainActivity"),
        )
        for (component in vendor) {
            if (launch(context, Intent().setComponent(component))) return true
        }
        // The app's own "allow background" prompt. Needs REQUEST_IGNORE_BATTERY_OPTIMIZATIONS
        // in the manifest (sideloaded in v1).
        val request = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS)
            .setData(Uri.parse("package:${context.packageName}"))
        if (launch(context, request)) return true
        // The generic battery settings, where the user excludes the app by hand.
        return launch(context, Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
    }

    /** Starts [intent] from the Application context (the caller has no Activity). */
    private fun launch(context: Context, intent: Intent): Boolean {
        return try {
            // Started from the Application context, so it needs a task of its own.
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            context.startActivity(intent)
            true
        } catch (e: Exception) {
            Log.d(TAG, "Platform: no activity for ${intent.component ?: intent.action}")
            false
        }
    }

    /**
     * Task 23: opens the sign-in WebView ([LoginActivity]) and says whether it was
     * started, so Rust can tell "no activity" from "opened". From the Application context,
     * so it needs a task of its own (see [launch]).
     */
    @JvmStatic
    fun openLogin(context: Context): Boolean = launch(context, Intent(context, LoginActivity::class.java))

    /**
     * Task 24: opens the export picker for a downloaded file ([ExportActivity]), from the
     * Application context like the screens above. The file is the one Rust's download
     * index points at; the picker's result does the copy. Says whether an activity took it.
     */
    @JvmStatic
    fun openExport(context: Context, path: String): Boolean {
        val intent = Intent(context, ExportActivity::class.java).putExtra(ExportActivity.EXTRA_PATH, path)
        return launch(context, intent)
    }

    /**
     * Task 25: opens the file picker for music to upload ([UploadActivity]), from the
     * Application context like the screens above. The chosen files are copied into the
     * app's cache and their paths go to Rust over JNI; this only says whether an
     * activity took the intent.
     */
    @JvmStatic
    fun openUpload(context: Context): Boolean = launch(context, Intent(context, UploadActivity::class.java))
}
