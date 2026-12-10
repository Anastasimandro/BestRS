plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "io.bestrs"
    compileSdk = 36
    // Matches the NDK that CI installs and cargo-ndk uses. Gradle needs it to strip
    // the prebuilt Rust library; the Rust build itself is done by cargo-ndk.
    // r30 because skia-bindings' prebuilt Skia is compiled against libc++ 21.
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "io.bestrs"
        minSdk = 26
        targetSdk = 36
        versionCode = 20002
        versionName = "2.0.2"
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }

    buildTypes {
        debug { isDebuggable = true }
        release {
            // The Rust .so is already stripped; there is no Java code to shrink yet.
            isMinifyEnabled = false
            isShrinkResources = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }

    packaging {
        // Required for 16 KB page sizes: native libraries stay uncompressed and aligned.
        jniLibs { useLegacyPackaging = false }
        resources { excludes += "/META-INF/{AL2.0,LGPL2.1}" }
    }
    buildFeatures { buildConfig = true }
}

dependencies {
    // Task 00 needed no AndroidX: MainActivity is the framework's NativeActivity.
    // Task 05 adds it for FileProvider: the log share sheet needs a content:// URI, and
    // FileProvider is the component that serves one file to one app at a time. (05 §4.2
    // already names this dependency for phase 4's NotificationCompat.MediaStyle.)
    implementation("androidx.core:core-ktx:1.15.0")
    // Task 22: `NotificationCompat.MediaStyle` and `MediaSessionCompat.Token`. The
    // session itself is the framework's `android.media.session.MediaSession`; Media3 is
    // not used, because it expects its own Player and here the player is Rust (05 §4.2).
    implementation("androidx.media:media:1.7.0")
}
