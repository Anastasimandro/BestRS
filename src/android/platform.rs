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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, unbounded};
use jni::objects::JObjectArray;
use jni::JValue;

use crate::audio::{AudioEvent, AudioHandle};
use crate::backend::{Backend, Resp};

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
            // Task 24: load the downloads index. Android keeps it in filesDir
            // (`downloads.json`), beside the files it names; there is no shared Music
            // folder (D9) and no per-list or file-lyrics setting of its own, so the
            // defaults are used. Found missing on `garnet` (2026-12-10): without this the
            // index was never written (the save logged "No such file or directory") and a
            // downloaded song was forgotten on the next launch, so it no longer played
            // offline.
            crate::downloads::init(data_dir(), "", false, crate::downloads::FileLyrics::Synced);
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

// --- Audio (task 06) ---

/// The app's audio engine, spawned once. In a static because the engine's thread ends
/// when its last `AudioHandle` drops (`audio::run` returns on a disconnected channel),
/// and the Slint loop must outlive this function: the desktop keeps its handle in the
/// UI App, which the controller bridge (task 11) mirrors by taking it from here.
static AUDIO: OnceLock<AudioHandle> = OnceLock::new();

/// Spawns the engine and hands back its handle and event channel. Called once from
/// `android_main`, before the Slint loop, so the device is ready by the time anything asks
/// to play (and a failure is in the log when the screen comes up). The events (`Finished`,
/// `PrepareNext`…) go to the controller (task 19), which drains them with the backend's
/// answers and logs the same lines this used to; task 11's controller owns both channels.
///
/// The engine is the same one the desktop runs: one owner thread (`audio::run`) that
/// opens cpal's output — on Android the AAudio host, whose JNI side reads `ndk-context`,
/// already set up by android-activity before `android_main` — at the device's own sample
/// rate, with rodio's 50 ms callback buffer (`DeviceSinkBuilder::from_device`), and lets
/// it go again after 30 s of silence. Nothing here stops or starts it for the activity's
/// lifecycle: background playback is the point (02 §5 rule 3), and AAudio keeps the
/// stream while the process lives. Device changes and errors come back through the
/// engine's own `DeviceLost` reopening.
#[allow(private_interfaces)]
pub fn start_audio() -> (AudioHandle, Receiver<AudioEvent>) {
    let (events_tx, events_rx) = unbounded();
    let audio = AUDIO
        .get_or_init(|| {
            // 0.8 and the logarithmic slider are the desktop's defaults; the controller
            // applies the persisted playback settings (task 17) once it exists. The wake is
            // a no-op: the Slint loop repaints on its own timer.
            crate::audio::spawn(0.8, true, None, events_tx, || {})
        })
        .clone();
    (audio, events_rx)
}

