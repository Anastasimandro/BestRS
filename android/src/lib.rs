//! Android entry point for BestRS.
//!
//! This crate holds only the Android-specific shell: `android_main` and, from here on,
//! the JNI exports of the contract in 02 §4 as their tasks land. The product logic
//! lives in the shared `ytm_rs` library, which this crate links (task 03 wired the
//! platform paths through it). The screen is still the task 00 smoke one.
#![cfg(target_os = "android")]

slint::include_modules!();

#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("bestrs"),
    );

    // android-activity initializes ndk-context with the JavaVM and the Application
    // context before it calls android_main. Calling
    // `ndk_context::initialize_android_context` here would assert because it is already
    // set; cpal/AAudio and the JNI helpers can use it from this point on.

    // The app's folders, before anything can want a path (02 §5). A failure here is
    // logged, not fatal: the app stays up and each write that needs a folder fails
    // where it happens, with the reason in the log.
    ytm_rs::android::platform::init();

    // Task 04's on-device proof, until login (task 23) gives the vault a real user:
    // plants, reads back, then deletes a probe secret, so `adb logcat -s bestrs` and
    // `run-as io.bestrs ls -l no_backup/session` show the file-backed session working.
    // Compiled into debug builds only; release never carries it.
    #[cfg(debug_assertions)]
    ytm_rs::android::platform::vault_self_check();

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
    if let Err(error) = window.run() {
        log::error!("Slint event loop failed: {error}");
    }
}
