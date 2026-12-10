//! The Android media session bridge (task 22): the command queue Kotlin's notification,
//! lock screen, headset and Bluetooth controls push into, and the publisher that tells
//! Kotlin what is playing.
//!
//! Kotlin owns the `Service`, the framework `MediaSession` and the `MediaStyle`
//! notification (D11), because those are Android platform objects. Rust owns the queue,
//! the audio device and the truth about playback. The two meet here:
//!
//! - Kotlin → Rust is a state event, never a query (02 §4): `nativePlay`, `nativePause`,
//!   `nativeNext`, `nativePrevious`, `nativeSeek`, `nativeSetVolume`, `nativeAudioFocus`,
//!   `nativeResume` and `nativeSuspend` push a [`Command`] into one mutex-guarded queue.
//!   The UI thread drains it at the start of each frame; the queue is the only thread
//!   hop, so the controller stays single-threaded (`Rc`/`RefCell`).
//! - Rust → Kotlin is [`Publisher`]'s doing: it compares the last published snapshot with
//!   the current one and returns only what changed. The cdylib turns those
//!   [`Update`]s into `playback-` calls on `io.bestrs.MediaSessionController`. Nothing is
//!   sent per frame; position is interpolated in Kotlin from the last
//!   `onPlaybackState`, exactly as 02 §4 requires.
//!
//! This module is pure Rust apart from the small JNI section at the bottom, so the
//! command queue and the publisher are compiled for the host and tested in the normal
//! suite (02 §12).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

/// `android.media.session.PlaybackState`'s values, so Kotlin needs no translation table.
pub const STATE_STOPPED: i32 = 1;
pub const STATE_PAUSED: i32 = 2;
pub const STATE_PLAYING: i32 = 3;

/// While playing, the engine's position advances by itself. A jump further than this is
/// a seek (or a new track), which is the one position update Kotlin cannot interpolate.
const SEEK_TOLERANCE_MS: u64 = 1200;

/// What the audio focus listener in Kotlin reports (02 §7). The four are Android's own
/// `AudioManager.AUDIOFOCUS_*` values, so the service passes them through unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Loss,
    Transient,
    Duck,
    Gain,
}

impl Focus {
    pub fn from_android_change(change: i32) -> Option<Self> {
        match change {
            -3 => Some(Self::Duck),
            -2 => Some(Self::Transient),
            -1 => Some(Self::Loss),
            1 => Some(Self::Gain),
            _ => None,
        }
    }
}

/// One state event from Kotlin. `SetVolume` carries the app's own volume (0..1), not the
/// speaker's: the hardware volume keys move the system stream before this ever runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Play,
    Pause,
    Next,
    Previous,
    Seek(u64),
    SetVolume(f32),
    Focus(Focus),
    /// The Activity is visible again; the audio never stopped (02 §5).
    ActivityResumed,
    /// The Activity went away; the service keeps playing.
    ActivitySuspended,
}

static COMMANDS: Mutex<VecDeque<Command>> = Mutex::new(VecDeque::new());
/// Set by `nativeInit` once the service has created its `MediaSession`; until then the
/// publisher must not call Kotlin (there is no notification to update yet).
static READY: AtomicBool = AtomicBool::new(false);
/// Whether `android_main` is running in this process. `nativeInit` returns it: a service
/// the system restarted on its own comes back in a process with no Rust player, and must
/// stop instead of showing a notification nothing can update.
static APP_RUNNING: AtomicBool = AtomicBool::new(false);
/// Bumped whenever a (re)created service says it is ready, so the publisher resends the
/// full snapshot to an instance that just appeared and knows nothing (02 §4: no query).
static EPOCH: AtomicU64 = AtomicU64::new(0);

/// Queues one Kotlin state event. Called from the JNI entry points, on whatever thread
/// Kotlin runs them on; never blocks on the UI thread's borrowing.
pub fn push(command: Command) {
    COMMANDS.lock().unwrap().push_back(command);
}

/// Everything queued since the last frame. The controller runs the commands on the UI
/// thread, in order.
pub fn take_commands() -> Vec<Command> {
    let mut queue = COMMANDS.lock().unwrap();
    std::mem::take(&mut *queue).into()
}

/// The service exists and its session is ready to receive metadata. A restarted service
/// bumps the epoch so the next frame sends it the whole snapshot again.
pub fn set_ready() {
    READY.store(true, Ordering::Relaxed);
    EPOCH.fetch_add(1, Ordering::Relaxed);
    log::info!("media: the playback service is ready");
}

pub fn ready() -> bool {
    READY.load(Ordering::Relaxed)
}

