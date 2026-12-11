package io.bestrs

import android.app.Activity
import android.content.ClipData
import android.content.ContentResolver
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Log
import java.io.File

/**
 * Task 25: the Storage Access Framework half of "Upload music". The user picks one or
 * more audio files; each `content://` URI is copied into the app's cache directory —
 * Rust reads real paths and a content URI is not one — and the copies' paths go to Rust
 * over JNI (`UploadBridge.nativeFiles`), where they become the one `Req::Upload` the
 * desktop's own upload sends.
 *
 * `MainActivity` is a `NativeActivity` and cannot start an activity-for-result, so this
 * tiny Activity does just that (the same reason as `ExportActivity`). No storage
 * permission (D9): nothing outside the sandbox is read until the user picks a file, and
 * only the chosen ones. The copy runs on a worker; the Activity finishes when it is
 * done, so the picker never lingers over it.
 *
 * The destination is emptied at the start of every pick: the copies are only needed
 * until Rust has uploaded them, and a fresh pick is the one moment where an upload from
 * the previous pick can no longer be worth keeping (if it is still running, its file is
 * unlinked but still readable on Linux, or it fails per file and the result line says
 * so — never the whole pick).
 */
class UploadActivity : Activity() {
    companion object {
        private const val TAG = "bestrs"
        private const val REQUEST_OPEN = 2402
        private const val DIR = "uploads"
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "audio/*"
            putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
        }
        try {
            startActivityForResult(intent, REQUEST_OPEN)
        } catch (e: Exception) {
            Log.w(TAG, "upload: no file picker took the intent: $e")
            finish()
        }
    }

    @Deprecated("The Activity Result API needs a ComponentActivity; this fires once per pick.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != REQUEST_OPEN || resultCode != RESULT_OK) {
            Log.d(TAG, "upload: cancelled")
            finish()
            return
        }
        val resolver = contentResolver
        val uris = mutableListOf<Uri>()
        val clip: ClipData? = data?.clipData
        if (clip != null) {
            for (i in 0 until clip.itemCount) {
                clip.getItemAt(i)?.uri?.let { uris.add(it) }
            }
        } else {
            data?.data?.let { uris.add(it) }
        }
        if (uris.isEmpty()) {
            Log.w(TAG, "upload: the picker returned no files")
            finish()
            return
        }
        val dir = File(cacheDir, DIR)
        Thread {
            try {
                // A previous pick's copies are not needed any more (see the class note).
                dir.listFiles()?.forEach { it.delete() }
                val paths = mutableListOf<String>()
                uris.forEachIndexed { index, uri ->
                    try {
                        val name = sanitize(displayName(resolver, uri) ?: "track-$index")
                        val target = File(dir, "${System.currentTimeMillis()}-$index-$name")
                        val copied = resolver.openInputStream(uri)?.use { input ->
                            target.outputStream().use { output -> input.copyTo(output) }
                        }
                        if (copied != null) {
                            paths.add(target.absolutePath)
                        }
                    } catch (e: Exception) {
                        Log.w(TAG, "upload: couldn't copy a chosen file: $e")
                    }
                }
                if (paths.isNotEmpty()) {
                    Log.i(TAG, "upload: copied ${paths.size} file(s) for the account")
                    UploadBridge.nativeFiles(paths.joinToString("\n"))
                } else {
                    Log.w(TAG, "upload: nothing could be copied; nothing is sent")
                }
            } catch (e: Exception) {
                // A worker thread must not take the app down: the pick just does nothing.
                Log.w(TAG, "upload: the copies failed: $e")
            } finally {
                runOnUiThread { finish() }
            }
        }.start()
    }

    /** The picker's own name for the file, or `null` when the provider does not say. */
    private fun displayName(resolver: ContentResolver, uri: Uri): String? = try {
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst()) {
                val column = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                if (column >= 0) cursor.getString(column) else null
            } else {
                null
            }
        }
    } catch (e: Exception) {
        null
    }

    /** A file name the filesystem accepts: no path separators, no control characters. */
    private fun sanitize(name: String): String =
        name.replace(Regex("[/\\\\:*?\"<>|\\p{Cntrl}]"), "_").ifBlank { "track" }
}