//! The app's folders and the context Android hands Rust, read once over JNI at startup
//! (02 §5, D9). `android-activity` initializes `ndk-context` with the JavaVM and a
//! global reference to the Application before it calls `android_main`, so the queries
//! here go through that context and need no Kotlin of our own.
//!
//! Everything is read once into statics: the accessors are plain memory reads, so no
//! call site can reach JNI per frame (02 §4), and none of this talks to the network.
//! A failed query leaves that folder unknown and its accessor returns an empty path —
//! writes then fail where they happen and the log says why, instead of the app guessing
//! a path that isn't its own.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static FILES_DIR: OnceLock<PathBuf> = OnceLock::new();
static CACHE_DIR: OnceLock<PathBuf> = OnceLock::new();
static NO_BACKUP_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Reads the app's folders from the Application context over JNI and makes up the
/// layout the rest of the port expects. Called once from `android_main`, on the main
/// thread, before anything that could want a path.
pub fn init() {
    match query() {
        Ok((files, cache, no_backup)) => {
            log::info!(
                "platform: filesDir {}, cacheDir {}, noBackupFilesDir {}",
                files.display(),
                cache.display(),
                no_backup.display()
            );
            let _ = FILES_DIR.set(files);
            let _ = CACHE_DIR.set(cache);
            let _ = NO_BACKUP_DIR.set(no_backup);
            ensure_layout();
        }
        Err(e) => log::error!("platform: reading the app folders over JNI failed: {e:#}"),
    }
}

/// Folders the app fills in as it runs, made up front so their first use is a plain
/// write (and so a debug install shows the layout to `run-as`, which needs no root).
/// A folder that can't be made is only logged: nothing has been lost, and every writer
/// creates its folder again on demand.
fn ensure_layout() {
    // The session folder is in first position: the vault writes into it (task 04); the
    // log folder follows so `adb shell run-as io.bestrs ls logs` works from the first
    // launch (task 05).
    for dir in [session_dir(), downloads_dir().as_path(), cache_dir().join("thumbs").as_path(), logs_dir().as_path()] {
        match std::fs::create_dir_all(dir) {
            Ok(()) => log::info!("platform: ready {}", dir.display()),
            Err(e) => log::warn!("platform: couldn't create {}: {e}", dir.display()),
        }
    }
}

/// Runs `f` with the Application object, attaching this thread to the JVM if it isn't
/// already. The caller must be somewhere a class can be found from — the UI thread, which
/// carries the app's class loader (see `diagnostics::share_log`); a worker thread would
/// have to load through the Application's own loader.
///
/// Used once per user action, never per frame (02 §4).
pub(crate) fn with_app<R>(
    f: impl FnOnce(&mut jni::Env<'_>, &jni::objects::JObject<'_>) -> Result<R, jni::errors::Error>,
) -> Result<R, jni::errors::Error> {
    // android-activity has set this up before android_main (see the crate's comment);
    // there is nothing sensible to do if it didn't, so a panic here is the honest outcome.
    let ctx = ndk_context::android_context();
    let vm = jni::JavaVM::singleton().unwrap_or_else(|_| {
        // SAFETY: android-activity's JavaVM pointer, valid for the life of the process;
        // jni stores it as the process-wide singleton so later callers get the same one.
        unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }
    });
    vm.attach_current_thread(|env| {
        // The Application object android-activity keeps a global reference to. Wrapping
        // the raw pointer in a JObject is safe (it has no Drop side effects, and we
        // don't own the reference: android-activity releases it at teardown), and this
        // is the only place a raw pointer enters Rust code.
        let app = unsafe { jni::objects::JObject::from_raw(env, ctx.context().cast()) };
        f(env, &app)
    })
}

/// The folders, in filesDir / cacheDir / noBackupFilesDir order.
fn query() -> Result<(PathBuf, PathBuf, PathBuf), jni::errors::Error> {
    with_app(|env, app| {
        let files = context_dir(env, app, jni::jni_str!("getFilesDir"))?;
        let cache = context_dir(env, app, jni::jni_str!("getCacheDir"))?;
        let no_backup = context_dir(env, app, jni::jni_str!("getNoBackupFilesDir"))?;
        Ok((files, cache, no_backup))
    })
}