/// Whether `android_main` has run in this process; the service's `nativeInit` returns it
/// so a sticky restart with no player can shut itself down.
pub fn app_running() -> bool {
    APP_RUNNING.load(Ordering::Relaxed)
}

/// The current song, in the shape the notification needs. `id` is only for change
/// detection; `art` is the artwork file already downloaded by the image pipeline (task
/// 11), or `None` while it is still on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art: Option<PathBuf>,
    pub duration_ms: u64,
}

/// One frame's truth about playback. Built on the UI thread from the controller and the
/// engine's atomics; no network, no JNI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub track: Option<Track>,
    pub playing: bool,
    pub position_ms: u64,
    pub index: usize,
    pub len: usize,
}

/// What changed since the last published snapshot.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Track(Option<Track>),
    State { state: i32, position_ms: u64 },
    Queue { size: i32, index: i32 },
}

/// Turns frame snapshots into the minimum set of Kotlin calls (02 §4: no per-frame JNI).
///
/// It stays silent until playback first actually starts, so a restored queue does not
/// put a notification on screen at launch. From then on it follows play/pause, seeks,
/// track changes and queue moves; position between those is Kotlin's
/// `SystemClock.elapsedRealtime()` interpolation.
#[derive(Debug, Default)]
pub struct Publisher {
    armed: bool,
    epoch: u64,
    last_track: Option<Track>,
    last_playing: Option<bool>,
    last_position: u64,
    last_sent_at: Duration,
    last_queue: Option<(usize, usize)>,
}

impl Publisher {
    pub fn new() -> Self {
        Self::default()
    }

    /// `now` is the caller's monotonic clock; tests pass a plain `Duration` so the
    /// interpolation window can be checked without sleeping.
    pub fn update(&mut self, snapshot: &Snapshot, now: Duration) -> Vec<Update> {
        // A service that just (re)appeared knows nothing; forget what was sent so this
        // frame rebuilds its metadata, state and queue. A plain no-op on the first frame.
        let epoch = EPOCH.load(Ordering::Relaxed);
        if epoch != self.epoch {
            self.epoch = epoch;
            self.last_track = None;
            self.last_playing = None;
            self.last_queue = None;
        }

        if !self.armed && !snapshot.playing {
            return Vec::new();
        }
        self.armed = true;

        let mut updates = Vec::new();

        if self.last_track.as_ref() != snapshot.track.as_ref() {
            self.last_track = snapshot.track.clone();
            updates.push(Update::Track(snapshot.track.clone()));
        }

        let state = if snapshot.playing {
            STATE_PLAYING
        } else if snapshot.track.is_some() {
            STATE_PAUSED
        } else {
            STATE_STOPPED
        };
        let elapsed = if self.last_playing == Some(true) {
            now.saturating_sub(self.last_sent_at).as_millis() as u64
        } else {
            0
        };
        let expected = self.last_position.saturating_add(elapsed);
        // While playing, the position advances by itself, so only a real jump is a seek.
        // While paused it cannot move: any change is one, however small.
        let tolerance = if snapshot.playing { SEEK_TOLERANCE_MS } else { 0 };
        let jumped = snapshot.position_ms.abs_diff(expected) > tolerance;
        if self.last_playing != Some(snapshot.playing) || jumped {
            self.last_playing = Some(snapshot.playing);
            self.last_position = snapshot.position_ms;
            self.last_sent_at = now;
            updates.push(Update::State {
                state,
                position_ms: snapshot.position_ms,
            });
        }

        let queue = (snapshot.len, snapshot.index);
        if self.last_queue != Some(queue) {
            self.last_queue = Some(queue);
            updates.push(Update::Queue {
                size: snapshot.len as i32,
                index: snapshot.index as i32,
            });
        }

        updates
    }
}

// ------------------------------------------------------------------- Rust → Kotlin

/// Starts the foreground service that owns the `MediaSession` and its notification. The
/// service calls `nativeInit` once it is created, which is what opens the publisher.
///
/// Called once from `android_main`, after the folders are known and before the window
/// runs. Starting a background service from the foreground Activity's process is allowed;
/// the service only goes foreground itself when playback begins.
#[cfg(target_os = "android")]
pub fn start_service() {
    // Set before the service is created: its `nativeInit` uses this to tell a first
    // launch (keep running) from a sticky restart of a dead process (stop).
    APP_RUNNING.store(true, Ordering::Relaxed);
    let applied = crate::android::platform::with_app(|env, app| {
        let class = media_class(env, app)?;
        env.call_static_method(
            &class,
            jni::jni_str!("startSession"),
            jni::jni_sig!("(Landroid/content/Context;)V"),
            &[jni::JValue::from(app)],
        )?;
        Ok(())
    });
    match applied {
        Ok(()) => log::info!("media: asked Kotlin for the playback service"),
        Err(e) => log::warn!("media: couldn't start the playback service: {e:#}"),
    }
}

