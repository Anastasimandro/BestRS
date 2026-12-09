fn main() {
    let manifest_dir =
        std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let main_slint = manifest_dir.join("../ui/android/main.slint");
    let palette_slint = manifest_dir.join("../ui/android/palette.slint");
    // The shell's structure (task 09): the shell itself and the navigation primitives
    // it and the pages share.
    let shell_slint = manifest_dir.join("../ui/android/shell.slint");
    let nav_slint = manifest_dir.join("../ui/android/nav.slint");
    // Home and the shared virtualised list (task 11).
    let home_slint = manifest_dir.join("../ui/android/home.slint");
    // Explore, its mood groups and the mood page (task 13).
    let explore_slint = manifest_dir.join("../ui/android/explore.slint");
    // Search, its suggestion panel and its result tabs (task 14).
    let search_slint = manifest_dir.join("../ui/android/search.slint");
    // The album/playlist and artist pages (task 15).
    let collection_slint = manifest_dir.join("../ui/android/collection.slint");
    // The eight-tab Library with its local filter and sort (task 16).
    let library_slint = manifest_dir.join("../ui/android/library.slint");
    // Settings: account, playback, quality, downloads, appearance, battery, about and
    // licences (task 17).
    let settings_slint = manifest_dir.join("../ui/android/settings.slint");
    // Now Playing, the mini player's binding and the queue sheet (task 20).
    let player_slint = manifest_dir.join("../ui/android/player.slint");
    // The lyrics screen and its karaoke delegates (task 21).
    let lyrics_slint = manifest_dir.join("../ui/android/lyrics.slint");
    let components_dir = manifest_dir.join("../ui/android/components");
    let theme_dir = manifest_dir.join("../ui/android/theme");
    let fonts_dir = manifest_dir.join("../assets/fonts");

    println!("cargo:rerun-if-changed={}", main_slint.display());
    println!("cargo:rerun-if-changed={}", palette_slint.display());
    println!("cargo:rerun-if-changed={}", shell_slint.display());
    println!("cargo:rerun-if-changed={}", nav_slint.display());
    println!("cargo:rerun-if-changed={}", home_slint.display());
    println!("cargo:rerun-if-changed={}", explore_slint.display());
    println!("cargo:rerun-if-changed={}", search_slint.display());
    println!("cargo:rerun-if-changed={}", collection_slint.display());
    println!("cargo:rerun-if-changed={}", library_slint.display());
    println!("cargo:rerun-if-changed={}", settings_slint.display());
    println!("cargo:rerun-if-changed={}", player_slint.display());
    println!("cargo:rerun-if-changed={}", lyrics_slint.display());
    // The component library (task 10): every file under ui/android/components.
    println!("cargo:rerun-if-changed={}", components_dir.display());
    // The typography global and the Inter cuts it embed (task 08).
    println!("cargo:rerun-if-changed={}", theme_dir.display());
    println!("cargo:rerun-if-changed={}", fonts_dir.display());

    // 16 KB page sizes are required by Android 15+ and by Google Play. The NDK r27
    // still defaults to 4 KB, so ask the linker explicitly.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384");
        // Task 21 / D5: `ANativeWindow_setFrameRate` (called from `src/android/frame_rate.rs`)
        // lives in libnativewindow.so (verified in NDK r30: the symbol is
        // `ANativeWindow_setFrameRate@@LIBNATIVEWINDOW`), not libandroid.so. Without it in
        // the cdylib's DT_NEEDED list the loader cannot resolve the symbol and `dlopen` of
        // libbestrs_android.so fails ("cannot locate symbol ANativeWindow_setFrameRate")
        // before android_main ever runs.
        println!("cargo:rustc-link-lib=nativewindow");
    }

    slint_build::compile(&main_slint).expect("failed to compile ui/android/main.slint");
}