/// Calls `method` on the Application and reads back the folder it names: each Context
/// getter returns a `java.io.File`, whose `getAbsolutePath` is the plain path.
fn context_dir(
    env: &mut jni::Env,
    app: &jni::objects::JObject,
    method: &jni::strings::JNIStr,
) -> Result<PathBuf, jni::errors::Error> {
    let file = env.call_method(app, method, jni::jni_sig!("()Ljava/io/File;"), &[])?.l()?;
    if file.as_raw().is_null() {
        // getNoBackupFilesDir exists from API 21, so this shouldn't happen; an empty
        // path keeps the app up and says so in the log rather than crashing startup.
        return Ok(PathBuf::new());
    }
    let path = env.call_method(&file, jni::jni_str!("getAbsolutePath"), jni::jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
    // `as_cast` borrows: it checks the object really is a String and hands back a
    // wrapper that derefs to JString. Its chars are JNI's modified UTF-8, close enough
    // to UTF-8 for filesystem paths that a lossy read loses nothing in practice.
    let name = env.as_cast::<jni::objects::JString>(&path)?;
    Ok(PathBuf::from(name.mutf8_chars(env)?.to_string()))
}

/// The app's private folder (filesDir): settings, the session, downloads, logs.
pub fn data_dir() -> &'static Path {
    FILES_DIR.get().map_or(Path::new(""), |p| p)
}

/// What the app can fetch again (thumbnails, translations): cacheDir, which the system
/// may empty at any time (02 §8).
pub fn cache_dir() -> &'static Path {
    CACHE_DIR.get().map_or(Path::new(""), |p| p)
}

/// Like filesDir but excluded from device backups: the session goes here (task 04,
/// D10 — cookies never leave the device).
pub fn no_backup_dir() -> &'static Path {
    NO_BACKUP_DIR.get().map_or(Path::new(""), |p| p)
}

/// Where the vault keeps the sign-in and the settings stored with it (task 04, D10,
/// 02 §8): inside noBackupFilesDir, which device backups and transfers never
/// copy, so the Google cookie stays on this device even if backups are ever switched
/// on (the manifest's `allowBackup="false"` is the first lock on that door, this is
/// the second). Resolved once; reads are plain memory, never JNI.
pub fn session_dir() -> &'static Path {
    static SESSION_DIR: OnceLock<PathBuf> = OnceLock::new();
    SESSION_DIR.get_or_init(|| no_backup_dir().join("session"))
}

/// Where downloaded songs go: filesDir/downloads. App-private (D9): no storage
/// permission asked, and it survives a reboot and an app update.
pub fn downloads_dir() -> PathBuf {
    data_dir().join("downloads")
}

/// Where the log and the panic files go: filesDir/logs (02 §8). Made with the rest of the
/// layout at startup; a writer that finds it missing makes it again (`FileSink::open`).
pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

/// Debug builds only (every CI artifact is one; release never compiles this): puts the
/// file-backed vault through its paces on the device until login (task 23) gives it a
/// real user there. Launches alternate two steps, each logged under the `bestrs` tag:
/// one plants a probe secret and reads it back, the next finds it intact — which is
/// the persistence across launches the task asks for — then deletes it and confirms it
/// is gone, which is what signing out does. Between launches, `adb shell run-as
/// io.bestrs ls -l no_backup/session` (no root) shows the file and its 0600 mode.
pub fn vault_self_check() {
    const PROBE: &str = "android vault self check";
    const PLANT: &[u8] = b"planted by the debug self check";
    let dir = data_dir();
    match crate::vault::get(PROBE, dir) {
        Some(bytes) => {
            log::info!(
                "vault: probe survived the last launch ({} bytes) - persistence across launches holds",
                bytes.len()
            );
            crate::vault::delete(PROBE, dir);
            if crate::vault::get(PROBE, dir).is_none() {
                log::info!("vault: probe deleted - signing out holds");
            } else {
                log::error!("vault: probe survived its own delete - signing out is broken");
            }
            // Plant again so the next launch can keep checking persistence.
            if let Err(e) = crate::vault::set(PROBE, dir, PLANT) {
                log::error!("vault: couldn't replant the probe: {e:#}");
            }
        }
        None => {
            log::info!("vault: no probe found (as after a sign-out or a first run); planting one");
            if let Err(e) = crate::vault::set(PROBE, dir, PLANT) {
                log::error!("vault: couldn't plant the probe: {e:#}");
                return;
            }
            match crate::vault::get(PROBE, dir) {
                Some(bytes) => log::info!(
                    "vault: probe read back ({} bytes); `run-as io.bestrs ls -l no_backup/session` should show it 0600",
                    bytes.len()
                ),
                None => log::error!("vault: probe vanished right after planting"),
            }
        }
    }
}
