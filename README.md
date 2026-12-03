# EMWebShare

Share files and chat over a local network using the Rust terminal host or the egui app. Peers can connect with the bundled browser client in `web/` or with the native app.

## Quick start

1. Get the ZIP for your device from [Releases](https://github.com/SkillfulElectro/em_webshare/releases) or a completed [Build all platforms](https://github.com/SkillfulElectro/em_webshare/actions/workflows/build_all.yml) run. Choose **EMWebShare** for the graphical app or **EMWebShare-CLI** for a terminal executable.
2. In the graphical app, choose a port (`0` picks a free one), optionally set a room password, and select **Start sharing**. Use **Add files** or **Add folder** to share content.
3. Open the displayed address in a browser on the same network, or enter it in the other app’s **Connect** tab. For private HTTPS, compare the CA fingerprint with the host before trusting its certificate. If you change networks, restart sharing to refresh the addresses. Your firewall or VPN must allow LAN connections.

The graphical app remembers the port, HTTPS switch and compact file view between launches. Room passwords are session-only. Under **Files → Host certificate**, copy the public CA certificate or its SHA-256 fingerprint. To replace the host’s CA, stop sharing, choose **Regenerate CA…**, and confirm. Peers that trusted the old CA need the new public certificate.

The native Files page and the browser room show a sponsor card with refresh and optional sound (off by default). With no active sponsor or no internet, the bundled **Sponsor EMWebShare** artwork is shown. See the [sponsor policy](SPONSOR_POLICY.md) or contact [@mronoob on Telegram](https://t.me/mronoob).

## Terminal host (no display required)

Extract the `EMWebShare-CLI-<platform>-<architecture>-v<version>.zip` for Linux x64, Windows x64, either macOS architecture, or your Android ABI. On Android, extract the executable into a terminal app’s **private home directory** (e.g. Termux), rather than shared Downloads, and run `chmod +x emwebshare-cli`. Android CLI downloads are standalone executables for Android 7.0+ rather than launcher APKs.

If you don’t know your Android ABI, download `EMWebShare-CLI-Android-universal-v<version>.zip`. Extract the entire ZIP into its own directory under your terminal’s home. Keep the `bin/` directory beside `emwebshare-cli`, then run `./emwebshare-cli --help` there. The launcher selects one of the four included binaries automatically. If your extractor drops executable permissions, run `chmod +x emwebshare-cli bin/*/emwebshare-cli` first.

```sh
./emwebshare-cli --port 8000 ./photos "./trip notes.txt"
```

On Windows use `.\emwebshare-cli.exe`. Open one of the printed HTTPS URLs on a peer. The host only shares the files or folders you explicitly add; it starts with an empty room if no paths are supplied. Set `EMWS_PASSWORD` in the environment to require a password. The `cert` command prints the public CA certificate for a peer to trust; verify its SHA-256 fingerprint on the host. `--bind 127.0.0.1` limits access to this device, `--port 0` selects a free port, and `--http` explicitly enables unencrypted HTTP. Use `--help` for all options.

In an interactive terminal type `add PATH`, `list`, `save NAME`, `remove NAME`, `chat TEXT`, `history`, or `quit`. `save` copies a shared file into the current directory without overwriting it. With no terminal attached, the host continues serving without reading stdin. Ctrl+C shuts it down. To build only the CLI from source:

```sh
cargo build --locked --release --no-default-features --bin emwebshare-cli
```

## Desktop

Install stable Rust and a native C build toolchain. For the **graphical app** on Ubuntu install `build-essential pkg-config libxkbcommon-dev libwayland-dev libx11-dev libgl1-mesa-dev libasound2-dev`. The Linux file picker uses the desktop's XDG portal. Windows can build natively with MSVC; the published Windows binaries are cross-compiled on Linux with MinGW-w64. macOS needs Xcode Command Line Tools.

Run `cargo run --release` on the host, or build for the matching Rust target:

| Host | `cargo build --release --target` argument |
| --- | --- |
| Windows x64 | `x86_64-pc-windows-msvc` |
| Linux x64 | `x86_64-unknown-linux-gnu` |
| macOS Apple silicon | `aarch64-apple-darwin` |
| macOS Intel | `x86_64-apple-darwin` |

## Android

Use a development machine with JDK 17, Gradle 8.9, Android SDK Platform 35, NDK r28 or newer, and `cargo-ndk`. Set `ANDROID_HOME` and `ANDROID_NDK_HOME`, put Gradle on `PATH`, then run `bash android/build-apk.sh`. Gradle writes unsigned release APKs for `arm64-v8a`, `armeabi-v7a`, `x86`, and `x86_64` under `android/app/build/outputs/apk/release/`; sign before installing. The CI ZIPs contain signed APKs. The Android activity bridges the document picker, system clipboard and local network information. Files selected with the picker do not require broad storage permissions.

## Builds and updates

In GitHub Actions, open **Build all platforms → Run workflow**. Choose a version (default `1.0.0`). Leave **Publish** unchecked to get downloadable build artifacts. For a preview, check **Prerelease**: `2.0.0` becomes `v2.0.0-rc.<run number>`, or enter an explicit version such as `2.0.0-beta.3`.

Every target produces a release build in a level-9 Deflate ZIP named `EMWebShare-<platform>-<architecture>-v<version>.zip`. Extract the executable, macOS app or APK before opening it. Publishing creates a tagged release after all platform builds pass. The workflow updates `version.json` on the default branch with the highest published stable and preview versions independently. An empty channel is `null`. For publication, allow the workflow to write repository contents and configure `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEY_ALIAS`, `ANDROID_STORE_PASSWORD`, and `ANDROID_KEY_PASSWORD`. Build-only APKs use a temporary CI signature; Android requires an uninstall before installing an APK signed with another key.

In the native app, **Updates** shows the installed version, a manual check, and saved options for startup checks and prereleases. When a newer version is available it links to the GitHub release for download. CI embeds the repository and version automatically. For a local build against a public feed, set `EMWS_REPOSITORY=owner/repo` at compile time. The feed must be publicly readable for anonymous update checks.

## Session behavior

- Uploads stream to a private staging file. A completed upload is published atomically to the shared list; interrupted uploads are discarded. Files with the same display name get separate entries. Downloads support HTTP byte ranges.
- Stopping the listener disconnects clients. Files and the most recent 500 messages remain available to the host until the app exits. Use **Save as** for a permanent copy. The Android app runs a connected-device foreground service while hosting or holding a peer session. Its notification opens the app; stop sharing and disconnect the last peer to end it. On Android 13+, allow notifications to see it in the drawer. Switching apps keeps the session available; finishing the activity, removing the task or stopping the process ends it. The service does not restore rooms or passwords after a restart.
- HTTPS uses a local CA stored in the host's application data directory. The browser can download its public certificate from `/cert.crt`; verify its provenance before installing it. Passwords travel in a login request, and subsequent requests use an HTTP-only session cookie. Plain HTTP is unencrypted.
- Live downloads of unfinished uploads, same-port protocol redirection and the original Android power-lock controls are not part of this port.