/// Debug builds only, like the vault probe: drives the engine through what the task asks
/// the phone to prove (08 task 06) with a synthesized tone, since the stream resolver
/// that produces a real song is task 18. `adb logcat -s bestrs` then shows, in order:
/// the device opening at its native rate (`audio: output device ...`), the tone starting,
/// the volume change, a pause and a resume, and the position advancing; leaving it
/// playing is what the 20-minute screen-locked test listens to, and
/// `adb logcat -s AAudio:V` is the underrun check. Release builds compile nothing here.
#[cfg(debug_assertions)]
pub fn audio_self_check(audio: &AudioHandle) {
    // The command type it drives exists in debug builds only (see `AudioCmd::SelfCheck`).
    use crate::audio::AudioCmd;

    // The handle is cloned so the driver thread owns its sender: `Builder::spawn`
    // requires 'static, and callers should not have to hold a `&'static` for that.
    let audio = audio.clone();
    let spawned = std::thread::Builder::new().name("audio-self-check".into()).spawn({
        let status = audio.status.clone();
        move || {
            // Volume first, so the tone lands at the level the Volume path set (0.7 on
            // the logarithmic slider is about -9 dB of a full-scale sine: audible, not
            // blasting). Then the tone itself, 30 min so the locked test fits inside it.
            audio.set_volume(0.7);
            audio.send(AudioCmd::SelfCheck { seconds: 30 * 60 });
            // Give the engine time to open the device and start, then say where it is.
            std::thread::sleep(std::time::Duration::from_secs(2));
            log::info!(
                "audio: self-check playing {} at {:?} of {:?}, device latency {:?}",
                status.playing.load(std::sync::atomic::Ordering::Relaxed),
                status.position(),
                status.duration(),
                status.latency()
            );
            // Pause and resume through the real commands (the media controls' path from
            // task 22 on), each state read back from the atomics the UI will read.
            audio.send(AudioCmd::Pause);
            std::thread::sleep(std::time::Duration::from_millis(1500));
            log::info!(
                "audio: self-check after pause: playing {}",
                status.playing.load(std::sync::atomic::Ordering::Relaxed)
            );
            audio.send(AudioCmd::Resume);
            std::thread::sleep(std::time::Duration::from_millis(500));
            log::info!(
                "audio: self-check after resume: playing {}, at {:?}",
                status.playing.load(std::sync::atomic::Ordering::Relaxed),
                status.position()
            );
            // Mute and back (the Volume path with 0.0), then leave it playing for the
            // screen-locked stretch.
            audio.set_volume(0.0);
            std::thread::sleep(std::time::Duration::from_secs(1));
            audio.set_volume(0.7);
            log::info!("audio: self-check muted and back; leaving the tone playing for the lock test");
            // Every 5 minutes, where the tone is: the position advancing across the
            // locked minutes is the log's proof that playback never stopped (the engine
            // itself is silent while a song plays). Ends with the tone's own `Finished`
            // (six ticks at 300 s cover the tone's 1800 s; the last lands at its end).
            for _ in 0..6 {
                std::thread::sleep(std::time::Duration::from_secs(300));
                if !status.playing.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                log::info!("audio: self-check still playing, at {:?}", status.position());
            }
        }
    });
    if spawned.is_err() {
        log::warn!("audio: couldn't spawn the self-check driver thread");
    }
}

// --- Anonymous stream self-check (task 18a) ---

/// Whether this launch should play the task 06 test tone: only when
/// `files/audio-self-check` exists (`adb shell run-as io.bestrs touch files/audio-self-check`).
#[cfg(debug_assertions)]
pub fn audio_self_check_requested() -> bool {
    data_dir().join("audio-self-check").exists()
}

/// Whether the next launch should prove anonymous playback (task 18a) instead of playing
/// the task 06 tone. `adb shell run-as io.bestrs touch files/stream-self-check` asks for
/// it, once: the marker is removed when the check starts. Debug builds only.
#[cfg(debug_assertions)]
pub fn stream_self_check_requested() -> bool {
    data_dir().join("stream-self-check").exists()
}

