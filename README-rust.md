# EMWebShare

A native egui host for sharing files and chat over a local network. Each browser uses the bundled client in `web/`; no second app or internet service is needed. Choose a port (`0` picks an available port), select HTTP or HTTPS, then start sharing. Under **Files**, copy the address on the same LAN as your peer. The TLS certificate covers the addresses shown. Restart sharing after changing networks. If your VPN blocks LAN traffic, enable local network access in the VPN.

## Desktop

Install stable Rust and a native C build toolchain. On Ubuntu install `build-essential pkg-config libxkbcommon-dev libwayland-dev libx11-dev libgl1-mesa-dev`. The Linux file picker uses the desktop's XDG portal. Windows uses the MSVC toolchain; macOS needs Xcode Command Line Tools.

Run `cargo run --release` on the host, or build for the matching Rust target:

| Host | `cargo build --release --target` argument |
| --- | --- |
| Windows x64 | `x86_64-pc-windows-msvc` |
| Linux x64 | `x86_64-unknown-linux-gnu` |
| macOS Apple silicon | `aarch64-apple-darwin` |
| macOS Intel | `x86_64-apple-darwin` |

## Android

Use a development machine with JDK 17, Gradle 8.9, Android SDK Platform 35, NDK r28 or newer, and `cargo-ndk`. Set `ANDROID_HOME` and `ANDROID_NDK_HOME`, put Gradle on `PATH`, then run `bash android/build-apk.sh`. Gradle writes unsigned release APKs for `arm64-v8a`, `armeabi-v7a`, `x86`, and `x86_64` under `android/app/build/outputs/apk/release/`; sign before installing. The CI ZIPs contain signed APKs. The Android activity bridges the document picker, system clipboard and local network information. Files selected with the picker do not require broad storage permissions.

## Session behavior

### Builds and updates

In GitHub Actions, open **Build all platforms → Run workflow**. Choose a version (default `1.0.0`). Leave **Publish** unchecked to get downloadable build artifacts. For a preview, check **Prerelease**: `2.0.0` becomes `v2.0.0-rc.<run number>`, or enter an explicit version such as `2.0.0-beta.3`.

Every target produces a release build in a level-9 Deflate ZIP named `EMWebShare-<platform>-<architecture>-v<version>.zip`. Extract the executable, macOS app or APK before opening it. Publishing creates a tagged release after all platform builds pass. The workflow updates `version.json` on the default branch with the highest published stable and preview versions independently. An empty channel is `null`. For publication, allow the workflow to write repository contents and configure `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEY_ALIAS`, `ANDROID_STORE_PASSWORD`, and `ANDROID_KEY_PASSWORD`. Build-only APKs use a temporary CI signature; Android requires an uninstall before installing an APK signed with another key.

In the native app, **Updates** shows the installed version, a manual check, and saved options for startup checks and prereleases. When a newer version is available it links to the GitHub release for download. CI embeds the repository and version automatically. For a local build against a public feed, set `EMWS_REPOSITORY=owner/repo` at compile time. The feed must be publicly readable for anonymous update checks.

### Sharing

- Uploads stream to a private staging file. A completed upload is published atomically to the shared list; interrupted uploads are discarded. Files with the same display name get separate entries. Downloads support HTTP byte ranges.
- Stopping the listener disconnects clients. Files and the most recent 500 messages remain available to the host until the app exits. Use **Save as** for a permanent copy. Android runs the host in the activity process, not a background service.
- HTTPS uses a local CA stored in the host's application data directory. The browser can download its public certificate from `/cert.crt`; verify its provenance before installing it. Passwords travel in a login request, and subsequent requests use an HTTP-only session cookie. Plain HTTP is unencrypted.
- The original Java application files are archived in `legacy/android/` and are excluded from the build. Live downloads of unfinished uploads, same-port protocol redirection and the original Android power-lock controls are not part of this port.
