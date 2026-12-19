//! Android entry point for BestRS.
//!
//! This crate holds only the Android-specific shell: `android_main` and, from here on,
//! the JNI exports of the contract in 02 §4 as their tasks land. The product logic
//! lives in the shared `ytm_rs` library, which this crate links (task 03 wired the
//! platform paths through it). The screen is still the task 00 smoke one, with task 05's
//! share-log button on it.
#![cfg(target_os = "android")]

slint::include_modules!();

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use slint::{Model, ModelRc, SharedString, VecModel};

/// Task 23: the sign-in WebView (`LoginActivity`) hands the captured youtube.com cookies
/// here, read off the WebView's own jar. Kotlin sends the cookie header only; the backend
/// validates it and reads the account identity itself (`ytmapi::session_from_cookie`), so
/// this is a state event like the playback ones — not a query, and never per frame (02 §4,
/// §9). Declared as an instance native method on the Kotlin `object LoginBridge`
/// (`@JvmStatic` is deliberately not used: a Kotlin `object`'s native members are instance
/// methods, so the second argument is the receiver, a `JObject`).
#[unsafe(no_mangle)]
extern "system" fn Java_io_bestrs_LoginBridge_nativeCookie<'caller>(
    mut unowned: jni::EnvUnowned<'caller>,
    _this: jni::objects::JObject<'caller>,
    cookie: jni::objects::JString<'caller>,
) {
    unowned
        .with_env(|env| -> jni::errors::Result<()> {
            let cookie = cookie.mutf8_chars(env)?.to_string();
            ytm_rs::android::login::on_cookie(cookie);
            Ok(())
        })
        .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}

/// Task 25: the file picker hands the chosen audio files' paths here (one per line, as
/// `UploadActivity` copied them into the app's cache) and they become the one
/// `Req::Upload` the desktop's own "Upload music" sends. Like the sign-in cookie this is
/// a state event — once per pick, never per frame (02 §4) — and it runs on the picker's
/// worker thread, so it goes through the `Send` sink to the backend instead of touching
/// the controller's single-threaded state. Declared as an instance native method on the
/// Kotlin `object UploadBridge` (no `@JvmStatic`, like `LoginBridge`).
#[unsafe(no_mangle)]
extern "system" fn Java_io_bestrs_UploadBridge_nativeFiles<'caller>(
    mut unowned: jni::EnvUnowned<'caller>,
    _this: jni::objects::JObject<'caller>,
    files: jni::objects::JString<'caller>,
) {
    unowned
        .with_env(|env| -> jni::errors::Result<()> {
            let joined = files.mutf8_chars(env)?.to_string();
            ytm_rs::android::uploads::on_files(joined);
            Ok(())
        })
        .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}