/// Debug builds only, like the tone above: proves the anonymous resolver on the phone,
/// end to end, through the same code the queue will use in task 19. The task 06 tone
/// shows the engine; this shows a real song: the visionOS client resolves it (no account,
/// no external binary), `stream` buffers and downloads it, `stream::decoder` decodes it,
/// and `AudioCmd::Start` plays it.
///
/// If the file URL is cut at the 1 MiB mark (the visionOS limit), the engine stops with
/// `Interrupted`; the retry reopens at that position and, because `start_stream` has set
/// `visionos_hls`, resolves the HLS segments instead. Every step is logged under `bestrs`,
/// so `adb logcat -s bestrs` tells the whole story. Release builds compile nothing here.
#[cfg(debug_assertions)]
pub fn stream_self_check(backend: &Backend, audio: &AudioHandle) {
    use crate::audio::AudioCmd;
    use crate::backend::Req;

    // A track the anonymous visionOS client already proves in `opus.rs`'s live tests. Any
    // normal YouTube Music id plays; this one is not age-restricted and has a known Opus
    // stream, so the probe exercises the same codec path as a song from Home.
    const VIDEO_ID: &str = "zuO2fClon98";
    const ATTEMPTS: u64 = 2;
    /// Network + visitor data + buffer + decoder before a song can start.
    const START_TIMEOUT: Duration = Duration::from_secs(30);
    /// Long enough to cross the 1 MiB cutoff of the visionOS file URLs at ~128-256 kbps.
    const PLAY_FOR: Duration = Duration::from_secs(80);

    let marker = data_dir().join("stream-self-check");
    if !marker.exists() {
        return;
    }
    let _ = std::fs::remove_file(&marker);

    let (backend, audio) = (backend.clone(), audio.clone());
    let spawned = std::thread::Builder::new().name("stream-self-check".into()).spawn(move || {
        let mut at = Duration::ZERO;
        for attempt in 1..=ATTEMPTS {
            let generation = attempt;
            audio.status.wanted_gen.store(generation, Ordering::Relaxed);
            log::info!(
                "stream self-check: anonymous play of {VIDEO_ID} (attempt {attempt}, from {at:?}); Android has no yt-dlp and no Node"
            );
            backend.request(Req::Play {
                video_id: VIDEO_ID.to_owned(),
                generation,
                at,
                report: false,
                song_of: None,
                song: None,
            });

            let deadline = Instant::now() + START_TIMEOUT;
            while !audio.status.started(generation) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(200));
            }
            if !audio.status.started(generation) {
                log::warn!(
                    "stream self-check: {VIDEO_ID} did not start (attempt {attempt}); the play and stream lines above say why"
                );
                return;
            }
            log::info!(
                "stream self-check: {VIDEO_ID} is playing at {:?} of {:?} (attempt {attempt})",
                audio.status.position(),
                audio.status.duration()
            );

            let watch = Instant::now();
            while watch.elapsed() < PLAY_FOR && audio.status.playing.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(1));
            }
            let position = audio.status.position();
            let duration = audio.status.duration();
            if audio.status.playing.load(Ordering::Relaxed) {
                log::info!(
                    "stream self-check: {VIDEO_ID} still playing after {} s at {position:?} of {duration:?}; the anonymous stream holds",
                    PLAY_FOR.as_secs()
                );
                audio.send(AudioCmd::Stop);
                return;
            }
            // The engine stopped by itself: the song ended, or the download was cut.
            if duration.is_some_and(|d| position + Duration::from_secs(2) >= d) {
                log::info!("stream self-check: {VIDEO_ID} finished at {position:?}; anonymous playback works end to end");
                return;
            }
            log::warn!(
                "stream self-check: {VIDEO_ID} stopped at {position:?} of {duration:?} (attempt {attempt}); reopening there, which uses the HLS fallback if the file URL was cut"
            );
            // The download task sets `visionos_hls` as it finishes; let it land before the
            // reopen, or the retry would take the same cut file path again.
            std::thread::sleep(Duration::from_secs(2));
            at = position;
        }
        log::error!("stream self-check: {VIDEO_ID} did not play after {ATTEMPTS} attempts");
    });
    if spawned.is_err() {
        log::warn!("stream self-check: couldn't spawn the driver thread");
    }
}

// --- Signed-in solver self-check (task 18b) ---

/// Whether the next launch should prove the Rust QuickJS solver on the phone.
/// `adb shell run-as io.bestrs touch files/jsc-self-check` asks for it, once: the marker
/// is removed when the check starts. Debug builds only.
#[cfg(debug_assertions)]
pub fn jsc_self_check_requested() -> bool {
    data_dir().join("jsc-self-check").exists()
}

/// Debug builds only: the solver proof behind the signed-in player and the account's
/// history (`Backend::jsc_self_check` does the work; this only consumes the marker).
#[cfg(debug_assertions)]
pub fn jsc_self_check(backend: &Backend) {
    let marker = data_dir().join("jsc-self-check");
    if !marker.exists() {
        return;
    }
    let _ = std::fs::remove_file(&marker);
    backend.jsc_self_check();
}

// --- BotGuard PO token self-check (task 18b-ii) ---

/// Whether the next launch should prove the BotGuard minter on the phone.
/// `adb shell run-as io.bestrs touch files/potoken-self-check` asks for it, once: the
/// marker is removed when the check starts. Debug builds only.
#[cfg(debug_assertions)]
pub fn potoken_self_check_requested() -> bool {
    data_dir().join("potoken-self-check").exists()
}