/// Sends one change to `io.bestrs.MediaSessionController`. Only metadata/state events
/// leave here, never a query (02 §4).
#[cfg(target_os = "android")]
pub fn dispatch(update: &Update) {
    let applied = crate::android::platform::with_app(|env, app| {
        let class = media_class(env, app)?;
        match update {
            Update::Track(track) => {
                let (title, artist, album, art, duration) = match track {
                    Some(track) => (
                        track.title.as_str(),
                        track.artist.as_str(),
                        track.album.as_str(),
                        track
                            .art
                            .as_ref()
                            .map_or_else(String::new, |path| path.to_string_lossy().into_owned()),
                        track.duration_ms as i64,
                    ),
                    None => ("", "", "", String::new(), 0),
                };
                let title = env.new_string(title)?;
                let artist = env.new_string(artist)?;
                let album = env.new_string(album)?;
                let art = env.new_string(&art)?;
                env.call_static_method(
                    &class,
                    jni::jni_str!("onTrackChanged"),
                    jni::jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;J)V"),
                    &[
                        jni::JValue::from(&title),
                        jni::JValue::from(&artist),
                        jni::JValue::from(&album),
                        jni::JValue::from(&art),
                        jni::JValue::Long(duration),
                    ],
                )?;
            }
            Update::State { state, position_ms } => {
                env.call_static_method(
                    &class,
                    jni::jni_str!("onPlaybackState"),
                    jni::jni_sig!("(IJ)V"),
                    &[jni::JValue::Int(*state), jni::JValue::Long(*position_ms as i64)],
                )?;
            }
            Update::Queue { size, index } => {
                env.call_static_method(
                    &class,
                    jni::jni_str!("onQueueChanged"),
                    jni::jni_sig!("(II)V"),
                    &[jni::JValue::Int(*size), jni::JValue::Int(*index)],
                )?;
            }
        }
        Ok(())
    });
    if let Err(e) = applied {
        log::warn!("media: couldn't reach the playback service: {e:#}");
    }
}

/// A recoverable playback failure, for the notification's own log line (the snackbar
/// already shows it in the UI).
#[cfg(target_os = "android")]
pub fn on_error(message: &str) {
    let message = message.to_owned();
    let applied = crate::android::platform::with_app(|env, app| {
        let class = media_class(env, app)?;
        let message = env.new_string(&message)?;
        env.call_static_method(
            &class,
            jni::jni_str!("onError"),
            jni::jni_sig!("(Ljava/lang/String;)V"),
            &[jni::JValue::from(&message)],
        )?;
        Ok(())
    });
    if let Err(e) = applied {
        log::warn!("media: couldn't report an error to the service: {e:#}");
    }
}

/// The account's session stopped working. The service has no user-facing sign-in surface
/// of its own, so this only records it; Settings and the snackbar do the rest.
#[cfg(target_os = "android")]
pub fn on_session_expired() {
    let applied = crate::android::platform::with_app(|env, app| {
        let class = media_class(env, app)?;
        env.call_static_method(&class, jni::jni_str!("onSessionExpired"), jni::jni_sig!("()V"), &[])?;
        Ok(())
    });
    if let Err(e) = applied {
        log::warn!("media: couldn't report the expired session to the service: {e:#}");
    }
}

