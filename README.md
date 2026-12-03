# EMWebShare

Share files and chat over a local network from the EMWebShare app. Peers can join using a browser or the native app.

## Quick start

1. Get the EMWebShare ZIP for your device from [Releases](https://github.com/SkillfulElectro/em_webshare/releases) or a completed [Build all platforms](https://github.com/SkillfulElectro/em_webshare/actions/workflows/build_all.yml) run. On Android, choose **Android Universal** if you don’t know your device’s architecture.
2. In the graphical app, choose a port (`0` picks a free one), optionally set a room password, and select **Start sharing**. Use **Add files** or **Add folder** to share content.
3. Open the displayed address in a browser on the same network, or enter it in the other app’s **Connect** tab. For private HTTPS, compare the CA fingerprint with the host before trusting its certificate. If you change networks, restart sharing to refresh the addresses. Your firewall or VPN must allow LAN connections. The **Connect** tab lists nearby rooms announced on the same network; pick one to fill in its address and HTTPS setting, then enter the room password if the host set one. Plain HTTP rooms serve HTTP/1.1 only, because browsers cannot use HTTP/2 or HTTP/3 without TLS; a room saved with a TLS-only version switches back to Auto automatically.

The graphical app remembers the port, HTTPS switch, HTTP version choice and compact file view between launches. Room passwords are session-only. Under **HTTP versions**, keep **Auto** to accept every protocol a browser or the app can speak: HTTP/3 over UDP alongside HTTP/2 and HTTP/1.1 on the same TCP port, or pick a single version to restrict the room. HTTP/3 needs HTTPS and a network that allows UDP. **HTTP/3** requires UDP and does not start without it; **Auto** falls back to TCP when UDP is blocked. Either way HTTP/2 and HTTP/1.1 keep serving over TCP on the same port.

App-to-app connections are not browsers, so the app always transfers files over HTTP/3 in an HTTPS room, even when the version choice limits browsers to HTTP/2 or HTTP/1.1. Transfers between two apps stream in both directions without buffering whole files, and the connected screen shows which transport is in use.

Files you receive are streamed to a temporary folder inside the app’s own data directory as they arrive, never held in memory. Use **Save as…** to copy one to another location. Under **Files → Host certificate** every certificate the host has created is listed, with the one the next room will serve selected. Selecting a different one, adding a new one or removing an unused one takes effect the next time you start sharing. **Save certificate…** opens the system save dialog, or the system create-document picker on Android, so the public certificate goes straight to the place you choose and can be installed as a trusted CA on the device that opens the room; the app also lists the install steps for Android, iOS, Windows and macOS. The certificate covers the host's current addresses, so re-export it if those addresses change. Peers that trusted an older certificate keep working as long as that certificate stays selected.

The native Files page and the browser room show a sponsor card with refresh and optional sound (off by default). With no active sponsor or no internet, the bundled **Sponsor EMWebShare** artwork is shown. See the [sponsor policy](SPONSOR_POLICY.md) or contact [@mronoob on Telegram](https://t.me/mronoob).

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

Every target produces a release build in a level-9 Deflate ZIP named `EMWebShare-<platform>-<architecture>-v<version>.zip`. Extract the executable, macOS app or APK before opening it. Publishing creates a tagged release after all platform builds pass. The workflow updates `version.json` on the default branch with the highest published stable and preview versions independently. An empty channel is `null`. Every build is signed when its certificate is configured, so development and release artifacts share one signature and need no uninstall between upgrades. The workflow reads these repository secrets:

| Secret | Purpose |
|---|---|
| `KEYSTORE_BASE64`, `KEY_ALIAS`, `KEYSTORE_PASSWORD`, `KEY_PASSWORD` | Android APK signing |
| `WIN_CERT_BASE64`, `WIN_CERT_PASSWORD` | Windows Authenticode signing |
| `MACOS_CERT_BASE64`, `MACOS_CERT_PASSWORD` | macOS app bundle signing |
| `GPG_PRIVATE_KEY` | Detached GPG signatures for released ZIPs |

A configured self-signed certificate still signs the artifact; Windows and macOS cannot timestamp with it, so those builds fall back to an untimestamped signature. Without the matching secret the platform keeps its default signing (ad-hoc on macOS, temporary key for Android, unsigned on Windows). Only detached GPG signatures are attached to a release, never key material. For publication, allow the workflow to write repository contents.

In the native app, **Updates** shows the installed version, a manual check, and saved options for startup checks and prereleases. When a newer version is available it links to the GitHub release for download. CI embeds the repository and version automatically. For a local build against a public feed, set `EMWS_REPOSITORY=owner/repo` at compile time. The feed must be publicly readable for anonymous update checks.

## Session behavior

- Uploads stream to a private staging file. A completed upload is published atomically to the shared list; interrupted uploads are discarded. Files with the same display name get separate entries. Downloads support HTTP byte ranges.
- Stopping the listener disconnects clients. Files and the most recent 500 messages remain available to the host until the app exits. Use **Save as** for a permanent copy. The Android app runs a connected-device foreground service while hosting or holding a peer session. Its notification opens the app; stop sharing and disconnect the last peer to end it. On Android 13+, allow notifications to see it in the drawer. Switching apps keeps the session available; finishing the activity, removing the task or stopping the process ends it. The service does not restore rooms or passwords after a restart.
- HTTPS uses a local CA stored in the host's application data directory; several CAs are kept and the selected one is served. The browser can download that public certificate from `/cert.crt`; verify its provenance before installing it. Passwords travel in a login request, and subsequent requests use an HTTP-only session cookie. Plain HTTP is unencrypted. A browser remembers an `Alt-Svc` HTTP/3 advert and an HSTS policy per host, not per port, so every response clears `Alt-Svc` when no QUIC listener is bound and HTTPS responses expire HSTS; an earlier HTTPS room therefore never forces a later plain HTTP room to upgrade itself.
- Live downloads of unfinished uploads are not part of this port. Browsers discover HTTP/3 through `Alt-Svc` on the same port, so no port redirect is needed.