/// Debug builds only: mints one BotGuard PO token on a background thread (the minter needs
/// the main looper and blocks its caller, so it must not run on the UI thread) and logs
/// whether it succeeded. A minted token is the on-device proof that the headless WebView ran
/// Google's VM; a null token says the challenge or the WebView failed, with the reason in the
/// `potoken:` lines above. This is the minter's half of task 18b-ii; wiring the token into the
/// resolver follows once this holds. Release builds compile nothing here.
#[cfg(debug_assertions)]
pub fn potoken_self_check() {
    let marker = data_dir().join("potoken-self-check");
    if !marker.exists() {
        return;
    }
    let _ = std::fs::remove_file(&marker);
    let spawned = std::thread::Builder::new().name("potoken-self-check".into()).spawn(|| {
        // A normal video id: a content-bound token is what a player request carries.
        const IDENTIFIER: &str = "zuO2fClon98";
        log::info!("potoken self-check: minting a BotGuard PO token for {IDENTIFIER}");
        match crate::android::potoken::mint(IDENTIFIER) {
            Some(token) => log::info!(
                "potoken self-check: minted a {} char token for {IDENTIFIER}; the BotGuard WebView ran",
                token.len()
            ),
            None => log::warn!("potoken self-check: no token; the potoken lines above say whether it was the WebView or the challenge"),
        }
    });
    if spawned.is_err() {
        log::warn!("potoken self-check: couldn't spawn the driver thread");
    }
}

// --- Signed stream past 1 MiB self-check (task 18b-ii-b) ---

/// Whether the next launch should prove a signed-in stream plays past the ~1 MiB cut.
/// `adb shell run-as io.bestrs touch files/signed-stream-self-check` asks for it, once.
#[cfg(debug_assertions)]
pub fn signed_stream_self_check_requested() -> bool {
    data_dir().join("signed-stream-self-check").exists()
}

/// Debug builds only: consumes the marker and lets the backend resolve a track through the
/// signed web player (which mints and attaches the PO token) and range-fetch past 1 MiB.
/// Signed out, it only says so, so a signed-out launch is never a false failure.
#[cfg(debug_assertions)]
pub fn signed_stream_self_check(backend: &Backend) {
    let marker = data_dir().join("signed-stream-self-check");
    if !marker.exists() {
        return;
    }
    let _ = std::fs::remove_file(&marker);
    backend.signed_stream_self_check();
}

// --- Network (task 07) ---

/// Whether the phone has a network right now (`ConnectivityManager`). Starts true: before
/// the first read the honest assumption is that a request may work, and it fails on its
/// own if it doesn't.
static ONLINE: AtomicBool = AtomicBool::new(true);

/// Whether Android proved that network reaches the internet. A network says it has
/// `INTERNET` before its DNS answers, so a request started in between fails to resolve;
/// the request wrapper waits for this before retrying (task 07).
static VALIDATED: AtomicBool = AtomicBool::new(true);

/// Whether the reachable connection is metered (mobile data, a metered hotspot): no
/// internet-capable network reports `NET_CAPABILITY_NOT_METERED` (task 24). The Wi-Fi-only
/// download setting reads it; a plain memory read, safe from anywhere.
static METERED: AtomicBool = AtomicBool::new(false);

/// How often the connection is read. A poll is four JNI calls (never per frame, 02 §4):
/// fast enough that Wi-Fi handing over to mobile data is seen while a request waits, slow
/// enough to cost nothing. Android's `NetworkCallback` would push the change instead, but
/// that needs a Kotlin object implementing a Java interface; the playback service (task
/// 22) is where Kotlin takes the network side over if it ever needs to.
const NETWORK_POLL: Duration = Duration::from_secs(2);

/// The app's network side, started once from `android_main` (task 07): the proxy setting
/// is settled (always direct on Android) before the shared client is built, and the
/// watcher keeps [`network_online`] current so requests know when to wait.
pub fn start_network() {
    crate::proxy::init(data_dir());
    watch_network();
}

/// Plain memory reads, safe to call from anywhere (the backend's runtime asks before
/// every request, and while waiting for one).
pub fn network_online() -> bool {
    ONLINE.load(Ordering::Relaxed)
}

/// Whether that network is proven to reach the internet (see [`VALIDATED`]).
pub fn network_validated() -> bool {
    VALIDATED.load(Ordering::Relaxed)
}

/// Whether the reachable connection is metered (see [`METERED`]). Task 24's Wi-Fi-only
/// downloads use it before a song is queued; a plain memory read, never JNI.
pub fn network_metered() -> bool {
    METERED.load(Ordering::Relaxed)
}