/// Resolves `io.bestrs.MediaSessionController` through the Application's own class loader,
/// the same way `potoken.rs` does (`FindClass` is unreliable off the UI thread).
#[cfg(target_os = "android")]
fn media_class<'local>(
    env: &mut jni::Env<'local>,
    app: &jni::objects::JObject<'_>,
) -> Result<jni::objects::JClass<'local>, jni::errors::Error> {
    let loader = env
        .call_method(app, jni::jni_str!("getClassLoader"), jni::jni_sig!("()Ljava/lang/ClassLoader;"), &[])?
        .l()?;
    let loader = env.cast_local::<jni::objects::JClassLoader>(loader)?;
    jni::refs::LoaderContext::Loader(&loader).load_class(env, jni::jni_str!("io.bestrs.MediaSessionController"), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, art: Option<&str>) -> Track {
        Track {
            id: id.into(),
            title: format!("Song {id}"),
            artist: "Artist".into(),
            album: "Album".into(),
            art: art.map(PathBuf::from),
            duration_ms: 180_000,
        }
    }

    fn snapshot(track: Option<Track>, playing: bool, position_ms: u64, index: usize, len: usize) -> Snapshot {
        Snapshot { track, playing, position_ms, index, len }
    }

    #[test]
    fn a_restored_queue_puts_nothing_on_screen() {
        let mut publisher = Publisher::new();
        let restored = snapshot(Some(track("a", None)), false, 42_000, 0, 3);
        assert!(publisher.update(&restored, Duration::ZERO).is_empty(), "paused at launch is not a playback yet");
    }

    #[test]
    fn playback_start_publishes_track_state_and_queue_once() {
        let mut publisher = Publisher::new();
        let playing = snapshot(Some(track("a", None)), true, 0, 0, 3);
        let first = publisher.update(&playing, Duration::from_secs(1));
        assert_eq!(first.len(), 3, "track, state and queue");
        assert!(matches!(&first[0], Update::Track(Some(t)) if t.id == "a"));
        assert!(matches!(first[1], Update::State { state: STATE_PLAYING, position_ms: 0 }));
        assert!(matches!(first[2], Update::Queue { size: 3, index: 0 }));

        // The next frame moved three hundred milliseconds: Kotlin interpolates, no call.
        let later = snapshot(Some(track("a", None)), true, 300, 0, 3);
        assert!(publisher.update(&later, Duration::from_millis(1300)).is_empty());
    }

    #[test]
    fn play_pause_is_a_state_event() {
        let mut publisher = Publisher::new();
        let _ = publisher.update(&snapshot(Some(track("a", None)), true, 0, 0, 1), Duration::from_secs(1));
        let paused = snapshot(Some(track("a", None)), false, 4_000, 0, 1);
        let updates = publisher.update(&paused, Duration::from_secs(5));
        assert_eq!(updates, vec![Update::State { state: STATE_PAUSED, position_ms: 4_000 }]);
    }

    #[test]
    fn a_seek_is_a_state_event_even_when_playing_does_not_change() {
        let mut publisher = Publisher::new();
        let _ = publisher.update(&snapshot(Some(track("a", None)), true, 0, 0, 1), Duration::from_secs(1));
        let sought = snapshot(Some(track("a", None)), true, 90_000, 0, 1);
        let updates = publisher.update(&sought, Duration::from_millis(1500));
        assert_eq!(updates, vec![Update::State { state: STATE_PLAYING, position_ms: 90_000 }]);
    }

    #[test]
    fn a_new_track_and_its_artwork_are_published() {
        let mut publisher = Publisher::new();
        let _ = publisher.update(&snapshot(Some(track("a", None)), true, 0, 0, 2), Duration::from_secs(1));
        // The stream moved on, and the image pipeline has the file by now.
        let next = snapshot(Some(track("b", Some("/cache/thumbs/1"))), true, 0, 1, 2);
        let updates = publisher.update(&next, Duration::from_secs(200));
        assert!(matches!(&updates[0], Update::Track(Some(t)) if t.id == "b" && t.art.is_some()));
        assert!(updates.contains(&Update::Queue { size: 2, index: 1 }));
        // The same track with the same file is not sent again.
        assert!(publisher.update(&next, Duration::from_secs(201)).is_empty());
    }

    #[test]
    fn a_finished_queue_closes_the_notification() {
        let mut publisher = Publisher::new();
        let _ = publisher.update(&snapshot(Some(track("a", None)), true, 0, 0, 1), Duration::from_secs(1));
        let empty = snapshot(None, false, 0, 0, 0);
        let updates = publisher.update(&empty, Duration::from_secs(200));
        assert_eq!(updates[0], Update::Track(None));
        assert!(updates.contains(&Update::State { state: STATE_STOPPED, position_ms: 0 }));
    }

    #[test]
    fn the_audio_focus_values_are_android_s() {
        assert_eq!(Focus::from_android_change(-3), Some(Focus::Duck));
        assert_eq!(Focus::from_android_change(-2), Some(Focus::Transient));
        assert_eq!(Focus::from_android_change(-1), Some(Focus::Loss));
        assert_eq!(Focus::from_android_change(1), Some(Focus::Gain));
        assert_eq!(Focus::from_android_change(0), None);
    }

    #[test]
    fn commands_wait_in_order_for_the_ui_thread() {
        push(Command::Play);
        push(Command::Seek(1_000));
        push(Command::Focus(Focus::Loss));
        assert_eq!(take_commands(), vec![Command::Play, Command::Seek(1_000), Command::Focus(Focus::Loss)]);
        assert!(take_commands().is_empty(), "the queue is drained, not replayed");
    }
}
