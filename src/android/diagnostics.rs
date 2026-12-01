//! Logs and diagnostics: what the app says about itself, and what it leaves behind when it
//! dies (02 §8, §11; task 05).
//!
//! One `log` logger, three destinations:
//!
//! - **logcat**, under the tag `bestrs`: `adb logcat -s bestrs` is the live view.
//! - **a file** in `filesDir/logs`, size-rotated, because logcat's ring buffer is small and
//!   on some ROMs a startup scrolls out in under a minute. The file is what the "share log"
//!   button hands to the user's mail or chat app; nothing is uploaded by us.
//! - **panic files**, one per panic, written by the hook here instead of by the logger: a
//!   panic raised while the log's lock is held must not try to take that lock again.
//!
//! The only JNI is the share sheet, and it runs on a tap, never per frame (02 §4).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use log::{LevelFilter, Log, Metadata, Record};

use super::platform;

/// The logcat tag. `adb logcat -s bestrs` is the documented way in (05 §5).
const TAG: &str = "bestrs";
/// This run's log, and the one before it once it rotates.
const LOG_FILE: &str = "bestrs.log";
const PREV_FILE: &str = "bestrs.prev.log";
/// One file per level of rotation: two files, so the folder never passes ~2 MiB, and the
/// run that broke is still there to read.
const MAX_BYTES: u64 = 1 << 20;
/// How many panic files are kept. Each is a few KiB; ten cover a session that crashes on
/// everything the user tried, without letting a crash loop fill the disk.
const PANICS_KEPT: usize = 10;
/// What this build logs: everything the app and its dependencies say at Info and above.
/// Debug and Trace stay out of the file: the budget is for a report, not a trace.
const LEVEL: LevelFilter = LevelFilter::Info;

/// The console half, installed before anything that could log (that is, first thing in
/// `android_main`): the app's folders are not known yet, so there is no file to open.
pub fn init() {
    let _ = CONSOLE.set(android_logger::AndroidLogger::new(
        android_logger::Config::default().with_max_level(LEVEL).with_tag(TAG),
    ));
    if log::set_logger(&LOGGER).is_err() {
        // Another logger was installed first (a harness); `log` keeps that one and the
        // app still runs, only without our file.
        return;
    }
    log::set_max_level(LEVEL);
}

/// The file half, once `filesDir` is known (`platform::init` runs between the two). Opens
/// the log, installs the panic hook, and writes the line that says where this run went.
pub fn attach_file() {
    // The query can have failed (or `platform::init` not have run): `data_dir` is then
    // empty and `logs_dir` would be a relative path, which on Android means the
    // read-only root. Say so and stay on logcat rather than write somewhere wrong.
    if platform::data_dir().as_os_str().is_empty() {
        log::warn!("diagnostics: no filesDir, this run is on logcat only");
        return;
    }
    let dir = platform::logs_dir();
    // The hook is installed even if the file can't be opened: its stderr line still shows
    // up in logcat under RustStdoutStderr.
    install_panic_hook(dir.clone());
    match FileSink::open(&dir) {
        Ok(sink) => {
            if let Ok(mut slot) = LOG.lock() {
                *slot = Some(sink);
            }
            // Where this launch went, and where a report goes: the file is appended to
            // across launches, so each one leaves this line behind as its separator.
            log::info!(
                "diagnostics: BestRS {} · files {} · cache {}",
                env!("CARGO_PKG_VERSION"),
                platform::data_dir().display(),
                platform::cache_dir().display()
            );
            log::info!(
                "diagnostics: log {} ({} KiB a file, rotates to {}; panics to panic-<secs>.txt)",
                dir.join(LOG_FILE).display(),
                MAX_BYTES / 1024,
                PREV_FILE
            );
        }
        Err(e) => log::error!("diagnostics: couldn't open the log in {}: {e}", dir.display()),
    }
}

/// The label of the screen's share button, through `tr!` like every other string the app
/// shows, so it arrives translated once the languages catch up with the new id.
pub fn share_label() -> &'static str {
    crate::tr!("diagnostics-share-log")
}

/// Debug builds only, for task 05's proof on a phone with no root: creating
/// `filesDir/panic-self-check` (`adb shell run-as io.bestrs touch files/panic-self-check`)
/// makes the next launch panic on purpose, so the hook's file and its logcat line can be
/// seen for real. The marker is removed before the panic, so only that launch dies. It is
/// the same idea as task 04's vault probe: a debug build can be made to show its own
/// machinery. Release builds never compile this.
#[cfg(debug_assertions)]
pub fn debug_panic_check() {
    let marker = platform::data_dir().join("panic-self-check");
    if marker.exists() {
        let _ = std::fs::remove_file(&marker);
        panic!("diagnostics self check: the point is the panic file this leaves in filesDir/logs");
    }
}

/// Hands `filesDir/logs/bestrs.log` to the system share sheet: the user picks the app, and
/// that app alone gets a temporary read grant for that one file. Nothing leaves the device
/// on its own (02 §11). Called from the UI thread by a tap.
pub fn share_log() {
    match open_share_sheet() {
        Ok(true) => log::info!("diagnostics: the log went to the share sheet"),
        Ok(false) => log::warn!("diagnostics: nothing could take the log; is there a file?"),
        Err(e) => log::error!("diagnostics: couldn't open the share sheet: {e:?}"),
    }
}