/// Task 22: the Kotlin → Rust half of `02 §4`'s media contract. Each event only queues a
/// command; the UI thread runs it at the start of the next frame, so the controller keeps
/// its single-threaded `Rc`/`RefCell` state and no JNI call ever touches the queue or the
/// engine directly. `nativeInit` is the one that also marks the service ready. Declared as
/// instance native methods on the Kotlin `object MediaSessionController` (no `@JvmStatic`,
/// like `LoginBridge`).
#[unsafe(no_mangle)]
extern "system" fn Java_io_bestrs_MediaSessionController_nativeInit<'caller>(
    mut unowned: jni::EnvUnowned<'caller>,
    _this: jni::objects::JObject<'caller>,
    config: jni::objects::JString<'caller>,
) -> jni::sys::jboolean {
    unowned
        .with_env(|env| -> jni::errors::Result<jni::sys::jboolean> {
            // The config carries no state this task needs (paths, locale and theme are
            // already known to Rust); the call itself is what says the service and its
            // session exist, so metadata and states may now be published.
            let length = config.mutf8_chars(env)?.to_bytes().len();
            // A service the system restarted on its own runs in a process with no
            // `android_main`: there is no queue and no audio to control, so it stops
            // rather than leaving an empty notification on the lock screen.
            let running = ytm_rs::android::media::app_running();
            if running {
                ytm_rs::android::media::set_ready();
            }
            log::info!("media: the service initialised ({length} config bytes, player {})", if running { "present" } else { "absent" });
            Ok(running)
        })
        .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_bestrs_MediaSessionController_nativePlay<'caller>(
    mut unowned: jni::EnvUnowned<'caller>,
    _this: jni::objects::JObject<'caller>,
) {
    unowned.with_env(|_env| -> jni::errors::Result<()> {
        ytm_rs::android::media::push(ytm_rs::android::media::Command::Play);
        Ok(())
    }).resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_bestrs_MediaSessionController_nativePause<'caller>(
    mut unowned: jni::EnvUnowned<'caller>,
    _this: jni::objects::JObject<'caller>,
) {
    unowned.with_env(|_env| -> jni::errors::Result<()> {
        ytm_rs::android::media::push(ytm_rs::android::media::Command::Pause);
        Ok(())
    }).resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_bestrs_MediaSessionController_nativeNext<'caller>(
    mut unowned: jni::EnvUnowned<'caller>,
    _this: jni::objects::JObject<'caller>,
) {
    unowned.with_env(|_env| -> jni::errors::Result<()> {
        ytm_rs::android::media::push(ytm_rs::android::media::Command::Next);
        Ok(())
    }).resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_bestrs_MediaSessionController_nativePrevious<'caller>(
    mut unowned: jni::EnvUnowned<'caller>,
    _this: jni::objects::JObject<'caller>,
) {
    unowned.with_env(|_env| -> jni::errors::Result<()> {
        ytm_rs::android::media::push(ytm_rs::android::media::Command::Previous);
        Ok(())
    }).resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_bestrs_MediaSessionController_nativeSeek<'caller>(
    mut unowned: jni::EnvUnowned<'caller>,
    _this: jni::objects::JObject<'caller>,
    position_ms: jni::sys::jlong,
) {
    unowned.with_env(|_env| -> jni::errors::Result<()> {
        ytm_rs::android::media::push(ytm_rs::android::media::Command::Seek(position_ms.max(0) as u64));
        Ok(())
    }).resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_bestrs_MediaSessionController_nativeSetVolume<'caller>(
    mut unowned: jni::EnvUnowned<'caller>,
    _this: jni::objects::JObject<'caller>,
    volume: jni::sys::jfloat,
) {
    unowned.with_env(|_env| -> jni::errors::Result<()> {
        ytm_rs::android::media::push(ytm_rs::android::media::Command::SetVolume(volume));
        Ok(())
    }).resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_bestrs_MediaSessionController_nativeAudioFocus<'caller>(
    mut unowned: jni::EnvUnowned<'caller>,
    _this: jni::objects::JObject<'caller>,
    change: jni::sys::jint,
) {
    unowned.with_env(|_env| -> jni::errors::Result<()> {
        if let Some(focus) = ytm_rs::android::media::Focus::from_android_change(change) {
            ytm_rs::android::media::push(ytm_rs::android::media::Command::Focus(focus));
        }
        Ok(())
    }).resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_bestrs_MediaSessionController_nativeResume<'caller>(
    mut unowned: jni::EnvUnowned<'caller>,
    _this: jni::objects::JObject<'caller>,
) {
    unowned.with_env(|_env| -> jni::errors::Result<()> {
        ytm_rs::android::media::push(ytm_rs::android::media::Command::ActivityResumed);
        Ok(())
    }).resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_bestrs_MediaSessionController_nativeSuspend<'caller>(
    mut unowned: jni::EnvUnowned<'caller>,
    _this: jni::objects::JObject<'caller>,
) {
    unowned.with_env(|_env| -> jni::errors::Result<()> {
        ytm_rs::android::media::push(ytm_rs::android::media::Command::ActivitySuspended);
        Ok(())
    }).resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}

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

    // The settings are read as soon as filesDir is known, because one of them has to be
    // in effect before the controller exists: task 25's "Show podcasts" tells the
    // parsers to drop shows and episodes, and `Controller::new` asks for the first Home
    // feed the moment it is built. The theme needs the window (below) and applies this
    // same copy; nothing reads the file twice.
    let settings = Rc::new(RefCell::new(ytm_rs::android::settings::load(
        ytm_rs::android::platform::data_dir(),
    )));
    ytm_rs::android::platform::set_podcasts(settings.borrow().show_podcasts);

    // Task 22: the playback service and its framework MediaSession. Rust starts it now,
    // while the app is in the foreground and allowed to; the service stays a plain
    // background service until playback begins, then takes the notification and the
    // PARTIAL_WAKE_LOCK over. It calls `nativeInit` once its session exists.
    ytm_rs::android::media::start_service();

    // Now that filesDir is known: the rotating log file, the panic hook, and the line
    // that says which file this run writes to.
    ytm_rs::android::diagnostics::attach_file();

    // Task 06: the audio engine. Spawned before the Slint loop, so the device is open by
    // the time anything can ask to play and an engine error is already in the log. Debug
    // builds then play a synthesized tone through the real engine path (device open,
    // volume, pause/resume, position) — the on-device proof for this task while the
    // stream resolver that plays real songs is still task 18.
    let (audio, audio_events) = ytm_rs::android::platform::start_audio();
    // Task 18a: when `files/stream-self-check` exists, this launch proves the anonymous
    // resolver with a real song instead of task 06's tone; both drive the same player, so
    // only one runs at a time. The check removes the marker itself, so it runs once.
    #[cfg(debug_assertions)]
    let stream_self_check = ytm_rs::android::platform::stream_self_check_requested();
    // Task 18b: the same marker idea for the Rust QuickJS solver; it needs the backend,
    // so it runs below. Neither probe wants the task 06 tone at the same time.
    #[cfg(debug_assertions)]
    let jsc_self_check = ytm_rs::android::platform::jsc_self_check_requested();
    // Task 18b-ii: the BotGuard PO token probe. It needs neither the backend nor the audio
    // engine (the minter is a self-contained WebView), so the marker is consumed right here.
    #[cfg(debug_assertions)]
    let potoken_self_check = ytm_rs::android::platform::potoken_self_check_requested();
    // Task 18b-ii-b: the signed-stream probe needs the backend (and a signed-in account).
    #[cfg(debug_assertions)]
    let signed_stream_self_check = ytm_rs::android::platform::signed_stream_self_check_requested();
    #[cfg(debug_assertions)]
    if stream_self_check {
        log::info!("stream self-check: asked for by files/stream-self-check; skipping the task 06 tone");
    }
    #[cfg(debug_assertions)]
    if jsc_self_check {
        log::info!("jsc self-check: asked for by files/jsc-self-check; skipping the task 06 tone");
    }
    #[cfg(debug_assertions)]
    if potoken_self_check {
        log::info!("potoken self-check: asked for by files/potoken-self-check; skipping the task 06 tone");
    }
    #[cfg(debug_assertions)]
    if ytm_rs::android::platform::audio_self_check_requested()
        && !stream_self_check
        && !jsc_self_check && !potoken_self_check && !signed_stream_self_check {
        ytm_rs::android::platform::audio_self_check(&audio);
    }
    #[cfg(debug_assertions)]
    ytm_rs::android::platform::potoken_self_check();

    // Task 07: the network. The proxy setting is settled first (always direct on Android:
    // there is no proxy screen, and the system one doesn't reach rustls), then the
    // watcher that says whether the phone is online, then the runtime every request runs
    // on.
    ytm_rs::android::platform::start_network();
    // Task 11: the bridge. The backend hands its answers to the controller, which drains
    // them on the UI thread (02 §3); the image pipeline shares the same runtime. The
    // controller keeps the last backend handle, so the runtime lives as long as the
    // window does.
    let (controller, images) = match ytm_rs::android::platform::start_backend(&audio) {
        Some((backend, responses)) => {
            // Task 18a: the anonymous stream probe, once the backend that resolves and
            // buffers it exists. Debug builds only; release never compiles the function.
            #[cfg(debug_assertions)]
            if stream_self_check {
                ytm_rs::android::platform::stream_self_check(&backend, &audio);
            }
            // Task 18b: the solver probe, once the backend that owns it exists.
            #[cfg(debug_assertions)]
            if jsc_self_check {
                ytm_rs::android::platform::jsc_self_check(&backend);
            }
            // Task 18b-ii-b: the signed stream past 1 MiB, once the backend that resolves it
            // exists. Debug builds only; signed out, the probe just says so.
            #[cfg(debug_assertions)]
            if signed_stream_self_check {
                ytm_rs::android::platform::signed_stream_self_check(&backend);
            }
            // Only when `adb shell run-as io.bestrs touch files/network-self-check` asked:
            // one Home request through the real wait-and-retry path, from start to end
            // (`adb logcat -s bestrs`). Debug builds only, never in release.
            #[cfg(debug_assertions)]
            ytm_rs::android::platform::network_self_check(&backend);
            // Task 23: route the sign-in WebView's captured cookie into this backend.
            // The WebView runs in a separate Activity; when it finishes, its JNI callback
            // sends `Req::SetCookie` through this clone, which the controller drains on the
            // next frame. Not per frame: it runs once per sign-in.
            ytm_rs::android::login::install(std::sync::Arc::new({
                let backend = backend.clone();
                move |req| backend.request(req)
            }));
            // Task 25: the file picker's chosen files go to the same backend the same
            // way (a `Send` sink: the picker's worker thread sends, the backend's own
            // runtime uploads them file by file).
            ytm_rs::android::uploads::install(std::sync::Arc::new({
                let backend = backend.clone();
                move |req| backend.request(req)
            }));
            let images = Rc::new(ytm_rs::android::images::ImagePipeline::new(&backend));
            // Task 19: the playback state gets the engine (to install play generations and
            // pause/resume) and its event channel (to advance the queue when a song ends).
            let controller = Rc::new(ytm_rs::android::controller::Controller::new(
                backend,
                responses,
                audio.clone(),
                audio_events,
            ));
            (Some(controller), Some(images))
        }
        None => (None, None),
    };

    // Task 19's on-device proof, debug builds only: when `files/queue-self-check` exists,
    // this launch plants a synthetic queue (first run) or logs the one the last launch left
    // as restored and walks it (after a kill). See `Controller::debug_queue_probe`.
    #[cfg(debug_assertions)]
    if let Some(controller) = controller.as_ref() {
        controller.debug_queue_probe();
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

    // Task 21 / D5: Slint owns the `ANativeWindow` through android-activity, so the window
    // is handed to `frame_rate` when android-activity creates it and forgotten when it is
    // torn down (07 §4: Android gives an app 60 Hz until it asks). The panel's own rate is
    // read once here, before the loop, on the main thread (02 §4: never per frame).
    // The frame timer can stop firing when the Activity is stopped and resumed (a WebView
    // sign-in, the file picker): the Slint event loop keeps running — touches are still
    // processed — but the `slint::Timer` no longer wakes it, so the bridge stops draining
    // `Resp` and the open page freezes on its last frame. Found on `garnet` (2026-12-12):
    // after a live sign-in Settings stayed "Not signed in" until a relaunch, while the
    // backend was signed in. The timer is re-armed whenever the window is (re)created.
    let resume_timer: std::rc::Rc<std::cell::RefCell<Option<std::rc::Rc<slint::Timer>>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let resume_timer_for_listener = resume_timer.clone();
    let app_for_rate = app.clone();
    let rate_listener = move |event: &slint::android::android_activity::PollEvent| {
        use slint::android::android_activity::{MainEvent, PollEvent};
        let rearm = || {
            if let Some(timer) = resume_timer_for_listener.borrow().as_ref() {
                timer.restart();
                log::info!("lifecycle: the UI frame timer was re-armed after a resume");
            }
        };
        match event {
            PollEvent::Main(MainEvent::InitWindow { .. }) => {
                ytm_rs::android::frame_rate::set_window(app_for_rate.native_window());
                rearm();
            }
            // `Resume`/`InitWindow` both arrive on the way back from another Activity.
            PollEvent::Main(MainEvent::Resume { .. }) => rearm(),
            PollEvent::Main(MainEvent::TerminateWindow { .. }) => ytm_rs::android::frame_rate::clear_window(),
            _ => {}
        }
    };
    ytm_rs::android::frame_rate::set_panel_hz(ytm_rs::android::platform::panel_refresh_rate());
    if let Err(error) = slint::android::init_with_event_listener(app, rate_listener) {
        log::error!("Slint Android backend failed: {error}");
        return;
    }

    let window = match MainWindow::new() {
        Ok(window) => {
            // Covers are fetched and decoded at the pixels they are drawn at.
            ytm_rs::android::images::set_density(slint::ComponentHandle::window(&window).scale_factor());
            window
        }
        Err(error) => {
            log::error!("could not create the Slint window: {error}");
            return;
        }
    };
    // The button's text is the app's own string, so it comes from tr! in the shared
    // library rather than from a literal here (CONTRIBUTING: text goes through locales).
    window.set_share_log_label(ytm_rs::android::diagnostics::share_label().into());
    window.on_share_log(ytm_rs::android::diagnostics::share_log);

    // Task 08: the tokens. The system's night mode and text scale are read once over
    // JNI (02 §4, like the folders), the catalogue is the 30 presets of
    // assets/themes/presets embedded in the shared library, and Apple Music is what the
    // app starts on (07 §2.2, D13). From task 17 the chosen theme and mode are loaded
    // from `filesDir/settings.json`, so the app comes back on what the user picked; from
    // the first frame the screen is fully themed, and a switch repaints in one frame.
    let (system_dark, font_scale) = ytm_rs::android::platform::ui_configuration();
    apply_theme_from_settings(&window, &settings.borrow(), system_dark);
    window.global::<Typography>().set_font_scale(font_scale);

    // Task 19: the queue's own settings — autoplay's radio, gapless handoff, hidden explicit
    // songs — come from the same file and take effect from launch.
    if let Some(controller) = controller.as_ref() {
        let s = settings.borrow();
        controller.set_playback_settings(s.autoplay, s.gapless, s.hide_explicit);
        // Task 24: the Quality setting reaches the resolver (`high_quality_audio`).
        controller.set_high_quality(s.high_quality_audio);
    }

    // Task 17: the Settings page's fixed strings and its models (the 30 theme names, the
    // about credits and the licences), read once like every other page's labels. The
    // live state (the toggles, the selected theme, the account, the battery) is written
    // by publish_settings at startup and on each change.
    apply_settings_labels(&window);

    // The battery-exclusion state, refreshed when Settings is opened and when its button
    // is tapped (never per frame, 02 §4). It starts from a read at startup, before
    // anything is drawn.
    let battery_exempt = Rc::new(std::cell::Cell::new(ytm_rs::android::platform::battery_exempt()));

    // Task 20: whether the Now Playing overlay and the queue sheet are open. The truth
    // lives here, not in a Slint property, so a republish cannot lose it (02 §2).
    let now_open = Rc::new(std::cell::Cell::new(false));
    let queue_open = Rc::new(std::cell::Cell::new(false));

    // Task 09: the shell's navigation. The state lives in the controller (02 §2) and
    // these bindings only move it across: a callback mutates the controller and then
    // writes what changed into the Nav global, which the .slint side only reads. The
    // Navigator stays alive because every callback holds a clone.
    let nav = std::rc::Rc::new(ytm_rs::android::controller::Navigator::new());
    {
        // The strings the shell shows, from tr! in the shared library: the tab labels,
        // and the placeholder pages' three fixed strings. The depth line is per page
        // and set with the state below.
        let labels = ytm_rs::android::controller::tab_labels();
        let (open, close, _depth, mini) = ytm_rs::android::controller::page_labels(0);
        let shell_labels = ytm_rs::android::components::shell_labels();
        let shell = window.global::<Nav>();
        shell.set_home_label(labels[0].into());
        shell.set_explore_label(labels[1].into());
        shell.set_search_label(labels[2].into());
        shell.set_library_label(labels[3].into());
        shell.set_open_page_label(open.into());
        shell.set_close_page_label(close.into());
        shell.set_mini_player_label(mini.into());
        // Task 10: the mini player's controls and the debug gallery's entry.
        shell.set_play_label(shell_labels.play.into());
        shell.set_pause_label(shell_labels.pause.into());
        shell.set_next_label(shell_labels.next.into());
        shell.set_components_label(shell_labels.open_components.into());
    }
    // Task 10's gallery strings. They are read once, before the window runs; the
    // page itself is only pushed by the debug probe below (release never reaches it).
    apply_gallery(&window);

    // Task 20: the player's fixed strings (the mini player, Now Playing and the queue
    // sheet). Read once, like every other page's labels; the live state is published by
    // `publish_player`.
    apply_player_labels(&window);
    // Task 21: the lyrics screen's fixed strings and the Now Playing button that opens it.
    apply_lyrics_labels(&window);

    // Task 11's Home strings. The feed's own titles come from YouTube Music; these are
    // the app's words for the retry, the empty state and the debug stress probe.
    {
        let labels = ytm_rs::android::controller::home_labels();
        let home = window.global::<Home>();
        home.set_title_label(labels.title.into());
        home.set_retry_label(labels.retry.into());
        home.set_see_all_label(labels.see_all.into());
        home.set_menu_label(labels.menu.into());
        home.set_empty_label(labels.empty.into());
        home.set_stress_label(labels.stress.into());
    }
    // Task 13's Explore strings. The mood and group names arrive from the catalogue
    // through `browse_label`; these are the app's own words for the sections and states.
    {
        let labels = ytm_rs::android::controller::explore_labels();
        let explore = window.global::<Explore>();
        explore.set_title_label(labels.title.into());
        explore.set_retry_label(labels.retry.into());
        explore.set_empty_label(labels.empty.into());
        explore.set_new_releases_title(labels.new_releases.into());
        explore.set_top_title(labels.top.into());
        explore.set_charts_title(labels.charts.into());
        explore.set_menu_label(labels.menu.into());
    }
    // Task 14's Search strings. The section titles reuse the desktop's navigation ids;
    // the two Android-only labels (the recents header and the "all" scope tab) are new.
    {
        let labels = ytm_rs::android::controller::search_labels();
        let search = window.global::<Search>();
        search.set_hint(labels.hint.into());
        search.set_clear_label(labels.clear.into());
        search.set_remove_label(labels.remove.into());
        search.set_recents_label(labels.recents.into());
        search.set_retry_label(labels.retry.into());
        search.set_empty_label(labels.empty.into());
        search.set_no_results_label(labels.no_results.into());
        search.set_no_library_label(labels.no_library.into());
        search.set_no_upload_label(labels.no_uploads.into());
        search.set_top_label(labels.top.into());
        search.set_songs_label(labels.songs.into());
        search.set_albums_label(labels.albums.into());
        search.set_artists_label(labels.artists.into());
        search.set_playlists_label(labels.playlists.into());
        search.set_podcasts_label(labels.podcasts.into());
        search.set_videos_label(labels.videos.into());
        search.set_episodes_label(labels.episodes.into());
        search.set_scope_all_label(labels.scope_all.into());
        search.set_scope_library_label(labels.scope_library.into());
        search.set_scope_uploads_label(labels.scope_uploads.into());
        search.set_menu_label(labels.menu.into());
    }
    // Task 15's album/playlist and artist page strings. The section titles reuse the
    // desktop's navigation ids; the subscriber line is the one new id.
    {
        let labels = ytm_rs::android::controller::detail_labels();
        let collection = window.global::<Collection>();
        collection.set_play_label(labels.play.into());
        collection.set_shuffle_label(labels.shuffle.into());
        collection.set_save_label(labels.save.into());
        collection.set_unsave_label(labels.unsave.into());
        collection.set_retry_label(labels.retry.into());
        collection.set_menu_label(labels.menu.into());
        collection.set_empty_label(labels.empty.into());
        collection.set_load_failed_label(labels.load_failed.into());
        // Task 24: the album/playlist page's Download button and its Wi-Fi-only note.
        collection.set_download_label(labels.download.into());
        collection.set_download_note("".into());

        let artist = window.global::<Artist>();
        artist.set_play_label(labels.play.into());
        artist.set_shuffle_label(labels.shuffle.into());
        artist.set_subscribe_label(labels.subscribe.into());
        artist.set_subscribed_label(labels.subscribed.into());
        artist.set_retry_label(labels.retry.into());
        artist.set_menu_label(labels.menu.into());
        artist.set_empty_label(labels.empty.into());
        artist.set_top_songs_label(labels.top_songs.into());
        artist.set_albums_label(labels.albums.into());
        artist.set_from_library_label(labels.from_library.into());
        artist.set_featured_label(labels.featured_on.into());
        artist.set_similar_label(labels.similar.into());
        artist.set_about_label(labels.about.into());
    }
    // Task 25: which `LibTab` each Library chip stands for. The row is filtered when
    // podcasts are hidden, so a chip's position is no longer the tab's own index and
    // the mapping lives here, written by `publish_library_tabs` and read by the click
    // handler and by `publish_library`'s selected-chip.
    let library_tab_ids: Rc<RefCell<Vec<usize>>> = Rc::new(RefCell::new(Vec::new()));

    // Task 16's Library strings: the eight tab labels (the desktop's navigation ids), the
    // filter and sort controls, and the debug demo probe's labels.
    {
        let labels = ytm_rs::android::controller::library_labels();
        let library = window.global::<Library>();
        library.set_title_label(labels.title.into());
        library.set_retry_label(labels.retry.into());
        library.set_sign_in_label(labels.sign_in.into());
        library.set_filter_hint(labels.filter_hint.into());
        library.set_clear_label(labels.clear.into());
        library.set_no_matches_label(labels.no_matches.into());
        library.set_menu_label(labels.menu.into());
        // Task 24: the Downloads tab's row actions and the run cards' cancel button.
        library.set_download_export_label(labels.download_export.into());
        library.set_download_delete_label(labels.download_delete.into());
        library.set_download_cancel_label(labels.download_cancel.into());
        library.set_download_status("".into());
        // Task 25: the Uploads tab's "Upload music" button and its result line.
        library.set_upload_label(labels.upload.into());
        library.set_upload_status("".into());
        // The gear that opens Settings (task 17): its accessible label is Settings'
        // own title, so the two never drift.
        library.set_settings_label(ytm_rs::android::settings::labels().title.into());
        library.set_debug_seed_label(labels.debug_seed.into());
        library.set_debug_empty_label(labels.debug_empty.into());
        library.set_debug_error_label(labels.debug_error.into());
        // Task 25: the chip row itself. It is built here rather than in the .slint file
        // so the Podcasts chip can exist only while Settings › Show podcasts is on (as
        // on the desktop, `ui/pages.rs`); `tab-ids` maps a chip's position back to its
        // `LibTab`, which is what the click handler asks the controller for.
        publish_library_tabs(&window, settings.borrow().show_podcasts, &library_tab_ids);
    }
    {
        let nav = nav.clone();
        let weak = window.as_weak();
        let controller = controller.clone();
        let images = images.clone();
        window.global::<Nav>().on_tab_clicked(move |tab| {
            nav.select_tab(tab as usize);
            // Task 13: Explore asks the backend the first time its tab is shown; a later
            // visit keeps what was loaded. Task 14: Search asks for its recents once.
            if let Some(controller) = controller.as_ref() {
                match tab {
                    1 => controller.ensure_explore(),
                    2 => controller.ensure_search(),
                    3 => controller.ensure_library(),
                    _ => {}
                }
            }
            if let Some(window) = weak.upgrade() {
                publish_nav(&nav, &window.global::<Nav>());
                if let (Some(controller), Some(images)) = (controller.as_ref(), images.as_ref()) {
                    publish_explore(&window, controller, images);
                    publish_search(&window, controller, images);
                    publish_collection(&window, controller, images);
                    publish_artist(&window, controller, images);
                    publish_library(&window, controller, images);
                }
            }
        });
    }
    {
        let nav = nav.clone();
        let weak = window.as_weak();
        window.global::<Nav>().on_push_page(move || {
            nav.push_detail();
            if let Some(window) = weak.upgrade() {
                publish_nav(&nav, &window.global::<Nav>());
            }
        });
    }
    {
        let nav = nav.clone();
        let weak = window.as_weak();
        window.global::<Nav>().on_pop(move || {
            // False at the tab root, where the shell rejected Back instead; nothing to
            // write then.
            if nav.pop() {
                if let Some(window) = weak.upgrade() {
                    publish_nav(&nav, &window.global::<Nav>());
                }
            }
        });
    }
    // Task 10's debug gallery is a page of its own, so Back closes it through the
    // normal `pop` above. The button that opens it only exists in debug builds.
    #[cfg(debug_assertions)]
    {
        let nav = nav.clone();
        let weak = window.as_weak();
        window.on_open_gallery(move || {
            nav.push_gallery();
            if let Some(window) = weak.upgrade() {
                publish_nav(&nav, &window.global::<Nav>());
            }
        });
    }

    // Task 11: Home's callbacks and its first paint. `publish_home` reads the controller's
    // view and asks the image pipeline for whatever artwork is missing; the frame timer
    // below repaints when the network or an image has answered.
    if let (Some(controller), Some(images)) = (controller.as_ref(), images.as_ref()) {
        publish_home(&window, controller, images);
        publish_search(&window, controller, images);

        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Home>().on_chip_clicked(move |index| {
                controller.select_chip(index.max(0) as usize);
                if let Some(window) = weak.upgrade() {
                    publish_home(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Home>().on_retry(move || {
                controller.request_home();
                if let Some(window) = weak.upgrade() {
                    publish_home(&window, &controller, &images);
                }
            });
        }
        // Task 12: pull-to-refresh restarts the feed (the shelves stay until the answer
        // replaces them), and reaching the end of the feed asks for the next page, which
        // is appended. Both republish at once so the pull ring and the end-of-feed
        // indicator follow the tap without waiting for the backend.
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Home>().on_refresh(move || {
                controller.request_home();
                if let Some(window) = weak.upgrade() {
                    publish_home(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Home>().on_load_more(move || {
                controller.request_home_more();
                if let Some(window) = weak.upgrade() {
                    publish_home(&window, &controller, &images);
                }
            });
        }
        // Task 13: Explore's callbacks. The tab's retry refetches the catalogues; a mood
        // button pushes the mood page (task 09's stack) and asks for that category, and
        // the mood page's retry asks for the same one again. Back pops it through the
        // shell's single path — no separate handling is needed here.
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Explore>().on_retry(move || {
                controller.refresh_explore();
                if let Some(window) = weak.upgrade() {
                    publish_explore(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            let nav = nav.clone();
            window.global::<Explore>().on_open_mood(move |group, mood| {
                let Some((title, params)) =
                    controller.mood_button(group.max(0) as usize, mood.max(0) as usize)
                else {
                    return;
                };
                nav.push_mood(params.clone());
                controller.request_mood(&params, &title);
                if let Some(window) = weak.upgrade() {
                    publish_nav(&nav, &window.global::<Nav>());
                    publish_explore(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Explore>().on_mood_retry(move || {
                controller.refresh_mood();
                if let Some(window) = weak.upgrade() {
                    publish_explore(&window, &controller, &images);
                }
            });
        }
        // The catalogue taps open album/playlist/artist pages (task 15); songs play
        // (tasks 18-22), so they are logged until then.
        {
            let (controller, images, weak, nav) = (controller.clone(), images.clone(), window.as_weak(), nav.clone());
            window.global::<Explore>().on_card_clicked(move |shelf, item| {
                if let Some((page, title)) = controller.explore_card_page(shelf.max(0) as usize, item.max(0) as usize) {
                    open_page(&nav, &weak, &controller, &images, page, &title);
                }
            });
        }
        {
            let (controller, images, weak, nav) = (controller.clone(), images.clone(), window.as_weak(), nav.clone());
            window.global::<Explore>().on_mood_card_clicked(move |shelf, item| {
                if let Some((page, title)) = controller.mood_card_page(shelf.max(0) as usize, item.max(0) as usize) {
                    open_page(&nav, &weak, &controller, &images, page, &title);
                }
            });
        }
        {
            let controller = controller.clone();
            window.global::<Explore>().on_song_clicked(move |row| controller.play_explore_row(row.max(0) as usize));
        }
        {
            let controller = controller.clone();
            window.global::<Explore>().on_mood_song_clicked(move |shelf, row| controller.play_mood_row(shelf.max(0) as usize, row.max(0) as usize));
        }
        // Task 14: Search. The box's text restarts the debounce in Rust; submitting (Enter
        // or a picked suggestion) sends the query; clearing returns to the recents; the
        // delete button removes a past search from the account's history. The result taps
        // open album/artist/playlist pages (task 15) and play (tasks 18-22); until then
        // they are logged so the bridge is visible on the device.
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Search>().on_input(move |text| {
                controller.search_input(&text);
                if let Some(window) = weak.upgrade() {
                    publish_search(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Search>().on_submit(move |query| {
                controller.submit_search(&query);
                if let Some(window) = weak.upgrade() {
                    publish_search(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Search>().on_clear(move || {
                controller.clear_search();
                if let Some(window) = weak.upgrade() {
                    publish_search(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Search>().on_forget(move |index| {
                controller.forget_search(index.max(0) as usize);
                if let Some(window) = weak.upgrade() {
                    publish_search(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Search>().on_scope_picked(move |scope| {
                controller.set_search_scope(scope);
                if let Some(window) = weak.upgrade() {
                    publish_search(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Search>().on_retry(move || {
                controller.retry_search();
                if let Some(window) = weak.upgrade() {
                    publish_search(&window, &controller, &images);
                }
            });
        }
        // Task 15: a result card opens its album/artist/playlist/podcast page; songs,
        // videos and episodes play (tasks 18-22), so they are logged until then.
        {
            let (controller, images, weak, nav) = (controller.clone(), images.clone(), window.as_weak(), nav.clone());
            window.global::<Search>().on_hit_clicked(move |item| {
                if let Some((page, title)) = controller.search_card_page(ytm_rs::android::controller::SearchCard::Hits, item.max(0) as usize) {
                    open_page(&nav, &weak, &controller, &images, page, &title);
                }
            });
        }
        {
            let (controller, images, weak, nav) = (controller.clone(), images.clone(), window.as_weak(), nav.clone());
            window.global::<Search>().on_top_clicked(move || {
                if let Some((page, title)) = controller.search_card_page(ytm_rs::android::controller::SearchCard::Top, 0) {
                    open_page(&nav, &weak, &controller, &images, page, &title);
                }
            });
        }
        {
            let (controller, images, weak, nav) = (controller.clone(), images.clone(), window.as_weak(), nav.clone());
            window.global::<Search>().on_album_clicked(move |item| {
                if let Some((page, title)) = controller.search_card_page(ytm_rs::android::controller::SearchCard::Albums, item.max(0) as usize) {
                    open_page(&nav, &weak, &controller, &images, page, &title);
                }
            });
        }
        {
            let (controller, images, weak, nav) = (controller.clone(), images.clone(), window.as_weak(), nav.clone());
            window.global::<Search>().on_artist_clicked(move |item| {
                if let Some((page, title)) = controller.search_card_page(ytm_rs::android::controller::SearchCard::Artists, item.max(0) as usize) {
                    open_page(&nav, &weak, &controller, &images, page, &title);
                }
            });
        }
        {
            let (controller, images, weak, nav) = (controller.clone(), images.clone(), window.as_weak(), nav.clone());
            window.global::<Search>().on_playlist_clicked(move |item| {
                if let Some((page, title)) = controller.search_card_page(ytm_rs::android::controller::SearchCard::Playlists, item.max(0) as usize) {
                    open_page(&nav, &weak, &controller, &images, page, &title);
                }
            });
        }
        {
            let (controller, images, weak, nav) = (controller.clone(), images.clone(), window.as_weak(), nav.clone());
            window.global::<Search>().on_podcast_clicked(move |item| {
                if let Some((page, title)) = controller.search_card_page(ytm_rs::android::controller::SearchCard::Podcasts, item.max(0) as usize) {
                    open_page(&nav, &weak, &controller, &images, page, &title);
                }
            });
        }
        {
            let controller = controller.clone();
            window.global::<Search>().on_song_clicked(move |row| controller.play_search_row(0, row.max(0) as usize));
        }
        {
            let controller = controller.clone();
            window.global::<Search>().on_video_clicked(move |row| controller.play_search_row(1, row.max(0) as usize));
        }
        {
            let controller = controller.clone();
            window.global::<Search>().on_episode_clicked(move |row| controller.play_search_row(2, row.max(0) as usize));
        }
        // Task 15: a Home shelf card opens its album/playlist/artist page; a song plays
        // (tasks 18-22), so it is logged until then.
        {
            let (controller, images, weak, nav) = (controller.clone(), images.clone(), window.as_weak(), nav.clone());
            window.global::<Home>().on_shelf_item_clicked(move |shelf, item| {
                if let Some((page, title)) = controller.home_card_page(shelf.max(0) as usize, item.max(0) as usize) {
                    open_page(&nav, &weak, &controller, &images, page, &title);
                }
            });
        }
        {
            let controller = controller.clone();
            window.global::<Home>().on_row_clicked(move |row| controller.play_list_row(row.max(0) as usize));
        }
        {
            let controller = controller.clone();
            window.global::<Home>().on_shelf_row_clicked(move |shelf, row| controller.play_home_row(shelf.max(0) as usize, row.max(0) as usize));
        }

        // Task 15: the album/playlist page. Play/Shuffle ask the backend for the collection's
        // songs (the resolver is task 18, so it logs the queue); Save toggles it in the
        // account library; Back pops it through the shell. The list reports its offset so
        // returning to the page keeps the position.
        {
            let controller = controller.clone();
            window.global::<Collection>().on_play(move || {
                controller.play_open();
            });
        }
        {
            let controller = controller.clone();
            window.global::<Collection>().on_shuffle(move || {
                controller.shuffle_open();
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Collection>().on_save(move || {
                controller.toggle_save();
                if let Some(window) = weak.upgrade() {
                    publish_collection(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Collection>().on_retry(move || {
                controller.retry_collection();
                if let Some(window) = weak.upgrade() {
                    publish_collection(&window, &controller, &images);
                }
            });
        }
        // Task 24: the album/playlist page's Download button. The Wi-Fi-only gate is the
        // shared, host-tested rule (`downloads::wifi_blocked`); a metered connection with it
        // on starts nothing and the page says why. Otherwise the backend fetches the
        // collection and queues its songs.
        {
            let (controller, weak) = (controller.clone(), window.as_weak());
            let store = settings.clone();
            window.global::<Collection>().on_download(move || {
                let blocked = ytm_rs::android::downloads::wifi_blocked(&store.borrow(), ytm_rs::android::platform::network_metered());
                let note = if blocked {
                    log::info!("downloads: Wi-Fi only, not starting (the connection is metered)");
                    ytm_rs::android::controller::download_wifi_note()
                } else {
                    controller.download_open();
                    ""
                };
                if let Some(window) = weak.upgrade() {
                    window.global::<Collection>().set_download_note(note.into());
                }
            });
        }
        {
            let controller = controller.clone();
            window.global::<Collection>().on_song_clicked(move |row| controller.play_collection_row(row.max(0) as usize));
        }
        {
            let controller = controller.clone();
            window.global::<Collection>().on_scrolled(move |y| {
                controller.set_collection_scroll(y as f64);
            });
        }

        // Task 15: the artist page, the same actions plus Subscribe and the related shelves
        // (albums, the songs in your library, featured on, fans might also like).
        {
            let controller = controller.clone();
            window.global::<Artist>().on_play(move || {
                controller.play_open_artist();
            });
        }
        {
            let controller = controller.clone();
            window.global::<Artist>().on_shuffle(move || {
                controller.shuffle_open_artist();
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Artist>().on_subscribe(move || {
                controller.toggle_subscribe();
                if let Some(window) = weak.upgrade() {
                    publish_artist(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Artist>().on_retry(move || {
                controller.retry_artist();
                if let Some(window) = weak.upgrade() {
                    publish_artist(&window, &controller, &images);
                }
            });
        }
        {
            let controller = controller.clone();
            window.global::<Artist>().on_song_clicked(move |row| controller.play_artist_row(row.max(0) as usize));
        }
        {
            let (controller, images, weak, nav) = (controller.clone(), images.clone(), window.as_weak(), nav.clone());
            window.global::<Artist>().on_album_clicked(move |item| {
                if let Some((page, title)) = controller.artist_card_page(0, item.max(0) as usize) {
                    open_page(&nav, &weak, &controller, &images, page, &title);
                }
            });
        }
        {
            let (controller, images, weak, nav) = (controller.clone(), images.clone(), window.as_weak(), nav.clone());
            window.global::<Artist>().on_library_clicked(move |item| {
                if let Some((page, title)) = controller.artist_card_page(1, item.max(0) as usize) {
                    open_page(&nav, &weak, &controller, &images, page, &title);
                }
            });
        }
        {
            let (controller, images, weak, nav) = (controller.clone(), images.clone(), window.as_weak(), nav.clone());
            window.global::<Artist>().on_playlist_clicked(move |item| {
                if let Some((page, title)) = controller.artist_card_page(2, item.max(0) as usize) {
                    open_page(&nav, &weak, &controller, &images, page, &title);
                }
            });
        }
        {
            let (controller, images, weak, nav) = (controller.clone(), images.clone(), window.as_weak(), nav.clone());
            window.global::<Artist>().on_similar_clicked(move |item| {
                if let Some((page, title)) = controller.artist_card_page(3, item.max(0) as usize) {
                    open_page(&nav, &weak, &controller, &images, page, &title);
                }
            });
        }
        {
            let controller = controller.clone();
            window.global::<Artist>().on_scrolled(move |y| {
                controller.set_artist_scroll(y as f64);
            });
        }

        // Task 16: the Library. A tab chip switches the tab and asks for its data; the
        // filter is local and republishes at once; the sort cycles; the retry refetches a
        // failed tab; a grid card opens its album/playlist, and a song row plays (tasks
        // 18-22), so rows are logged until then. Downloads come from this phone.
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            let tab_ids = library_tab_ids.clone();
            window.global::<Library>().on_tab_clicked(move |index| {
                // Task 25: the chip's position maps back to its `LibTab`, so hiding the
                // Podcasts chip cannot shift every tab after it.
                let tab = tab_ids.borrow().get(usize::try_from(index).unwrap_or(0)).copied().unwrap_or(0);
                controller.select_library_tab(tab);
                if let Some(window) = weak.upgrade() {
                    publish_library(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Library>().on_filter_changed(move |text| {
                controller.set_library_filter(&text);
                if let Some(window) = weak.upgrade() {
                    publish_library(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Library>().on_sort_clicked(move || {
                controller.cycle_library_sort();
                if let Some(window) = weak.upgrade() {
                    publish_library(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Library>().on_retry(move || {
                controller.retry_library();
                if let Some(window) = weak.upgrade() {
                    publish_library(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak, nav) = (controller.clone(), images.clone(), window.as_weak(), nav.clone());
            window.global::<Library>().on_card_clicked(move |item| {
                if let Some((page, title)) = controller.library_card_page(item.max(0) as usize) {
                    open_page(&nav, &weak, &controller, &images, page, &title);
                }
            });
        }
        {
            let controller = controller.clone();
            window.global::<Library>().on_row_clicked(move |row| {
                if controller.on_downloads_tab() {
                    // Task 24: a Downloads row plays its file, so it works offline.
                    controller.play_download(row.max(0) as usize);
                } else {
                    controller.play_library_row(row.max(0) as usize);
                }
            });
        }
        // Task 24: the Downloads tab's run cards and row actions. Cancel asks the backend
        // to drop a run's waiting songs; delete removes the file and re-reads the list;
        // export hands the file to the Storage Access Framework picker.
        {
            let controller = controller.clone();
            window.global::<Library>().on_download_cancel(move |key| {
                controller.cancel_download(key.as_str());
            });
        }
        {
            let controller = controller.clone();
            let weak = window.as_weak();
            window.global::<Library>().on_download_delete(move |index| {
                if let Some((title, removed)) = controller.delete_download(index.max(0) as usize) {
                    let status = if removed {
                        ytm_rs::android::controller::download_deleted(&title)
                    } else {
                        ytm_rs::android::controller::download_delete_failed(&title)
                    };
                    if let Some(window) = weak.upgrade() {
                        window.global::<Library>().set_download_status(status.into());
                    }
                }
            });
        }
        {
            let controller = controller.clone();
            let weak = window.as_weak();
            window.global::<Library>().on_download_export(move |index| {
                let opened = controller.download_file(index.max(0) as usize).is_some_and(|path| ytm_rs::android::platform::export_file(&path));
                if !opened && let Some(window) = weak.upgrade() {
                    window.global::<Library>().set_download_status(ytm_rs::android::controller::download_export_failed().into());
                }
            });
        }
        // Task 25: the Uploads tab's "Upload music" button. `MainActivity` is a
        // NativeActivity and cannot start a picker itself (the same reason as
        // ExportActivity), so a small Activity opens the SAF picker, copies the chosen
        // files into the app's cache and returns their paths over JNI; they leave as one
        // `Req::Upload` and the result line comes back with `Resp::Uploaded`.
        {
            let controller = controller.clone();
            let weak = window.as_weak();
            window.global::<Library>().on_upload_music(move || {
                // The previous pick's line is not about this one; the status is written
                // here as well as in the controller so the button feels immediate.
                controller.clear_upload_status();
                if let Some(window) = weak.upgrade() {
                    window.global::<Library>().set_upload_status("".into());
                }
                if !ytm_rs::android::platform::open_upload()
                    && let Some(window) = weak.upgrade()
                {
                    window.global::<Library>().set_upload_status(ytm_rs::android::controller::upload_picker_failed().into());
                }
            });
        }
        // Task 16's debug probe, debug builds only: fill the Library with local demo items
        // (or clear/break the current tab) so the filter, the sort and the states can be
        // exercised on the phone before login (task 23) gives the tabs real data.
        #[cfg(debug_assertions)]
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Library>().on_debug_seed(move || {
                controller.seed_library_demo();
                if let Some(window) = weak.upgrade() {
                    publish_library(&window, &controller, &images);
                }
            });
        }
        #[cfg(debug_assertions)]
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Library>().on_debug_empty(move || {
                controller.library_demo_empty();
                if let Some(window) = weak.upgrade() {
                    publish_library(&window, &controller, &images);
                }
            });
        }
        #[cfg(debug_assertions)]
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            window.global::<Library>().on_debug_error(move || {
                controller.library_demo_error();
                if let Some(window) = weak.upgrade() {
                    publish_library(&window, &controller, &images);
                }
            });
        }

        // Task 11's on-device proof: 5,000 rows through the virtualised list. Debug builds
        // only, like the probes above; release never lays the button out nor wires this.
        #[cfg(debug_assertions)]
        {
            let (controller, images, weak) = (controller.clone(), images.clone(), window.as_weak());
            let nav = nav.clone();
            window.global::<Home>().on_open_stress(move || {
                controller.load_stress(5000);
                nav.push_track_list();
                if let Some(window) = weak.upgrade() {
                    publish_nav(&nav, &window.global::<Nav>());
                    publish_list(&window, &controller, &images);
                }
            });
        }
    }

    // Task 20: the player. The mini player, the Now Playing overlay and the queue sheet
    // all drive the one controller. A control call republishes at once, so the finger sees
    // its effect in the next frame (the < 100 ms of the task); the queue sheet's drag and
    // tap rebuild the queue model too.
    if let (Some(controller), Some(images)) = (controller.as_ref(), images.as_ref()) {
        publish_player(&window, controller, images, false, false);
        publish_player_queue(&window, controller, images);

        // A small helper is not possible without naming the controller type in a closure
        // signature (it lives in a private module), so each control is written out; the
        // shape is the same: mutate, then publish the player state.
        {
            let (controller, images, weak, now) = (controller.clone(), images.clone(), window.as_weak(), now_open.clone());
            window.global::<Player>().on_open_now(move || {
                now.set(true);
                if let Some(window) = weak.upgrade() {
                    publish_player(&window, &controller, &images, now.get(), false);
                }
            });
        }
        {
            let (controller, images, weak, now, queue) =
                (controller.clone(), images.clone(), window.as_weak(), now_open.clone(), queue_open.clone());
            window.global::<Player>().on_close_now(move || {
                now.set(false);
                queue.set(false);
                if let Some(window) = weak.upgrade() {
                    publish_player(&window, &controller, &images, now.get(), queue.get());
                }
            });
        }
        {
            let (controller, images, weak, now, queue) =
                (controller.clone(), images.clone(), window.as_weak(), now_open.clone(), queue_open.clone());
            window.global::<Player>().on_toggle_play(move || {
                controller.toggle_play();
                if let Some(window) = weak.upgrade() {
                    publish_player(&window, &controller, &images, now.get(), queue.get());
                }
            });
        }
        {
            let (controller, images, weak, now, queue) =
                (controller.clone(), images.clone(), window.as_weak(), now_open.clone(), queue_open.clone());
            window.global::<Player>().on_next(move || {
                controller.play_next();
                if let Some(window) = weak.upgrade() {
                    publish_player(&window, &controller, &images, now.get(), queue.get());
                    publish_player_queue(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak, now, queue) =
                (controller.clone(), images.clone(), window.as_weak(), now_open.clone(), queue_open.clone());
            window.global::<Player>().on_previous(move || {
                controller.play_prev();
                if let Some(window) = weak.upgrade() {
                    publish_player(&window, &controller, &images, now.get(), queue.get());
                    publish_player_queue(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak, now, queue) =
                (controller.clone(), images.clone(), window.as_weak(), now_open.clone(), queue_open.clone());
            window.global::<Player>().on_toggle_shuffle(move || {
                controller.toggle_shuffle();
                if let Some(window) = weak.upgrade() {
                    publish_player(&window, &controller, &images, now.get(), queue.get());
                    publish_player_queue(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak, now, queue) =
                (controller.clone(), images.clone(), window.as_weak(), now_open.clone(), queue_open.clone());
            window.global::<Player>().on_toggle_repeat(move || {
                controller.toggle_repeat();
                if let Some(window) = weak.upgrade() {
                    publish_player(&window, &controller, &images, now.get(), queue.get());
                }
            });
        }
        // Task 25: the Now Playing heart. The controller flips the state before the
        // request leaves, and this publishes it at once, so the tap is visible in the
        // next frame whether or not the network has answered (the acceptance's
        // "reflected instantly"); `Resp::Liked` confirms or rolls it back later.
        {
            let (controller, images, weak, now, queue) =
                (controller.clone(), images.clone(), window.as_weak(), now_open.clone(), queue_open.clone());
            window.global::<Player>().on_toggle_like(move || {
                controller.toggle_like();
                if let Some(window) = weak.upgrade() {
                    publish_player(&window, &controller, &images, now.get(), queue.get());
                }
            });
        }
        {
            let (controller, images, weak, now, queue) =
                (controller.clone(), images.clone(), window.as_weak(), now_open.clone(), queue_open.clone());
            window.global::<Player>().on_seek_to(move |ratio| {
                controller.seek_ratio(ratio as f64);
                if let Some(window) = weak.upgrade() {
                    publish_player(&window, &controller, &images, now.get(), queue.get());
                }
            });
        }
        {
            let (controller, images, weak, now, queue) =
                (controller.clone(), images.clone(), window.as_weak(), now_open.clone(), queue_open.clone());
            window.global::<Player>().on_open_queue(move || {
                queue.set(true);
                if let Some(window) = weak.upgrade() {
                    publish_player(&window, &controller, &images, now.get(), queue.get());
                    publish_player_queue(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak, now, queue) =
                (controller.clone(), images.clone(), window.as_weak(), now_open.clone(), queue_open.clone());
            window.global::<Player>().on_close_queue(move || {
                queue.set(false);
                if let Some(window) = weak.upgrade() {
                    publish_player(&window, &controller, &images, now.get(), queue.get());
                }
            });
        }
        {
            let (controller, images, weak, now, queue) =
                (controller.clone(), images.clone(), window.as_weak(), now_open.clone(), queue_open.clone());
            window.global::<Player>().on_queue_tapped(move |index| {
                controller.play_queue_item(index);
                if let Some(window) = weak.upgrade() {
                    publish_player(&window, &controller, &images, now.get(), queue.get());
                    publish_player_queue(&window, &controller, &images);
                }
            });
        }
        {
            let (controller, images, weak, now, queue) =
                (controller.clone(), images.clone(), window.as_weak(), now_open.clone(), queue_open.clone());
            window.global::<Player>().on_queue_moved(move |from, to| {
                // One place up or down; the controller clamps to the queue and does
                // nothing when the move would not change anything.
                controller.move_queue(from, to);
                if let Some(window) = weak.upgrade() {
                    publish_player(&window, &controller, &images, now.get(), queue.get());
                    publish_player_queue(&window, &controller, &images);
                }
            });
        }
    }

    // Task 21: the lyrics screen. The button lives on Now Playing; opening asks the
    // controller for the current track's words and publishes the panel at once. Closing
    // keeps them, so reopening the same song is instant.
    if let Some(controller) = controller.as_ref() {
        {
            let (controller, weak) = (controller.clone(), window.as_weak());
            window.global::<Player>().on_open_lyrics(move || {
                controller.set_lyrics_open(true);
                if let Some(window) = weak.upgrade() {
                    publish_lyrics_model(&window, &controller);
                    publish_lyrics_clock(&window, &controller);
                }
            });
        }
        {
            let (controller, weak) = (controller.clone(), window.as_weak());
            window.global::<Lyrics>().on_close(move || {
                controller.set_lyrics_open(false);
                if let Some(window) = weak.upgrade() {
                    publish_lyrics_clock(&window, &controller);
                }
            });
        }
        {
            let controller = controller.clone();
            window.global::<Lyrics>().on_seek_ms(move |ms| {
                controller.seek_to_ms(ms.max(0) as u64);
            });
        }
    }

    // Task 17: the Settings page. The live copy is the `settings` Rc above; a change is
    // saved at once and a theme or mode change re-applies the Palette in the same tap
    // (07 §7.3). The account and battery state are republished with it.
    {
        let weak = window.as_weak();
        let store = settings.clone();
        let controller = controller.clone();
        let images = images.clone();
        let tab_ids = library_tab_ids.clone();
        let battery = battery_exempt.clone();
        window.global::<Settings>().on_toggle(move |key| {
            let Some(window) = weak.upgrade() else { return };
            let saved = {
                let mut s = store.borrow_mut();
                if let Some(toggle) = ytm_rs::android::settings::Toggle::from_index(key) {
                    toggle.flip(&mut s);
                }
                save_settings(&s)
            };
            // Task 19: autoplay, gapless and hidden explicit songs take effect at once.
            if let Some(controller) = controller.as_ref() {
                let s = store.borrow();
                controller.set_playback_settings(s.autoplay, s.gapless, s.hide_explicit);
                // Task 24: the Quality toggle reaches the resolver at once, as on the desktop.
                controller.set_high_quality(s.high_quality_audio);
            }
            // Task 25: "Show podcasts" reaches the parsers at once (shows and episodes
            // are dropped wherever YouTube Music lists them), the Library's chip row
            // drops or regains the Podcasts chip, and the page leaves that tab rather
            // than showing one the setting hides — the desktop's `set_show_podcasts`.
            if ytm_rs::android::settings::Toggle::from_index(key) == Some(ytm_rs::android::settings::Toggle::ShowPodcasts) {
                let on = store.borrow().show_podcasts;
                ytm_rs::android::platform::set_podcasts(on);
                publish_library_tabs(&window, on, &tab_ids);
                if let (Some(controller), Some(images)) = (controller.as_ref(), images.as_ref()) {
                    let on_podcasts = controller.library().tab == ytm_rs::android::controller::LibTab::Podcasts.index() as i32;
                    if !on && on_podcasts {
                        controller.select_library_tab(ytm_rs::android::controller::LibTab::Playlists.index());
                    }
                    publish_library(&window, controller, images);
                }
            }
            publish_settings(&window, &store.borrow(), signed_in(controller.as_ref()), battery.get(), status_message(saved));
        });
    }
    {
        let weak = window.as_weak();
        let store = settings.clone();
        let controller = controller.clone();
        let battery = battery_exempt.clone();
        window.global::<Settings>().on_cycle_mode(move || {
            let Some(window) = weak.upgrade() else { return };
            let saved = {
                let mut s = store.borrow_mut();
                s.mode = ytm_rs::android::settings::next_mode(s.mode);
                save_settings(&s)
            };
            apply_theme_from_settings(&window, &store.borrow(), system_dark);
            publish_settings(&window, &store.borrow(), signed_in(controller.as_ref()), battery.get(), status_message(saved));
        });
    }
    {
        let weak = window.as_weak();
        let store = settings.clone();
        let controller = controller.clone();
        let battery = battery_exempt.clone();
        window.global::<Settings>().on_select_theme(move |index| {
            let Some(window) = weak.upgrade() else { return };
            let Some(preset) = usize::try_from(index).ok().and_then(|i| ytm_rs::android::theme::presets().get(i)) else { return };
            let saved = {
                let mut s = store.borrow_mut();
                s.theme_id = preset.id.clone();
                save_settings(&s)
            };
            apply_theme_from_settings(&window, &store.borrow(), system_dark);
            publish_settings(&window, &store.borrow(), signed_in(controller.as_ref()), battery.get(), status_message(saved));
        });
    }
    {
        let weak = window.as_weak();
        let store = settings.clone();
        let controller = controller.clone();
        let battery = battery_exempt.clone();
        window.global::<Settings>().on_open_battery(move || {
            ytm_rs::android::platform::open_battery_settings();
            // Re-read on the way out: the screen that just opened is where the user
            // grants the exemption, so the status reflects the phone, not a guess.
            battery.set(ytm_rs::android::platform::battery_exempt());
            if let Some(window) = weak.upgrade() {
                publish_settings(&window, &store.borrow(), signed_in(controller.as_ref()), battery.get(), "");
            }
        });
    }
    // Task 23: sign in opens the WebView Activity; sign out clears that WebView's Google
    // cookies (D10's trap) and forgets the session through the same `Req::Logout` the
    // desktop uses. The account line follows `Resp::LoggedIn` through `publish_settings`.
    window.global::<Settings>().on_sign_in(|| {
        ytm_rs::android::platform::open_login();
    });
    window.global::<Settings>().on_sign_out(|| {
        ytm_rs::android::platform::clear_login_cookies();
        ytm_rs::android::login::on_sign_out();
    });
    {
        // The Library's gear opens Settings (task 17). The battery state is refreshed on
        // the way in, because the user may have changed it in the system UI since launch.
        let nav = nav.clone();
        let weak = window.as_weak();
        let store = settings.clone();
        let controller = controller.clone();
        let battery = battery_exempt.clone();
        window.global::<Library>().on_open_settings(move || {
            nav.push_settings();
            battery.set(ytm_rs::android::platform::battery_exempt());
            if let Some(window) = weak.upgrade() {
                publish_nav(&nav, &window.global::<Nav>());
                publish_settings(&window, &store.borrow(), signed_in(controller.as_ref()), battery.get(), "");
            }
        });
    }
    // The page has its state before it is first opened.
    publish_settings(&window, &settings.borrow(), signed_in(controller.as_ref()), battery_exempt.get(), "");

    // Task 08's on-device proof, debug builds only (the same idea as tasks 04-07): the
    // switcher on the screen cycles the preset list and the mode. From task 17 it drives
    // the same persisted settings the Settings page does, so the two never disagree.
    // Release builds never lay the switcher out and never wire it.
    #[cfg(debug_assertions)]
    {
        window.set_debug_controls(true);
        let weak = window.as_weak();
        let switcher = settings.clone();
        window.on_theme_next(move || {
            let Some(window) = weak.upgrade() else { return };
            let presets = ytm_rs::android::theme::presets();
            let current = presets.iter().position(|p| p.id == switcher.borrow().theme_id).unwrap_or(0);
            let next = (current + 1) % presets.len();
            {
                let mut s = switcher.borrow_mut();
                s.theme_id = presets[next].id.clone();
                save_settings(&s);
            }
            apply_theme_from_settings(&window, &switcher.borrow(), system_dark);
        });
        let weak = window.as_weak();
        let switcher = settings.clone();
        window.on_mode_toggle(move || {
            let Some(window) = weak.upgrade() else { return };
            {
                let mut s = switcher.borrow_mut();
                s.mode = ytm_rs::android::settings::next_mode(s.mode);
                save_settings(&s);
            }
            apply_theme_from_settings(&window, &switcher.borrow(), system_dark);
        });
    }

    // Task 11's bridge clock. It drains the backend's answers and checks whether an
    // image arrived roughly thirty times a second; it does no JNI and nothing else, and
    // the Slint scene repaints only when the published model actually changed (02 §3).
    // Kept in a local so the timer lives for the whole event loop.
    let _frame_timer = if let (Some(controller), Some(images)) = (controller, images) {
        let weak = window.as_weak();
        let settings_store = settings.clone();
        let battery = battery_exempt.clone();
        // Task 20: the overlay flags, so the player state is published with the truth about
        // whether Now Playing and the queue sheet are open.
        let now_state = now_open.clone();
        let queue_state = queue_open.clone();
        let timer = Rc::new(slint::Timer::default());
        // Hand the frame timer to the lifecycle listener so a resume can re-arm it (see the
        // `resume_timer` comment next to `rate_listener`).
        *resume_timer.borrow_mut() = Some(timer.clone());
        // Task 21: the lyrics screen publishes its clock every tick, but rebuilds its
        // line model only when the source changes; this remembers the last generation.
        // While it is open and the song is playing the tick runs at ~125 Hz so the
        // karaoke sweep flows instead of stepping at the UI's idle 30 Hz.
        let mut lyrics_generation = u64::MAX;
        // Diagnostic (debug only): a heartbeat so a device run can tell whether the frame
        // timer is still firing after a resume.
        #[cfg(debug_assertions)]
        let mut tick_count: u64 = 0;
        let ticker = timer.clone();
        // Artwork arrives in bursts (six downloads at a time). Republishing the Home
        // model per picture would replace the shelves under the finger, so a burst is
        // coalesced: the page is rewritten once it has been quiet for 250 ms. A new
        // backend answer (a chip, a retry) is published at once.
        let mut artwork_pending = false;
        let mut artwork_quiet_since = std::time::Instant::now();
        // Task 22: the media snapshot's own clock and what was last sent to Kotlin. It
        // emits only changes, never a call per frame (02 §4).
        let mut media_publisher = ytm_rs::android::media::Publisher::new();
        let media_started = std::time::Instant::now();
        // The animated cover of the song on Now Playing (Settings › Playback), and the
        // latest frame of it. Started only while the setting is on and Now Playing is
        // open; dropped when either stops or the song changes.
        let mut cover_clip: Option<ytm_rs::android::cover_clip::CoverClip> = None;
        let mut cover_frame: Option<slint::Image> = None;
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(33), move || {
            #[cfg(debug_assertions)]
            {
                tick_count += 1;
                if tick_count % 150 == 0 {
                    log::info!("ui: tick {tick_count} (the frame timer is running)");
                }
            }
            let drained = controller.drain();
            // The search box's debounce is a deadline in the controller, not a second
            // timer: this same tick sends its `Req::Suggest` once the pause has passed.
            // From task 21 it also keeps the open lyrics panel's clock moving.
            let ticked = controller.tick();
            let changed = drained || ticked;
            // Task 22: tell the notification, lock screen and Bluetooth controls what is
            // playing. The artwork file is the one task 11 already cached; a miss starts
            // its download and a later frame publishes the track again with the file.
            if ytm_rs::android::media::ready() {
                use ytm_rs::android::media::{Snapshot, Track};
                let view = controller.playback();
                let art = view.artwork.as_deref().and_then(|url| {
                    // Only a file whose 512 px decode already succeeded: the pipeline writes
                    // it before decoding, so a frame that raced the write would read a short
                    // file. `get` starts the download on a miss and returns it on a later
                    // frame, which republishes the track with the artwork (task 11, task 22).
                    if images.get(url, 512).is_some() {
                        images.cached_file(url)
                    } else {
                        None
                    }
                });
                let track = if view.has_queue {
                    Some(Track {
                        id: view.track_id,
                        title: view.title,
                        artist: view.artist,
                        album: view.album,
                        art,
                        duration_ms: view.duration_ms,
                    })
                } else {
                    None
                };
                let snapshot = Snapshot {
                    track,
                    playing: view.playing,
                    position_ms: view.position_ms,
                    index: view.index,
                    len: view.len,
                };
                for update in media_publisher.update(&snapshot, media_started.elapsed()) {
                    ytm_rs::android::media::dispatch(&update);
                }
            }
            if images.take_dirty() {
                artwork_pending = true;
                artwork_quiet_since = std::time::Instant::now();
            }
            let artwork_ready =
                artwork_pending && artwork_quiet_since.elapsed() >= Duration::from_millis(250);
            let clock = controller.lyrics_clock();
            if let Some(window) = weak.upgrade() {
                if changed || artwork_ready {
                    artwork_pending = false;
                    publish_home(&window, &controller, &images);
                    publish_explore(&window, &controller, &images);
                    publish_search(&window, &controller, &images);
                    publish_collection(&window, &controller, &images);
                    publish_artist(&window, &controller, &images);
                    publish_library(&window, &controller, &images);
                    // The account row of Settings follows `Resp::LoggedIn`; this keeps it
                    // in step with the rest of the UI.
                    publish_settings(&window, &settings_store.borrow(), signed_in(Some(&controller)), battery.get(), "");
                }
                // Task 20: the player's clock advances every tick while the mini player or
                // Now Playing is on screen; the queue list is rebuilt only while the
                // overlay is open (the sheet lives there) and something changed, so a long
                // queue is never remade 30 times a second behind a closed overlay.
                publish_player(&window, &controller, &images, now_state.get(), queue_state.get());
                {
                    let view = controller.playback();
                    let wanted = settings_store.borrow().animated_covers
                        && now_state.get()
                        && view.has_queue
                        && !view.track_id.is_empty();
                    if !wanted || cover_clip.as_ref().is_some_and(|c| c.id() != view.track_id) {
                        cover_clip = None;
                        cover_frame = None;
                    }
                    if wanted && cover_clip.is_none() {
                        let track = ytm_rs::android::cover_clip::track_for_lookup(
                            &view.track_id,
                            &view.title,
                            &view.artist,
                            &view.album,
                        );
                        // Capped: the decoder's cost goes with the frame's size.
                        let side = ytm_rs::android::images::dp(340).min(600);
                        cover_clip = Some(ytm_rs::android::cover_clip::CoverClip::start(track, side));
                    }
                    if let Some(clip) = cover_clip.as_mut() {
                        if let Some(frame) = clip.poll(media_started.elapsed().as_secs_f64(), view.playing) {
                            cover_frame = Some(slint::Image::from_rgba8(
                                slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                    &frame.bytes,
                                    frame.width,
                                    frame.height,
                                ),
                            ));
                        }
                    }
                    if let Some(image) = &cover_frame {
                        window.global::<Player>().set_cover(image.clone());
                    }
                }
                if now_state.get() && (changed || artwork_ready) {
                    publish_player_queue(&window, &controller, &images);
                }
                // Task 21: the lyrics clock every tick; its model only when the source
                // actually changed (a new track or a new answer), never per frame.
                let generation = controller.lyrics_generation();
                if generation != lyrics_generation {
                    lyrics_generation = generation;
                    publish_lyrics_model(&window, &controller);
                }
                publish_lyrics_clock(&window, &controller);
                // Task 21 / D5: ask for a redraw on each lyrics tick. Measured on `garnet`
                // (2026-12-09): Slint's Android loop still schedules ~60 Hz for timer-driven
                // content even with the window at 120 Hz, so this does not reach the panel
                // rate by itself; it is kept as the honest "draw as soon as the backend
                // allows" request. The 120 Hz target is recorded as a renderer limitation.
                if clock.open && clock.playing {
                    window.window().request_redraw();
                }
            }
            // Idle at the bridge's 30 Hz; the lyrics screen asks for the panel rate
            // while it animates (07 §4.3), which is what makes the word lighting smooth.
            // Task 21 / D5: the lyrics screen gets the panel rate while it shows.
            ytm_rs::android::frame_rate::set_high(clock.open && clock.playing);
            let wanted = if clock.open && clock.playing { Duration::from_millis(8) } else { Duration::from_millis(33) };
            if ticker.interval() != wanted {
                ticker.set_interval(wanted);
            }
        });
        Some(timer)
    } else {
        None
    };

    if let Err(error) = window.run() {
        log::error!("Slint event loop failed: {error}");
    }
}

/// Writes the navigation state into the `Nav` global after a change, so the `.slint`
/// side only ever reads it (02 §2): the tab on screen, how deep that tab's stack is, the
/// "Stack level N" line and the top page's title. Every callback publishes through here,
/// which is what keeps the level line right when a pop leaves a page below it.
fn publish_nav(nav: &ytm_rs::android::controller::Navigator, shell: &Nav<'_>) {
    shell.set_current_tab(nav.tab() as i32);
    shell.set_stack_depth(nav.depth() as i32);
    let depth = nav.depth() as u64;
    shell.set_depth_label(ytm_rs::android::controller::page_labels(depth).2.into());
    shell.set_top_title(nav.top_title().unwrap_or_default().into());
    shell.set_top_kind(nav.top_kind());
}

/// Writes one preset's tokens for one mode into the `Palette` global (07 §7.3): the
/// loader in the shared library derived them, Rust mutates the properties, and Slint
/// repaints in one frame. The measures (radii, spacing) stay at the global's defaults:
/// no theme changes them (07 §2.1).
fn apply_theme(window: &MainWindow, preset: &ytm_rs::android::theme::Preset, dark: bool) {
    let tokens = preset.tokens(dark);
    let argb = |c: ytm_rs::android::theme::Rgba| slint::Color::from_argb_encoded(c.argb());
    let palette = window.global::<Palette>();
    palette.set_accent(argb(tokens.accent));
    palette.set_accent_pressed(argb(tokens.accent_pressed));
    palette.set_background(argb(tokens.background));
    palette.set_surface(argb(tokens.surface));
    palette.set_surface_elevated(argb(tokens.surface_elevated));
    palette.set_text_primary(argb(tokens.text_primary));
    palette.set_text_secondary(argb(tokens.text_secondary));
    palette.set_text_tertiary(argb(tokens.text_tertiary));
    palette.set_separator(argb(tokens.separator));
    palette.set_control_fill(argb(tokens.control_fill));
    // 07 §7.3's invalidate_themed_caches: a subtree drawn into an offscreen buffer
    // binds its cache-rendering-hint to Palette.theme-generation, so bumping it drops
    // every stale bitmap on the next frame.
    palette.set_theme_generation(palette.get_theme_generation() + 1);
    // The switcher's labels follow the theme; release builds hide them with it.
    let (next, name, mode) = ytm_rs::android::theme::debug_labels(&preset.name, dark);
    window.set_theme_next_label(next.into());
    window.set_theme_name_label(name.into());
    window.set_mode_name_label(mode.into());
}

/// Applies the persisted theme and mode (task 17): the preset the settings name (an
/// unknown id falls back to the default, like the desktop), on the side the mode picks.
fn apply_theme_from_settings(
    window: &MainWindow,
    settings: &ytm_rs::android::settings::Settings,
    system_dark: bool,
) {
    let preset = ytm_rs::android::theme::preset_or_default(&settings.theme_id);
    apply_theme(window, preset, settings.effective_dark(system_dark));
}

/// Saves the settings, logging a failure. The caller turns `false` into the page's note
/// (see [`status_message`]).
fn save_settings(settings: &ytm_rs::android::settings::Settings) -> bool {
    match ytm_rs::android::settings::save(ytm_rs::android::platform::data_dir(), settings) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("settings: couldn't save: {e}");
            false
        }
    }
}

/// The note under the Settings header after a change: empty on success, the failure
/// string when the file could not be written.
fn status_message(saved: bool) -> &'static str {
    if saved { "" } else { ytm_rs::android::settings::labels().save_failed }
}

/// Whether an account is signed in, for the Settings account row.
fn signed_in(controller: Option<&Rc<ytm_rs::android::controller::Controller>>) -> bool {
    controller.is_some_and(|c| c.signed_in())
}

/// Fills the `Settings` global's fixed strings and its models once, before the window
/// runs (the theme names, the about credits and the licences). The live state (the
/// toggles, the selected theme, the account, the battery) is [`publish_settings`]'s job.
fn apply_settings_labels(window: &MainWindow) {
    let labels = ytm_rs::android::settings::labels();
    let g = window.global::<Settings>();
    g.set_title_label(labels.title.into());
    g.set_done_label(labels.done.into());
    g.set_account_label(labels.account.into());
    g.set_sign_in_label(labels.sign_in.into());
    g.set_sign_out_label(labels.sign_out.into());
    g.set_playback_label(labels.playback.into());
    g.set_quality_label(labels.quality.into());
    g.set_downloads_label(labels.downloads.into());
    g.set_appearance_label(labels.appearance.into());
    g.set_mode_label(labels.mode.into());
    g.set_mode_detail(labels.mode_detail.into());
    g.set_theme_label(labels.theme.into());
    g.set_theme_detail(labels.theme_detail.into());
    g.set_battery_label(labels.battery.into());
    g.set_battery_detail(labels.battery_detail.into());
    g.set_battery_open_label(labels.battery_open.into());
    g.set_about_label(labels.about.into());
    g.set_about_tagline(labels.about_tagline.into());
    g.set_version_label(ytm_rs::android::settings::version_label().into());
    g.set_licences_label(labels.licences.into());
    g.set_licences_detail(labels.licences_detail.into());

    let themes: Vec<SharedString> =
        ytm_rs::android::theme::presets().iter().map(|p| p.name.as_str().into()).collect();
    g.set_themes(ModelRc::new(VecModel::from(themes)));

    let credits: Vec<CreditItem> = ytm_rs::android::settings::credits()
        .into_iter()
        .map(|c| CreditItem { title: c.title.into(), detail: c.detail.into() })
        .collect();
    g.set_about_credits(ModelRc::new(VecModel::from(credits)));

    let licences: Vec<LicenceItem> = ytm_rs::android::settings::licences()
        .into_iter()
        .map(|l| LicenceItem { name: l.name.into(), licence: l.licence.into() })
        .collect();
    g.set_licences(ModelRc::new(VecModel::from(licences)));
}

/// Writes the live Settings state into the `Settings` global (task 17): the toggle rows,
/// the selected theme, the mode value and the account and battery lines. Called at
/// startup, after every change, and by the frame clock when the backend says so.
fn publish_settings(
    window: &MainWindow,
    settings: &ytm_rs::android::settings::Settings,
    signed_in: bool,
    battery_exempt: bool,
    status: &str,
) {
    use ytm_rs::android::settings::Toggle;

    let labels = ytm_rs::android::settings::labels();
    let g = window.global::<Settings>();
    let toggle_rows = |section: &[Toggle]| -> ModelRc<SettingToggle> {
        let rows: Vec<SettingToggle> = ytm_rs::android::settings::toggle_views(section, settings)
            .into_iter()
            .map(|t| SettingToggle { key: t.key, title: t.title.into(), detail: t.detail.into(), on: t.on })
            .collect();
        ModelRc::new(VecModel::from(rows))
    };
    g.set_playback_toggles(toggle_rows(&Toggle::PLAYBACK));
    g.set_quality_toggles(toggle_rows(&Toggle::QUALITY));
    g.set_download_toggles(toggle_rows(&Toggle::DOWNLOADS));

    g.set_mode_value(ytm_rs::android::settings::mode_label(settings.mode).into());
    let index = ytm_rs::android::theme::presets().iter().position(|p| p.id == settings.theme_id).unwrap_or(0);
    g.set_selected_theme(index as i32);

    g.set_signed_in(signed_in);
    g.set_account_status((if signed_in { labels.signed_in } else { labels.not_signed_in }).into());
    g.set_account_detail((if signed_in { labels.account_signed_in_detail } else { labels.account_signed_out_detail }).into());

    g.set_battery_exempt(battery_exempt);
    g.set_battery_status((if battery_exempt { labels.battery_exempt } else { labels.battery_optimized }).into());
    g.set_status_message(status.into());
}

/// Fills task 10's `GalleryText` global once, before the window runs. The gallery is a
/// debug page; the strings still come from tr! so a translator sees them, and the
/// state captions follow `ComponentState`'s order.
fn apply_gallery(window: &MainWindow) {
    let labels = ytm_rs::android::components::gallery_labels();
    let gallery = window.global::<GalleryText>();
    gallery.set_title(labels.title.into());
    gallery.set_track_row_title(labels.track_row.into());
    gallery.set_shelf_title(labels.shelf.into());
    gallery.set_collapsing_header_title(labels.collapsing_header.into());
    gallery.set_chip_title(labels.chip.into());
    gallery.set_sheet_title(labels.sheet.into());
    gallery.set_slider_title(labels.slider.into());
    gallery.set_skeleton_title(labels.skeleton.into());
    gallery.set_snackbar_title(labels.snackbar.into());
    gallery.set_tab_bar_title(labels.tab_bar.into());
    gallery.set_mini_player_title(labels.mini_player.into());
    gallery.set_demo_title(labels.demo_title.into());
    gallery.set_demo_artist(labels.demo_artist.into());
    gallery.set_demo_duration(labels.demo_duration.into());
    gallery.set_demo_section(labels.demo_section.into());
    gallery.set_demo_subtitle(labels.demo_subtitle.into());
    gallery.set_demo_chip(labels.demo_chip.into());
    gallery.set_demo_sheet_title(labels.demo_sheet_title.into());
    gallery.set_demo_row_title(labels.demo_row_title.into());
    gallery.set_demo_row_detail(labels.demo_row_detail.into());
    gallery.set_demo_error(labels.demo_error.into());
    gallery.set_demo_message(labels.demo_message.into());
    gallery.set_demo_action(labels.demo_action.into());
    gallery.set_menu_label(labels.menu.into());
    gallery.set_see_all_label(labels.see_all.into());
    gallery.set_play_label(labels.play.into());
    gallery.set_pause_label(labels.pause.into());
    gallery.set_shuffle_label(labels.shuffle.into());
    gallery.set_close_label(labels.close.into());
    gallery.set_next_label(labels.next.into());
    gallery.set_loading_label(labels.loading.into());

    let states: Vec<slint::SharedString> =
        ytm_rs::android::components::gallery_state_labels().iter().map(|s| slint::SharedString::from(*s)).collect();
    gallery.set_state_labels(slint::ModelRc::new(slint::VecModel::from(states)));
    let tabs: Vec<slint::SharedString> =
        ytm_rs::android::controller::tab_labels().iter().map(|s| slint::SharedString::from(*s)).collect();
    gallery.set_tab_labels(slint::ModelRc::new(slint::VecModel::from(tabs)));
}

/// Task 20: the player's fixed strings (the mini player, Now Playing and the queue sheet),
/// through `tr!` in the shared library like every other label.
fn apply_player_labels(window: &MainWindow) {
    let labels = ytm_rs::android::controller::player_labels();
    let p = window.global::<Player>();
    p.set_play_label(labels.play.into());
    p.set_pause_label(labels.pause.into());
    p.set_next_label(labels.next.into());
    p.set_previous_label(labels.previous.into());
    p.set_shuffle_on_label(labels.shuffle_on.into());
    p.set_shuffle_off_label(labels.shuffle_off.into());
    p.set_repeat_off_label(labels.repeat_off.into());
    p.set_repeat_all_label(labels.repeat_all.into());
    p.set_repeat_one_label(labels.repeat_one.into());
    p.set_open_label(labels.open.into());
    p.set_close_label(labels.close.into());
    p.set_queue_label(labels.queue.into());
    p.set_seek_label(labels.seek.into());
    p.set_move_up_label(labels.move_up.into());
    p.set_move_down_label(labels.move_down.into());
    // Task 25: the heart's two accessible names ("Like" / "Remove like").
    p.set_like_label(labels.like.into());
    p.set_unlike_label(labels.unlike.into());
}

/// Task 21: the lyrics screen's fixed strings, through `tr!` in the shared library, and
/// the "Lyrics" label of the Now Playing button that opens it.
fn apply_lyrics_labels(window: &MainWindow) {
    let labels = ytm_rs::android::controller::lyrics_labels();
    let g = window.global::<Lyrics>();
    g.set_empty_label(labels.empty.into());
    g.set_loading_label(labels.loading.into());
    g.set_unsynced_label(labels.unsynced.into());
    g.set_fullscreen_label(labels.fullscreen.into());
    g.set_exit_fullscreen_label(labels.exit_fullscreen.into());
    g.set_close_label(labels.close.into());
    window.global::<Player>().set_lyrics_label(labels.button.into());
}

/// Task 20: writes the player's live state into the `Player` global — the mini player's
/// four values, the Now Playing cover and background, and the seek bar. The cover and the
/// background come from the image pipeline; the background is the 64×64 precomputed blur
/// of 07 §3, keyed by this track's artwork, so it changes with the song for zero per-frame
/// cost (D6: Slint cannot run the blur itself).
fn publish_player(
    window: &MainWindow,
    controller: &ytm_rs::android::controller::Controller,
    images: &ytm_rs::android::images::ImagePipeline,
    now_open: bool,
    queue_open: bool,
) {
    let view = controller.playback();
    let p = window.global::<Player>();
    p.set_has_queue(view.has_queue);
    p.set_playing(view.playing);
    p.set_title(view.title.as_str().into());
    p.set_artist(view.artist.as_str().into());
    // The overlay and the sheet only exist while there is something to show.
    p.set_now_open(now_open && view.has_queue);
    p.set_queue_open(queue_open && now_open && view.has_queue);
    let mut cache = HashMap::new();
    let url = view.artwork.as_deref();
    p.set_artwork(cached_artwork(&mut cache, images, url, ytm_rs::android::images::dp(48)));
    p.set_cover(cached_artwork(&mut cache, images, url, ytm_rs::android::images::dp(340)));
    p.set_background(cached_artwork(&mut cache, images, url, 0));
    let duration = view.duration_ms;
    let seek = if duration == 0 { 0.0 } else { (view.position_ms as f32 / duration as f32).clamp(0.0, 1.0) };
    p.set_seek(seek);
    p.set_position_label(ytm_rs::android::controller::format_time(view.position_ms).into());
    p.set_duration_label(ytm_rs::android::controller::format_time(duration).into());
    p.set_shuffled(view.shuffled);
    p.set_repeat_on(view.repeat_on);
    p.set_repeat_one(view.repeat_one);
    // Task 25: the heart's state for the song on screen (signed in with a song only).
    p.set_liked(view.liked);
    p.set_can_like(view.can_like);
}

/// Task 20: rebuilds the queue sheet's model from the controller. Called when the queue
/// actually changed (a track, a move, a radio top-up), never every tick.
fn publish_player_queue(
    window: &MainWindow,
    controller: &ytm_rs::android::controller::Controller,
    images: &ytm_rs::android::images::ImagePipeline,
) {
    let items = controller.queue();
    let mut cache = HashMap::new();
    let rows: Vec<QueueItem> = items
        .iter()
        .map(|item| QueueItem {
            title: item.title.as_str().into(),
            artist: item.artist.as_str().into(),
            artwork: cached_artwork(&mut cache, images, item.artwork.as_deref(), ytm_rs::android::images::dp(48)),
            current: item.current,
        })
        .collect();
    window.global::<Player>().set_queue(ModelRc::new(VecModel::from(rows)));
}

/// Task 21: rebuilds the lyrics model from the controller. Called only when the source
/// changes (a new track or a new answer), never every frame: a long song's lines would
/// otherwise be cloned and re-serialised on every tick.
fn publish_lyrics_model(window: &MainWindow, controller: &ytm_rs::android::controller::Controller) {
    let view = controller.lyrics();
    let g = window.global::<Lyrics>();
    g.set_synced(view.synced);
    g.set_word_synced(view.word_synced);
    g.set_source_label(view.source_label.as_str().into());
    g.set_sync_label(view.sync_label.as_str().into());
    g.set_plain(view.plain.as_str().into());
    let lines: Vec<LyricLine> = view
        .lines
        .iter()
        .map(|line| LyricLine {
            text: line.text.as_str().into(),
            translation: line.translation.as_str().into(),
            roman: line.roman.as_str().into(),
            start_ms: line.start_ms as i32,
            end_ms: line.end_ms as i32,
            instrumental: line.instrumental,
            agent: line.agent.as_str().into(),
            words: ModelRc::new(VecModel::from(
                line.words
                    .iter()
                    .map(|word| LyricWord {
                        text: word.text.as_str().into(),
                        start_ms: word.start_ms as i32,
                        end_ms: word.end_ms as i32,
                        bg: word.bg,
                    })
                    .collect::<Vec<_>>(),
            )),
        })
        .collect();
    g.set_lines(ModelRc::new(VecModel::from(lines)));
}

/// Task 21: the lyrics panel's live state, small and cheap enough to publish every tick —
/// opening/loading, the smoothed clock and the active line.
fn publish_lyrics_clock(window: &MainWindow, controller: &ytm_rs::android::controller::Controller) {
    let clock = controller.lyrics_clock();
    let g = window.global::<Lyrics>();
    g.set_open(clock.open);
    g.set_loading(clock.loading);
    g.set_error(clock.error.unwrap_or_default().into());
    g.set_position_ms(clock.position_ms as i32);
    g.set_active(clock.active);
}

/// Writes the controller's Home view into the `Home` global (task 11). Each card and row
/// carries the decoded artwork if the pipeline already has it; the misses are requested
/// as a side effect and arrive on a later frame. A local cache keeps one `slint::Image`
/// per URL, so the same cover shown in two shelves is copied once and shared.
fn publish_home(
    window: &MainWindow,
    controller: &ytm_rs::android::controller::Controller,
    images: &ytm_rs::android::images::ImagePipeline,
) {
    let view = controller.home();
    let shelves = build_shelves(&view.shelves, images);

    let home = window.global::<Home>();
    home.set_loading(view.loading);
    home.set_loading_more(view.loading_more);
    home.set_has_more(view.has_more);
    home.set_error(view.error.unwrap_or_default().into());
    home.set_selected_chip(view.chips.iter().position(|chip| chip.selected).map_or(-1, |i| i as i32));
    let chips: Vec<SharedString> = view.chips.iter().map(|chip| chip.title.as_str().into()).collect();
    home.set_chips(ModelRc::new(VecModel::from(chips)));
    home.set_shelves(ModelRc::new(VecModel::from(shelves)));
}

/// Turns the controller's shelf views into the Slint model Home and the mood page both
/// bind, sharing one decoded `slint::Image` per URL through a local cache.
fn build_shelves(
    shelves: &[ytm_rs::android::controller::HomeShelfView],
    images: &ytm_rs::android::images::ImagePipeline,
) -> Vec<HomeShelf> {
    use ytm_rs::android::controller::HomeSection;

    let mut cache = HashMap::new();
    shelves
        .iter()
        .map(|shelf| match &shelf.section {
            HomeSection::Cards(cards) => {
                let items: Vec<ShelfItem> = cards
                    .iter()
                    .map(|card| ShelfItem {
                        title: card.title.as_str().into(),
                        subtitle: card.subtitle.as_str().into(),
                        artwork: cached_artwork(&mut cache, images, card.thumb.as_deref(), ytm_rs::android::images::dp(152)),
                    })
                    .collect();
                HomeShelf {
                    title: shelf.title.as_str().into(),
                    kind: 0,
                    cards: ModelRc::new(VecModel::from(items)),
                    rows: ModelRc::new(VecModel::from(Vec::<RowItem>::new())),
                }
            }
            HomeSection::Songs(rows) => {
                let items: Vec<RowItem> = rows
                    .iter()
                    .map(|row| RowItem {
                        title: row.title.as_str().into(),
                        artist: row.artist.as_str().into(),
                        duration: row.duration.as_str().into(),
                        artwork: cached_artwork(&mut cache, images, row.thumb.as_deref(), ytm_rs::android::images::dp(48)),
                    })
                    .collect();
                HomeShelf {
                    title: shelf.title.as_str().into(),
                    kind: 1,
                    cards: ModelRc::new(VecModel::from(Vec::<ShelfItem>::new())),
                    rows: ModelRc::new(VecModel::from(items)),
                }
            }
        })
        .collect()
}

/// Writes the controller's Explore and mood views into the `Explore` global (task 13):
/// the catalogues, the mood groups and the page the open mood holds. Like Home, each
/// card and row carries the decoded artwork if the pipeline has it.
fn publish_explore(
    window: &MainWindow,
    controller: &ytm_rs::android::controller::Controller,
    images: &ytm_rs::android::images::ImagePipeline,
) {
    let view = controller.explore();
    let mut cache = HashMap::new();
    let new_releases: Vec<ShelfItem> = view
        .new_albums
        .iter()
        .map(|card| ShelfItem {
            title: card.title.as_str().into(),
            subtitle: card.subtitle.as_str().into(),
            artwork: cached_artwork(&mut cache, images, card.thumb.as_deref(), ytm_rs::android::images::dp(152)),
        })
        .collect();
    let top: Vec<RowItem> = view
        .top
        .iter()
        .map(|row| RowItem {
            title: row.title.as_str().into(),
            artist: row.artist.as_str().into(),
            duration: row.duration.as_str().into(),
            artwork: cached_artwork(&mut cache, images, row.thumb.as_deref(), ytm_rs::android::images::dp(48)),
        })
        .collect();
    let charts: Vec<ShelfItem> = view
        .charts
        .iter()
        .map(|card| ShelfItem {
            title: card.title.as_str().into(),
            subtitle: card.subtitle.as_str().into(),
            artwork: cached_artwork(&mut cache, images, card.thumb.as_deref(), ytm_rs::android::images::dp(152)),
        })
        .collect();
    let groups: Vec<MoodGroup> = view
        .moods
        .iter()
        .map(|group| MoodGroup {
            title: group.title.as_str().into(),
            moods: ModelRc::new(VecModel::from(
                group
                    .moods
                    .iter()
                    .map(|mood| MoodItem { title: mood.title.as_str().into(), stripe: argb_color(mood.color) })
                    .collect::<Vec<_>>(),
            )),
        })
        .collect();

    let mood = controller.mood();
    let mood_shelves = build_shelves(&mood.shelves, images);

    let explore = window.global::<Explore>();
    explore.set_loading(view.loading);
    explore.set_error(view.error.unwrap_or_default().into());
    explore.set_new_releases(ModelRc::new(VecModel::from(new_releases)));
    explore.set_top_songs(ModelRc::new(VecModel::from(top)));
    explore.set_charts(ModelRc::new(VecModel::from(charts)));
    explore.set_mood_groups(ModelRc::new(VecModel::from(groups)));
    explore.set_mood_title(mood.title.into());
    explore.set_mood_loading(mood.loading);
    explore.set_mood_error(mood.error.unwrap_or_default().into());
    explore.set_mood_shelves(ModelRc::new(VecModel::from(mood_shelves)));
}

/// A YouTube stripe colour (ARGB) as a Slint colour. The desktop drops the alpha byte the
/// same way (`Color32::from_rgb`), so a mood's stripe is always opaque.
fn argb_color(argb: u32) -> slint::Color {
    slint::Color::from_rgb_u8((argb >> 16) as u8, (argb >> 8) as u8, argb as u8)
}

/// One card of a controller view as a Slint shelf item, sharing the decoded artwork
/// through the caller's cache.
fn card_item(
    card: &ytm_rs::android::controller::HomeCardView,
    images: &ytm_rs::android::images::ImagePipeline,
    cache: &mut HashMap<(Option<String>, u32), slint::Image>,
    px: u32,
) -> ShelfItem {
    ShelfItem {
        title: card.title.as_str().into(),
        subtitle: card.subtitle.as_str().into(),
        artwork: cached_artwork(cache, images, card.thumb.as_deref(), px),
    }
}

/// One song of a controller view as a Slint row, artwork included.
fn row_item(
    row: &ytm_rs::android::controller::HomeRowView,
    images: &ytm_rs::android::images::ImagePipeline,
    cache: &mut HashMap<(Option<String>, u32), slint::Image>,
) -> RowItem {
    RowItem {
        title: row.title.as_str().into(),
        artist: row.artist.as_str().into(),
        duration: row.duration.as_str().into(),
        artwork: cached_artwork(cache, images, row.thumb.as_deref(), ytm_rs::android::images::dp(48)),
    }
}

fn card_items(
    cards: &[ytm_rs::android::controller::HomeCardView],
    images: &ytm_rs::android::images::ImagePipeline,
    cache: &mut HashMap<(Option<String>, u32), slint::Image>,
) -> Vec<ShelfItem> {
    cards.iter().map(|card| card_item(card, images, cache, ytm_rs::android::images::dp(152))).collect()
}

fn row_items(
    rows: &[ytm_rs::android::controller::HomeRowView],
    images: &ytm_rs::android::images::ImagePipeline,
    cache: &mut HashMap<(Option<String>, u32), slint::Image>,
) -> Vec<RowItem> {
    rows.iter().map(|row| row_item(row, images, cache)).collect()
}

/// Writes the controller's Search view into the `Search` global (task 14): the box's
/// text, the debounced suggestions (with the account's recents), the result tabs' scope
/// and the sections. Like Home and Explore, artwork is shared through a local cache.
fn publish_search(
    window: &MainWindow,
    controller: &ytm_rs::android::controller::Controller,
    images: &ytm_rs::android::images::ImagePipeline,
) {
    let view = controller.search();
    let search = window.global::<Search>();
    // The field is two-way bound to this property; writing the same text back would
    // fight the cursor, so it is only written when it actually changed (a clear, a
    // submit's trim, or a picked suggestion).
    if search.get_query().as_str() != view.query.as_str() {
        search.set_query(view.query.as_str().into());
    }
    search.set_editing(view.editing);
    search.set_has_results(view.has_results);
    search.set_signed_in(view.signed_in);
    search.set_scope(view.scope);
    search.set_loading(view.results.loading);
    search.set_error(view.results.error.clone().unwrap_or_default().into());
    search.set_empty(view.is_empty());

    let mut cache = HashMap::new();
    let terms: Vec<SuggestTerm> = view
        .suggestions
        .iter()
        .map(|term| SuggestTerm { text: term.text.as_str().into(), removable: term.removable })
        .collect();
    search.set_suggestions(ModelRc::new(VecModel::from(terms)));
    search.set_hits(ModelRc::new(VecModel::from(card_items(&view.hits, images, &mut cache))));

    let top: Vec<ShelfItem> =
        view.results.top.iter().map(|card| card_item(card, images, &mut cache, ytm_rs::android::images::dp(96))).collect();
    search.set_top_items(ModelRc::new(VecModel::from(top)));
    search.set_songs(ModelRc::new(VecModel::from(row_items(&view.results.songs, images, &mut cache))));
    search.set_albums(ModelRc::new(VecModel::from(card_items(&view.results.albums, images, &mut cache))));
    search.set_artists(ModelRc::new(VecModel::from(card_items(&view.results.artists, images, &mut cache))));
    search.set_playlists(ModelRc::new(VecModel::from(card_items(&view.results.playlists, images, &mut cache))));
    search.set_podcasts(ModelRc::new(VecModel::from(card_items(&view.results.podcasts, images, &mut cache))));
    search.set_videos(ModelRc::new(VecModel::from(row_items(&view.results.videos, images, &mut cache))));
    search.set_episodes(ModelRc::new(VecModel::from(row_items(&view.results.episodes, images, &mut cache))));
}

/// Opens an album/playlist/artist page from a tapped card (task 15): the shell page is
/// pushed, the controller is told, and the navigation and the page's global are
/// republished. The page then loads through `Resp::Collection`/`Resp::Artist`.
fn open_page(
    nav: &ytm_rs::android::controller::Navigator,
    weak: &slint::Weak<MainWindow>,
    controller: &ytm_rs::android::controller::Controller,
    images: &ytm_rs::android::images::ImagePipeline,
    page: ytm_rs::android::controller::PageRef,
    title: &str,
) {
    if page.is_artist() {
        nav.push_artist(page.id().to_owned());
        controller.open_artist(page.id(), title);
    } else {
        nav.push_collection(page.clone());
        controller.open_collection(&page);
    }
    if let Some(window) = weak.upgrade() {
        publish_nav(nav, &window.global::<Nav>());
        publish_collection(&window, controller, images);
        publish_artist(&window, controller, images);
    }
}

/// Writes the controller's album/playlist view into the `Collection` global (task 15): the
/// header, the Save button and the virtualised track list. Artwork goes through the image
/// pipeline like every other picture.
fn publish_collection(
    window: &MainWindow,
    controller: &ytm_rs::android::controller::Controller,
    images: &ytm_rs::android::images::ImagePipeline,
) {
    let view = controller.collection();
    let collection = window.global::<Collection>();
    collection.set_loading(view.loading);
    collection.set_error(view.error.unwrap_or_default().into());
    collection.set_kind_label(view.kind_label.into());
    collection.set_title(view.title.into());
    collection.set_subtitle(view.subtitle.into());
    collection.set_artwork(single_artwork(images, view.artwork.as_deref(), ytm_rs::android::images::dp(228)));
    collection.set_description(view.description.unwrap_or_default().into());
    collection.set_more(view.more);
    collection.set_can_save(view.can_save);
    collection.set_saved(view.saved);
    collection.set_scroll_y(view.scroll_y as f32);
    // Task 24: the Download button reads as in progress while this collection's run is on
    // its way. The note is not touched here: it is set when the button is tapped.
    collection.set_downloading(controller.collection_download_active());
    let mut cache = HashMap::new();
    let rows: Vec<RowItem> = view.rows.iter().map(|row| row_item(row, images, &mut cache)).collect();
    collection.set_rows(ModelRc::new(VecModel::from(rows)));
}

/// Writes the controller's artist view into the `Artist` global (task 15): the hero, the
/// actions, the top songs and the related shelves.
fn publish_artist(
    window: &MainWindow,
    controller: &ytm_rs::android::controller::Controller,
    images: &ytm_rs::android::images::ImagePipeline,
) {
    let view = controller.artist();
    let artist = window.global::<Artist>();
    artist.set_loading(view.loading);
    artist.set_error(view.error.unwrap_or_default().into());
    artist.set_name(view.name.into());
    artist.set_banner(single_artwork(images, view.banner.as_deref(), ytm_rs::android::images::dp(412)));
    artist.set_subscribers(view.subscribers.into());
    artist.set_description(view.description.unwrap_or_default().into());
    artist.set_can_subscribe(view.can_subscribe);
    artist.set_subscribed(view.subscribed);
    artist.set_scroll_y(view.scroll_y as f32);
    let mut cache = HashMap::new();
    let rows: Vec<RowItem> = view.rows.iter().map(|row| row_item(row, images, &mut cache)).collect();
    artist.set_rows(ModelRc::new(VecModel::from(rows)));
    artist.set_albums(ModelRc::new(VecModel::from(card_items(&view.albums, images, &mut cache))));
    artist.set_library(ModelRc::new(VecModel::from(card_items(&view.library, images, &mut cache))));
    artist.set_playlists(ModelRc::new(VecModel::from(card_items(&view.playlists, images, &mut cache))));
    artist.set_similar(ModelRc::new(VecModel::from(card_items(&view.similar, images, &mut cache))));
}

/// Writes the controller's Library view into the `Library` global (task 16): the eight
/// tabs, the local filter and sort, the per-tab state and the items. The grid's cards are
/// paired into two-card rows for the virtualised list; artwork goes through the pipeline
/// like every other picture.
fn publish_library(
    window: &MainWindow,
    controller: &ytm_rs::android::controller::Controller,
    images: &ytm_rs::android::images::ImagePipeline,
) {
    let view = controller.library();
    let library = window.global::<Library>();
    // Task 25: the selected chip is its position in the filtered row, not the tab's own
    // index (the Podcasts chip may be missing), so the highlight follows the chip. The
    // model's iterator yields its rows by value.
    let selected = library
        .get_tab_ids()
        .iter()
        .position(|tab| tab == view.tab)
        .unwrap_or(0);
    library.set_selected_tab(selected as i32);
    library.set_loading(view.loading);
    library.set_error(view.error.unwrap_or_default().into());
    library.set_signed_out(view.signed_out);
    library.set_grid(view.grid);
    // The field is two-way bound to this property; writing the same text back would fight
    // the cursor, so it is only written when it actually changed (a tab switch, a clear).
    if library.get_filter().as_str() != view.filter.as_str() {
        library.set_filter(view.filter.as_str().into());
    }
    library.set_shown(view.shown as i32);
    library.set_total(view.total as i32);
    library.set_empty(view.empty);
    library.set_no_matches(view.no_matches);
    library.set_empty_label(view.empty_label.into());
    library.set_sort_label(ytm_rs::android::controller::library_sort_label(view.sort).into());
    library.set_filter_count(ytm_rs::android::controller::library_filter_count(view.shown, view.total).into());

    // Task 24: the Downloads tab's progress cards and which row delegate to draw. The tab
    // index is the controller's own, so the page does not guess.
    let downloads_tab = view.tab == ytm_rs::android::controller::LibTab::Downloads.index() as i32;
    library.set_downloads_tab(downloads_tab);
    // Task 25: the Uploads tab's "Upload music" button, and the line the last pick left
    // behind ("Upload complete (2)…"). The text is only written when it changed, so a
    // repaint is not spent on an identical string.
    library.set_uploads_tab(view.tab == ytm_rs::android::controller::LibTab::Uploads.index() as i32);
    let upload_status = controller.upload_status();
    if library.get_upload_status().as_str() != upload_status {
        library.set_upload_status(upload_status.into());
    }
    let runs: Vec<DownloadRunItem> = controller
        .download_runs()
        .into_iter()
        .map(|r| DownloadRunItem {
            key: r.key.into(),
            title: r.title.into(),
            count: r.count.into(),
            progress: r.progress,
            failed: r.failed,
            cancelled: r.cancelled,
        })
        .collect();
    library.set_download_runs(ModelRc::new(VecModel::from(runs)));

    let mut cache = HashMap::new();
    let rows: Vec<RowItem> = view.rows.iter().map(|row| row_item(row, images, &mut cache)).collect();
    library.set_rows(ModelRc::new(VecModel::from(rows)));

    let grid_rows: Vec<LibGridRow> = view
        .cards
        .chunks(2)
        .map(|pair| {
            let left = &pair[0];
            let right = pair.get(1);
            let left_artwork = cached_artwork(&mut cache, images, left.thumb.as_deref(), ytm_rs::android::images::dp(168));
            let right_title: SharedString = right.map(|card| card.title.as_str().into()).unwrap_or_default();
            let right_subtitle: SharedString = right.map(|card| card.subtitle.as_str().into()).unwrap_or_default();
            let right_artwork = right
                .map(|card| cached_artwork(&mut cache, images, card.thumb.as_deref(), ytm_rs::android::images::dp(168)))
                .unwrap_or_default();
            LibGridRow {
                left_title: left.title.as_str().into(),
                left_subtitle: left.subtitle.as_str().into(),
                left_artwork,
                right_title,
                right_subtitle,
                right_artwork,
                has_right: right.is_some(),
            }
        })
        .collect();
    library.set_grid_rows(ModelRc::new(VecModel::from(grid_rows)));
}

/// Task 25: the Library's chip row. Every tab of `LibTab::ALL`, minus the Podcasts one
/// while Settings › Show podcasts is off (the desktop filters the same way in
/// `ui/pages.rs`), written as the chip labels plus the `LibTab` each chip stands for —
/// the ids live in `library_tab_ids`, so hiding a chip cannot shift the mapping. Called
/// at startup and on that toggle; never per frame (02 §4).
fn publish_library_tabs(window: &MainWindow, show_podcasts: bool, ids: &Rc<RefCell<Vec<usize>>>) {
    use ytm_rs::android::controller::LibTab;
    let tabs: Vec<(usize, SharedString)> = LibTab::ALL
        .iter()
        .copied()
        .filter(|tab| show_podcasts || *tab != LibTab::Podcasts)
        .map(|tab| (tab.index(), SharedString::from(tab.label())))
        .collect();
    *ids.borrow_mut() = tabs.iter().map(|(index, _)| *index).collect();
    let labels: Vec<SharedString> = tabs.into_iter().map(|(_, label)| label).collect();
    window
        .global::<Library>()
        .set_tabs(ModelRc::new(VecModel::from(labels)));
}

/// One decoded picture for a page header (album art, artist banner), through the pipeline.
fn single_artwork(images: &ytm_rs::android::images::ImagePipeline, url: Option<&str>, px: u32) -> slint::Image {
    let mut cache = HashMap::new();
    cached_artwork(&mut cache, images, url, px)
}

/// Fills task 11's virtualised list (`Home.list-rows`) from the controller. Like Home, it
/// shares one `slint::Image` per distinct thumbnail, so 5,000 rows are 5,000 cheap handles
/// over a handful of decoded covers, not 5,000 copies of the pixels. Debug-only today
/// (the stress probe); tasks 15-16's album and Library lists will call it for real.
#[cfg(debug_assertions)]
fn publish_list(
    window: &MainWindow,
    controller: &ytm_rs::android::controller::Controller,
    images: &ytm_rs::android::images::ImagePipeline,
) {
    let rows = controller.list();
    let mut cache = HashMap::new();
    let items: Vec<RowItem> = rows
        .iter()
        .map(|row| RowItem {
            title: row.title.as_str().into(),
            artist: row.artist.as_str().into(),
            duration: row.duration.as_str().into(),
            artwork: cached_artwork(&mut cache, images, row.thumb.as_deref(), ytm_rs::android::images::dp(48)),
        })
        .collect();
    let home = window.global::<Home>();
    home.set_list_title(controller.list_title().into());
    home.set_list_rows(ModelRc::new(VecModel::from(items)));
}

/// One decoded picture as a `slint::Image`, shared by every call site's local cache.
///
/// The local `cache` only lives for one `publish_*` call, so across frames it never hit:
/// every tick built a fresh `slint::Image` from pixels, Slint re-uploaded the texture and
/// invalidated the whole window — capping the app at ~78 fps instead of the panel rate
/// (measured on `garnet`, 2026-12-09). This per-thread cache keeps the handle, so Slint
/// reuses the texture and partial rendering can limit repaints to what actually changed.
/// It is bounded: past 32 entries it starts over, which costs one re-upload, not memory.
/// A picture that is not decoded yet is not cached, so the one that lands later replaces
/// the placeholder instead of being remembered as "missing".
fn cached_artwork(
    cache: &mut HashMap<(Option<String>, u32), slint::Image>,
    images: &ytm_rs::android::images::ImagePipeline,
    url: Option<&str>,
    px: u32,
) -> slint::Image {
    thread_local! {
        static SHARED: RefCell<HashMap<(Option<String>, u32), slint::Image>> = RefCell::new(HashMap::new());
    }
    let key = (url.map(str::to_owned), px);
    if let Some(image) = cache.get(&key) {
        return image.clone();
    }
    let image = match SHARED.with(|shared| shared.borrow().get(&key).cloned()) {
        Some(image) => image,
        None => match url.and_then(|url| images.get(url, px)) {
            Some(decoded) => {
                let built = slint::Image::from_rgba8(slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                    &decoded.rgba,
                    decoded.width,
                    decoded.height,
                ));
                SHARED.with(|shared| {
                    let mut shared = shared.borrow_mut();
                    if shared.len() >= 32 {
                        shared.clear();
                    }
                    shared.insert(key.clone(), built.clone());
                });
                built
            }
            None => slint::Image::default(),
        },
    };
    cache.insert(key, image.clone());
    image
}
