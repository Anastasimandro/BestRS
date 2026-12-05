package io.bestrs

import android.content.Context
import android.content.Intent
import android.util.Log
import androidx.core.content.FileProvider
import java.io.File

/**
 * Hands the app's log to another app through the system share sheet (task 05).
 *
 * The user picks the destination; nothing is uploaded by us. The receiving app gets a
 * temporary read grant for that one file and no other: [FileProvider] only serves what
 * `res/xml/file_paths.xml` lists, which is `filesDir/logs`.
 *
 * This is the Kotlin end of one JNI call from `src/android/diagnostics.rs`. It runs when
 * the button is tapped, never per frame (02 §4).
 */
object LogSharing {
    private const val TAG = "bestrs"

    /**
     * Opens the share sheet for [path]. Returns false when there is no file to share or no
     * app can take it, so Rust can say which of the two it was instead of failing silently.
     */
    @JvmStatic
    fun share(context: Context, path: String, subject: String, chooserTitle: String): Boolean {
        val file = File(path)
        if (!file.isFile) {
            Log.w(TAG, "LogSharing: no file at $path")
            return false
        }
        return try {
            val uri = FileProvider.getUriForFile(context, "${context.packageName}.logs", file)
            val send = Intent(Intent.ACTION_SEND).apply {
                type = "text/plain"
                putExtra(Intent.EXTRA_STREAM, uri)
                putExtra(Intent.EXTRA_SUBJECT, subject)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            // Started with the Application context, so the chooser needs a task of its own;
            // the sender app's grant travels with the inner intent.
            val chooser = Intent.createChooser(send, chooserTitle).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            context.startActivity(chooser)
            true
        } catch (e: Exception) {
            // No activity to share to, or a path FileProvider refuses: the user sees
            // nothing happen, so the reason has to be in logcat.
            Log.w(TAG, "LogSharing: couldn't share $path", e)
            false
        }
    }
}
