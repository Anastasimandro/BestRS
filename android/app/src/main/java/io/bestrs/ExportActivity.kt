package io.bestrs

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.util.Log
import java.io.File

/**
 * Task 24: the Storage Access Framework half of "export". A downloaded file is copied to
 * wherever the user chooses in the system file picker, with no storage permission (D9):
 * nothing outside the app sandbox is touched until the user picks a destination, and the
 * copy goes to the content URI the picker returns.
 *
 * `MainActivity` is a `NativeActivity` and cannot start an activity-for-result, so this tiny
 * Activity does just that. Rust starts it with `Platform.openExport`; the copy is
 * fire-and-forget (the picker's own UI is the confirmation). The app has exactly one export
 * picker open at a time, so a single instance is enough.
 */
class ExportActivity : Activity() {
    companion object {
        private const val TAG = "bestrs"
        const val EXTRA_PATH = "io.bestrs.export.PATH"
        private const val REQUEST_CREATE = 2401
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val path = intent?.getStringExtra(EXTRA_PATH)
        val source = path?.let { File(it) }
        if (source == null || !source.isFile) {
            Log.w(TAG, "export: no file to export at ${path ?: "(none)"}")
            finish()
            return
        }
        val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = mimeFor(source)
            putExtra(Intent.EXTRA_TITLE, source.name)
        }
        try {
            startActivityForResult(intent, REQUEST_CREATE)
        } catch (e: Exception) {
            Log.w(TAG, "export: no file picker took the intent: $e")
            finish()
        }
    }

    @Deprecated("The Activity Result API needs a ComponentActivity; this fires once per tap.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQUEST_CREATE && resultCode == RESULT_OK) {
            val uri: Uri? = data?.data
            val path = intent?.getStringExtra(EXTRA_PATH)
            // Hold the resolver and the file now: the Activity finishes below.
            val resolver = contentResolver
            val source = path?.let { File(it) }
            if (uri != null && source != null) {
                Thread {
                    try {
                        source.inputStream().use { input ->
                            resolver.openOutputStream(uri)?.use { output -> input.copyTo(output) }
                        }
                        Log.i(TAG, "export: wrote ${source.name} to the chosen place")
                    } catch (e: Exception) {
                        Log.w(TAG, "export: couldn't write ${source.name}: $e")
                    }
                }.start()
            } else {
                Log.d(TAG, "export: cancelled")
            }
        }
        finish()
    }

    private fun mimeFor(file: File): String = when (file.extension.lowercase()) {
        "m4a", "mp4" -> "audio/mp4"
        "webm" -> "audio/webm"
        "mp3" -> "audio/mpeg"
        "opus", "ogg" -> "audio/ogg"
        else -> "application/octet-stream"
    }
}