fn open_share_sheet() -> Result<bool, jni::errors::Error> {
    let path = platform::logs_dir().join(LOG_FILE);
    let subject = crate::tr!("diagnostics-share-log");
    let title = crate::tr!("diagnostics-share-log-title");
    // From a Slint callback, so the UI thread: already attached to the JVM with the app's
    // class loader, which is what FindClass reads. A worker thread would have to load the
    // class through the Application's own loader instead (02 §13).
    platform::with_app(|env, app| {
        let path = env.new_string(path.display().to_string())?;
        let subject = env.new_string(subject)?;
        let title = env.new_string(title)?;
        let shared = env.call_static_method(
            jni::jni_str!("io/bestrs/LogSharing"),
            jni::jni_str!("share"),
            jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z"),
            &[jni::JValue::from(app), jni::JValue::from(&path), jni::JValue::from(&subject), jni::JValue::from(&title)],
        )?;
        shared.z()
    })
}

/// The `len` at which the sink stopped writing: the folder or the file went away under it,
/// and the console keeps the lines from there on.
const BROKEN: u64 = u64::MAX;

/// Appends to `filesDir/logs/bestrs.log`, moving it to `bestrs.prev.log` at [`MAX_BYTES`].
struct FileSink {
    dir: PathBuf,
    file: File,
    len: u64,
}

impl FileSink {
    fn open(dir: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let file = OpenOptions::new().create(true).append(true).open(dir.join(LOG_FILE))?;
        let len = file.metadata().map_or(0, |m| m.len());
        let mut sink = Self { dir: dir.to_path_buf(), file, len };
        // A run that died before it could rotate leaves a full file: roll it now, before
        // this run's first line, so the report starts at a launch.
        if sink.len >= MAX_BYTES {
            sink.rotate();
        }
        Ok(sink)
    }

    fn line(&mut self, record: &Record) {
        if self.len == BROKEN {
            return;
        }
        if self.len >= MAX_BYTES {
            self.rotate();
            if self.len == BROKEN {
                return;
            }
        }
        let line = format!(
            "{} {:5} {}: {}\n",
            crate::iso_utc(crate::unix_ms()),
            record.level(),
            record.target(),
            record.args()
        );
        match self.file.write_all(line.as_bytes()) {
            Ok(()) => self.len += line.len() as u64,
            // A full disk or a folder the system took away: stop touching the file rather
            // than fail on every line. logcat still has everything.
            Err(_) => self.len = BROKEN,
        }
    }

    /// Renames the log out of the way and starts a new one. Renaming an open file is fine
    /// here: this only ever runs on Android, where a rename does not need the handle shut.
    fn rotate(&mut self) {
        let _ = std::fs::remove_file(self.dir.join(PREV_FILE));
        if std::fs::rename(self.dir.join(LOG_FILE), self.dir.join(PREV_FILE)).is_err() {
            self.len = BROKEN;
            return;
        }
        match OpenOptions::new().create(true).append(true).open(self.dir.join(LOG_FILE)) {
            Ok(file) => {
                self.file = file;
                self.len = 0;
            }
            Err(_) => self.len = BROKEN,
        }
    }
}

/// One line to logcat and to the file, the same text in both: a report can be read beside
/// the `dumpsys` output it was taken with.
struct Logger;

static LOGGER: Logger = Logger;
static CONSOLE: OnceLock<android_logger::AndroidLogger> = OnceLock::new();
static LOG: Mutex<Option<FileSink>> = Mutex::new(None);

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level().to_level_filter() <= LEVEL
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        if let Some(console) = CONSOLE.get() {
            console.log(record);
        }
        if let Ok(mut slot) = LOG.lock()
            && let Some(sink) = slot.as_mut()
        {
            sink.line(record);
        }
    }

    fn flush(&self) {
        if let Ok(mut slot) = LOG.lock()
            && let Some(sink) = slot.as_mut()
        {
            let _ = sink.file.flush();
        }
    }
}

/// Writes each panic to `filesDir/logs/panic-<secs>.txt`, keeping the last
/// [`PANICS_KEPT`], then lets the default hook print to stderr (`RustStdoutStderr` in
/// logcat). Deliberately not through [`Logger`]: a panic raised while the log's lock is
/// held would deadlock the hook against it, and a hook that hangs turns a crash into a
/// frozen app.
fn install_panic_hook(dir: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let file = dir.join(format!("panic-{}.txt", crate::unix_secs()));
        // No backtrace: a cdylib only carries its exported names in the dynamic symbol
        // table, so on the phone every frame of one prints `<unknown>` — thirty lines of
        // noise in a file the user is about to mail. The location and the message below
        // are what names the bug.
        let body = format!(
            "BestRS {} · {} · thread '{}'\n{info}\n",
            env!("CARGO_PKG_VERSION"),
            crate::iso_utc(crate::unix_ms()),
            std::thread::current().name().unwrap_or("<unnamed>")
        );
        match OpenOptions::new().create(true).append(true).open(&file).and_then(|mut f| f.write_all(body.as_bytes())) {
            Ok(()) => eprintln!("bestrs: panic written to {}", file.display()),
            Err(e) => eprintln!("bestrs: couldn't write {}: {e}", file.display()),
        }
        prune_panics(&dir);
        previous(info);
    }));
}

/// Drops the oldest panic files past [`PANICS_KEPT`]. `panic-<secs>.txt` sorts oldest
/// first for any date this app will see.
fn prune_panics(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut panics: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("panic-") && n.ends_with(".txt"))
        })
        .collect();
    if panics.len() <= PANICS_KEPT {
        return;
    }
    panics.sort();
    for old in &panics[..panics.len() - PANICS_KEPT] {
        let _ = std::fs::remove_file(old);
    }
}