/// Keeps [`ONLINE`] in step with the phone and logs every change: the on-device evidence
/// for task 07 is this line going away and coming back when the radio is turned off and on.
fn watch_network() {
    let spawned = std::thread::Builder::new().name("network".into()).spawn(|| {
        let mut online = ONLINE.load(Ordering::Relaxed);
        // When the connection went away, so the line that brings it back can say for how long.
        let mut gone_since: Option<Instant> = None;
        let mut announced = false;
        // A query that fails keeps the last state (see below); say so once, not every poll.
        let mut reported_error = false;
        loop {
            match network_state() {
                Ok((up, validated, metered)) => {
                    reported_error = false;
                    METERED.store(metered, Ordering::Relaxed);
                    if !announced {
                        announced = true;
                        log::info!("network: {} at launch ({}, {})", if up { "online" } else { "offline" }, if validated { "validated" } else { "not validated" }, if metered { "metered" } else { "unmetered" });
                    }
                    // Validation can arrive after the network does: a retry waits for it
                    // (task 07), so say when it happens.
                    let ready = up && validated;
                    if ready && !VALIDATED.swap(ready, Ordering::Relaxed) {
                        log::info!("network: validated (the internet is reachable)");
                    }
                    if !ready {
                        VALIDATED.store(false, Ordering::Relaxed);
                    }
                    if up != online {
                        online = up;
                        ONLINE.store(up, Ordering::Relaxed);
                        if up {
                            let away = gone_since.take().map(|t| t.elapsed().as_secs_f32());
                            match away {
                                Some(secs) => log::info!("network: back online after {secs:.0} s ({})", if validated { "validated" } else { "not validated" }),
                                None => log::info!("network: online ({})", if validated { "validated" } else { "not validated" }),
                            }
                        } else {
                            gone_since = Some(Instant::now());
                            log::warn!("network: offline");
                        }
                    }
                }
                Err(e) => {
                    // A failed query is not a reason to tell every request the phone is
                    // offline: the system may be between networks, or the query may be
                    // wrong. Keep the last state and say it once.
                    if !reported_error {
                        reported_error = true;
                        log::warn!("network: couldn't ask Android about the connection: {e:#}");
                    }
                }
            }
            std::thread::sleep(NETWORK_POLL);
        }
    });
    if spawned.is_err() {
        log::warn!("network: couldn't spawn the watcher thread");
    }
}

