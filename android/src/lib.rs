//! Android entry point for BestRS.
//!
//! This crate holds only the Android-specific shell: `android_main` and, from here on,
//! the JNI exports of the contract in 02 §4 as their tasks land. The product logic
//! lives in the shared `ytm_rs` library, which this crate links (task 03 wired the
//! platform paths through it). The screen is still the task 00 smoke one, with task 05's
//! share-log button on it.
#![cfg(target_os = "android")]

slint::include_modules!();

#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    // Logs first, so that everything below reaches logcat under the `bestrs` tag
    // (`adb logcat -s bestrs`) and, once the folders are known, the file in filesDir/logs
    // (02 §8, §11). The file can only be opened after the folders are read, so the logger
    // comes in two steps; the folder lines themselves are logcat-only.
    ytm_rs::android::diagnostics::init();

    // android-activity initializes ndk-context with the JavaVM and the Application
    // context before it calls android_main. Calling
    // `ndk_context::initialize_android_context` here would assert because it is already
    // set; cpal/AAudio and the JNI helpers can use it from this point on.

    // The app's folders, before anything can want a path (02 §5). A failure here is
    // logged, not fatal: the app stays up and each write that needs a folder fails
    // where it happens, with the reason in the log.
    ytm_rs::android::platform::init();

    // Now that filesDir is known: the rotating log file, the panic hook, and the line
    // that says which file this run writes to.
    ytm_rs::android::diagnostics::attach_file();

    // Task 06: the audio engine. Spawned before the Slint loop, so the device is open by
    // the time anything can ask to play and an engine error is already in the log. Debug
    // builds then play a synthesized tone through the real engine path (device open,
    // volume, pause/resume, position) — the on-device proof for this task while the
    // stream resolver that plays real songs is still task 18.
    let _audio = ytm_rs::android::platform::start_audio();
    #[cfg(debug_assertions)]
    ytm_rs::android::platform::audio_self_check(_audio);

    // Task 07: the network. The proxy setting is settled first (always direct on Android:
    // there is no proxy screen, and the system one doesn't reach rustls), then the
    // watcher that says whether the phone is online, then the runtime every request runs
    // on. The controller (task 11) takes the backend from `start_backend`; until then its
    // answers are logged, which is the on-device proof for this task.
    ytm_rs::android::platform::start_network();
    if let Some(_backend) = ytm_rs::android::platform::start_backend(_audio) {
        // Only when `adb shell run-as io.bestrs touch files/network-self-check` asked:
        // one Home request through the real wait-and-retry path, from start to end
        // (`adb logcat -s bestrs`). Debug builds only, never in release.
        #[cfg(debug_assertions)]
        ytm_rs::android::platform::network_self_check(_backend);
    }

    // Task 04's on-device proof, until login (task 23) gives the vault a real user:
    // plants, reads back, then deletes a probe secret, so `adb logcat -s bestrs` and
    // `run-as io.bestrs ls -l no_backup/session` show the file-backed session working.
    // Compiled into debug builds only; release never carries it.
    #[cfg(debug_assertions)]
    ytm_rs::android::platform::vault_self_check();

    // Task 05's proof that a panic leaves a file behind: only when the marker exists, so
    // a normal launch is never killed. Debug builds only (see the function).
    #[cfg(debug_assertions)]
    ytm_rs::android::diagnostics::debug_panic_check();

    if let Err(error) = slint::android::init(app) {
        log::error!("Slint Android backend failed: {error}");
        return;
    }

    let window = match MainWindow::new() {
        Ok(window) => window,
        Err(error) => {
            log::error!("could not create the Slint window: {error}");
            return;
        }
    };
    // The button's text is the app's own string, so it comes from tr! in the shared
    // library rather than from a literal here (CONTRIBUTING: text goes through locales).
    window.set_share_log_label(ytm_rs::android::diagnostics::share_label().into());
    window.on_share_log(ytm_rs::android::diagnostics::share_log);
    if let Err(error) = window.run() {
        log::error!("Slint event loop failed: {error}");
    }
}
