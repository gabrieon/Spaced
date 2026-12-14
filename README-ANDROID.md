# SquirrelDisk for Android

The Android app is the same code as the desktop app: the same window, the same
scan, the same "What can I delete?" list and the same AI box. Android only
needs a different start function (`android_main` in `src/lib.rs`), because
Android calls a shared library and not a `.exe`.

## What you need on the build machine

1. Android SDK with `platforms;android-35` and `build-tools;36.0.0`.
2. Android NDK r29 (API 35 is its highest level).
3. Rust targets:
   ```
   rustup target add aarch64-linux-android x86_64-linux-android
   ```
4. `cargo apk` (the patched build that works with eframe 0.36):
   ```
   cargo install --git https://github.com/parasyte/cargo-apk.git \
     --rev 282639508eeed7d73f2e1eaeea042da2716436d5 cargo-apk
   ```

## Build

```sh
export ANDROID_HOME=/path/to/Android/Sdk
export ANDROID_NDK_ROOT=$ANDROID_HOME/ndk/29.0.14206865
cargo apk build --lib --target aarch64-linux-android   # phones: arm64
cargo apk build --lib --target x86_64-linux-android    # emulator
```

The APK lands in `target/debug/apk/squirreldisk.apk`.

## Install

```sh
adb install -r target/debug/apk/squirreldisk.apk
```

## A note about disk access on Android

Android does not let an app read every file by default. SquirrelDisk asks for
"All files access" (`MANAGE_EXTERNAL_STORAGE`). After you install the app, give
it this access:

- Settings > Apps > SquirrelDisk > Permissions > All files access, or
- `adb shell appops set com.squirreldisk.app MANAGE_EXTERNAL_STORAGE allow`

Without it, the app can only scan its own folder. Android also hides some
system files from every app, so the phone numbers will not match the desktop
numbers for the same storage.

## Signing

`cargo apk build` signs the debug APK with a debug key. For a release APK, add
your key under `[package.metadata.android.signing.release]` in `Cargo.toml`.