/// The device's connection as `ConnectivityManager` sees it: `(online, validated,
/// metered)`. Online means any network the system knows about claims
/// `NET_CAPABILITY_INTERNET`; validated means Android proved it reaches the internet, so a
/// captive portal doesn't count (it reports not validated and a request through it fails on
/// its own); metered means no internet network reports `NET_CAPABILITY_NOT_METERED` (task
/// 24: a phone on mobile data, or a metered hotspot, would spend the user's allowance).
///
/// It asks for every network, not `getActiveNetwork`: that one is the default network *of
/// the calling app*, and on this ROM it comes back empty when the app is backgrounded with
/// the screen off even though the same UID can still reach the internet (task 06's wake
/// lock and task 22's service keep playback going there). A device-wide answer is the one
/// that matches what a request can actually do.
fn network_state() -> Result<(bool, bool, bool), jni::errors::Error> {
    with_app(|env, app| {
        let kind = env.new_string("connectivity")?;
        let manager = env.call_method(app, jni::jni_str!("getSystemService"), jni::jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"), &[JValue::from(&kind)])?.l()?;
        if manager.as_raw().is_null() {
            return Ok((false, false, false));
        }
        let networks = env.call_method(&manager, jni::jni_str!("getAllNetworks"), jni::jni_sig!("()[Landroid/net/Network;"), &[])?.l()?;
        if networks.as_raw().is_null() {
            return Ok((false, false, false));
        }
        let networks = env.cast_local::<JObjectArray>(networks)?;
        let (mut internet, mut validated, mut unmetered) = (false, false, false);
        for i in 0..networks.len(env)? {
            let network = networks.get_element(env, i)?;
            if network.as_raw().is_null() {
                continue;
            }
            let caps = env.call_method(&manager, jni::jni_str!("getNetworkCapabilities"), jni::jni_sig!("(Landroid/net/Network;)Landroid/net/NetworkCapabilities;"), &[JValue::from(&network)])?.l()?;
            if caps.as_raw().is_null() {
                continue;
            }
            // NET_CAPABILITY_INTERNET = 12; NET_CAPABILITY_VALIDATED = 16;
            // NET_CAPABILITY_NOT_METERED = 11.
            if env.call_method(&caps, jni::jni_str!("hasCapability"), jni::jni_sig!("(I)Z"), &[JValue::Int(12)])?.z()? {
                internet = true;
                if env.call_method(&caps, jni::jni_str!("hasCapability"), jni::jni_sig!("(I)Z"), &[JValue::Int(16)])?.z()? {
                    validated = true;
                }
                if env.call_method(&caps, jni::jni_str!("hasCapability"), jni::jni_sig!("(I)Z"), &[JValue::Int(11)])?.z()? {
                    unmetered = true;
                }
            }
        }
        // Metered only when online: with nothing reachable there is nothing to spend.
        Ok((internet, validated, internet && !unmetered))
    })
}

/// The network backend, spawned once: the tokio runtime and API client every page, the
/// stream resolver and the downloads use (02 §5). It is handed back with the channel its
/// answers arrive on: the controller (task 11) owns both, drains them on the UI thread
/// and keeps the runtime alive for the window's lifetime. No logging thread second-guesses
/// the bridge any more.
#[allow(private_interfaces)]
pub fn start_backend(audio: &AudioHandle) -> Option<(Backend, Receiver<Resp>)> {
    let (tx, rx) = unbounded();
    // The wake hook is the desktop's (it keeps the machine from sleeping while a song
    // plays); Android's `PlaybackService` holds the wake lock instead (task 22).
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
    match Backend::new(data_dir().to_path_buf(), tx, audio.clone(), wake) {
        Ok(backend) => {
            log::info!("backend: network runtime ready, waiting for requests");
            Some((backend, rx))
        }
        Err(e) => {
            log::error!("backend: couldn't start the network runtime: {e:#}");
            None
        }
    }
}

/// Debug builds only, the same marker idea as tasks 04-05: `adb shell run-as io.bestrs
/// touch files/network-self-check` makes the next launch ask for Home through the real
/// request path, so loss, waiting and recovery are visible in `logcat -s bestrs` while
/// there is still no page to load. The marker is removed first, so only that launch asks.
#[cfg(debug_assertions)]
pub fn network_self_check(backend: &Backend) {
    let marker = data_dir().join("network-self-check");
    if marker.exists() {
        let _ = std::fs::remove_file(&marker);
        backend.network_self_check();
    }
}

// --- Battery exclusion (task 17, 10 §5) ---

/// Whether the phone has exempted BestRS from battery optimisation: `true` means the
/// system should leave the app alone in the background. The Settings page reflects it,
/// and it is read at startup and each time Settings is opened (a tap), never per frame
/// (02 §4).
pub fn battery_exempt() -> bool {
    let read = with_app(|env, app| {
        let result = env.call_static_method(
            jni::jni_str!("io/bestrs/Platform"),
            jni::jni_str!("isIgnoringBatteryOptimizations"),
            jni::jni_sig!("(Landroid/content/Context;)Z"),
            &[JValue::from(app)],
        )?;
        result.z()
    });
    match read {
        Ok(exempt) => exempt,
        Err(e) => {
            log::warn!("platform: couldn't ask about battery optimisation: {e:#}");
            false
        }
    }
}

/// Opens the system's battery-exclusion screen, through the vendor chain in Kotlin
/// (`Platform.kt`, 10 §5): each vendor's own screen first, then the standard exclusion
/// request, then the generic battery list. Returns whether an activity took it. Called
/// from a tap, never per frame.
pub fn open_battery_settings() -> bool {
    let opened = with_app(|env, app| {
        let result = env.call_static_method(
            jni::jni_str!("io/bestrs/Platform"),
            jni::jni_str!("openBatterySettings"),
            jni::jni_sig!("(Landroid/content/Context;)Z"),
            &[JValue::from(app)],
        )?;
        result.z()
    });
    match opened {
        Ok(true) => {
            log::info!("platform: the battery settings screen is opening");
            true
        }
        Ok(false) => {
            log::warn!("platform: no activity took the battery settings intent");
            false
        }
        Err(e) => {
            log::error!("platform: couldn't open the battery settings screen: {e:#}");
            false
        }
    }
}

/// Task 23: opens the sign-in WebView (`LoginActivity`), from the Application context, so
/// it needs a task of its own like the battery screens. Returns whether an activity took
/// the intent. Called from a tap, never per frame (02 §4).
pub fn open_login() -> bool {
    let opened = with_app(|env, app| {
        let result = env.call_static_method(
            jni::jni_str!("io/bestrs/Platform"),
            jni::jni_str!("openLogin"),
            jni::jni_sig!("(Landroid/content/Context;)Z"),
            &[JValue::from(app)],
        )?;
        result.z()
    });
    match opened {
        Ok(true) => {
            log::info!("login: the sign-in window is opening");
            true
        }
        Ok(false) => {
            log::warn!("login: no activity took the sign-in intent");
            false
        }
        Err(e) => {
            log::error!("login: couldn't open the sign-in window: {e:#}");
            false
        }
    }
}

/// Task 23: clears the sign-in WebView's Google cookies (D10's trap). The WebView's jar is
/// separate from the app's session; a stale one would send the next sign-in straight back
/// into the account just signed out of. Kotlin owns the jar, so this only asks it to
/// forget Google's cookies, best effort: a phone with no WebView provider is a reason for
/// the next sign-in to be less convenient, not for signing out to fail. Called from a tap,
/// never per frame (02 §4).
pub fn clear_login_cookies() {
    let cleared = with_app(|env, app| -> Result<(), jni::errors::Error> {
        env.call_static_method(
            jni::jni_str!("io/bestrs/SessionStore"),
            jni::jni_str!("clearGoogleCookies"),
            jni::jni_sig!("(Landroid/content/Context;)V"),
            &[JValue::from(app)],
        )?;
        Ok(())
    });
    if let Err(e) = cleared {
        log::warn!("login: couldn't clear the browser cookies: {e:#}");
    }
}

/// Task 24: opens the system file picker (Storage Access Framework) to write a copy of a
/// downloaded file wherever the user chooses. Android has no shared, permission-free
/// downloads folder (D9), so export is a user-initiated copy through `ExportActivity`,
/// which does the writing in Kotlin. Returns whether the picker opened. One call per tap,
/// never per frame (02 §4); no storage permission is involved.
pub fn export_file(path: &Path) -> bool {
    let opened = with_app(|env, app| {
        let file = env.new_string(path.display().to_string())?;
        let result = env.call_static_method(
            jni::jni_str!("io/bestrs/Platform"),
            jni::jni_str!("openExport"),
            jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Z"),
            &[JValue::from(app), JValue::from(&file)],
        )?;
        result.z()
    });
    match opened {
        Ok(true) => {
            log::info!("downloads: the export picker is opening for {}", path.display());
            true
        }
        Ok(false) => {
            log::warn!("downloads: no activity took the export picker");
            false
        }
        Err(e) => {
            log::error!("downloads: couldn't open the export picker: {e:#}");
            false
        }
    }
}

/// Task 25: opens the system file picker (Storage Access Framework) for the audio files
/// to upload (`UploadActivity`). The picked `content://` URIs are copied into the app's
/// cache by Kotlin, because Rust reads real paths and a content URI is not one; the paths
/// come back over JNI as one state event (`UploadBridge.nativeFiles`), never per frame
/// (02 §4). Returns whether the picker opened; no storage permission is involved (D9).
pub fn open_upload() -> bool {
    let opened = with_app(|env, app| {
        let result = env.call_static_method(
            jni::jni_str!("io/bestrs/Platform"),
            jni::jni_str!("openUpload"),
            jni::jni_sig!("(Landroid/content/Context;)Z"),
            &[JValue::from(app)],
        )?;
        result.z()
    });
    match opened {
        Ok(true) => {
            log::info!("uploads: the file picker is opening");
            true
        }
        Ok(false) => {
            log::warn!("uploads: no activity took the file picker");
            false
        }
        Err(e) => {
            log::error!("uploads: couldn't open the file picker: {e:#}");
            false
        }
    }
}

/// Task 25: whether podcasts are shown (Settings › Playback › Show podcasts) reaches the
/// parsers, which drop shows and episodes wherever YouTube Music lists them. Applied once
/// at startup — before the controller's first Home request — and on the toggle; a global
/// atomic, so it costs nothing per frame (02 §4).
pub fn set_podcasts(on: bool) {
    crate::ytm::set_podcasts(on);
}

/// The UI configuration the tokens need (task 08): whether the system is in night mode
/// and the user's text scale, read once over JNI at startup like the folders (02 §5).
/// No JNI per frame and no read per theme switch (02 §4): the mode is the one the
/// system had at launch, and a later change applies from the next start, as on the
/// desktop. A failed read is logged, not fatal: the app starts light, at scale 1.
pub fn ui_configuration() -> (bool, f32) {
    let read = with_app(|env, app| {
        let resources = env
            .call_method(app, jni::jni_str!("getResources"), jni::jni_sig!("()Landroid/content/res/Resources;"), &[])?
            .l()?;
        let config = env
            .call_method(&resources, jni::jni_str!("getConfiguration"), jni::jni_sig!("()Landroid/content/res/Configuration;"), &[])?
            .l()?;
        let ui_mode = env.get_field(&config, jni::jni_str!("uiMode"), jni::jni_sig!("I"))?.i()?;
        let font_scale = env.get_field(&config, jni::jni_str!("fontScale"), jni::jni_sig!("F"))?.f()?;
        Ok((ui_mode, font_scale))
    });
    match read {
        Ok((ui_mode, font_scale)) => {
            // UI_MODE_NIGHT_MASK is 0x30 and UI_MODE_NIGHT_YES is 0x20
            // (android.content.res.Configuration).
            let dark = ui_mode & 0x30 == 0x20;
            log::info!("platform: night mode {}, fontScale {font_scale}", if dark { "yes" } else { "no" });
            (dark, if font_scale > 0.0 { font_scale } else { 1.0 })
        }
        Err(e) => {
            log::error!("platform: reading the UI configuration over JNI failed: {e:#}");
            (false, 1.0)
        }
    }
}

/// The panel's highest supported refresh rate (D5, 07 §4.2): read once at startup over JNI,
/// never guessed. The reference `garnet` panel reports 120; a 60 Hz phone reports 60 and the
/// app runs at 60 without pretending otherwise. A failed read leaves 60 Hz.
pub fn panel_refresh_rate() -> f32 {
    let read = with_app(|env, app| {
        let kind = env.new_string("window")?;
        let wm = env
            .call_method(app, jni::jni_str!("getSystemService"), jni::jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"), &[JValue::from(&kind)])?
            .l()?;
        if wm.as_raw().is_null() {
            return Ok(0.0f32);
        }
        let display = env
            .call_method(&wm, jni::jni_str!("getDefaultDisplay"), jni::jni_sig!("()Landroid/view/Display;"), &[])?
            .l()?;
        if display.as_raw().is_null() {
            return Ok(0.0f32);
        }
        let modes = env
            .call_method(&display, jni::jni_str!("getSupportedModes"), jni::jni_sig!("()[Landroid/view/Display$Mode;"), &[])?
            .l()?;
        if modes.as_raw().is_null() {
            return Ok(0.0f32);
        }
        let modes = env.cast_local::<JObjectArray>(modes)?;
        let mut max = 0.0f32;
        for i in 0..modes.len(env)? {
            let mode = modes.get_element(env, i)?;
            if mode.as_raw().is_null() {
                continue;
            }
            let hz = env.call_method(&mode, jni::jni_str!("getRefreshRate"), jni::jni_sig!("()F"), &[])?.f()?;
            if hz > max {
                max = hz;
            }
        }
        Ok(max)
    });
    match read {
        Ok(hz) if hz >= 1.0 => {
            log::info!("platform: the panel's highest refresh rate is {hz} Hz");
            hz
        }
        Ok(_) => {
            log::warn!("platform: the display reported no usable refresh rate; using 60 Hz");
            60.0
        }
        Err(e) => {
            log::warn!("platform: couldn't read the panel refresh rate over JNI: {e:#}");
            60.0
        }
    }
}
