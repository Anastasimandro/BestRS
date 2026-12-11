package io.bestrs

/**
 * Task 25: the bridge from the file picker to Rust.
 *
 * `UploadActivity` copies the chosen audio files into the app's cache and hands their
 * absolute paths over; Rust turns them into the same `Req::Upload` the desktop's
 * "Upload music" sends, so the backend uploads them file by file and answers with
 * `Resp::Uploaded`. Kotlin does not upload anything itself: the network, the session
 * and the account are Rust's (02 §2, golden rule).
 *
 * The library is the app's own (`libbestrs_android.so`, the one the NativeActivity
 * loads), loaded again like `LoginBridge`'s for the case where the picker is the first
 * thing the process opens.
 *
 * `external fun` here is a native instance method of the object (no `@JvmStatic`): Kotlin
 * generates it on `io.bestrs.UploadBridge`, so the Rust symbol is
 * `Java_io_bestrs_UploadBridge_nativeFiles` and its receiver is a `jobject`.
 */
object UploadBridge {
    init {
        runCatching { System.loadLibrary("bestrs_android") }
    }

    /** The copied files' absolute paths, one per line; an empty list is ignored by Rust. */
    external fun nativeFiles(files: String)
}