<p align="center">
  <img src="branding/emwebshare.png" alt="EMWebShare app icon" width="88">
</p>

<h1 align="center">EMWebShare</h1>

<p align="center">Share files and chat over your local network. Join from the app or a browser.</p>

<p align="center">
  <a href="https://github.com/SkillfulElectro/em_webshare/releases/latest"><strong>Download latest release</strong></a>
  · <a href="https://github.com/SkillfulElectro/em_webshare/releases">All releases</a>
  · <a href="https://skillfulelectro.github.io/em_webshare/">Project site</a>
</p>

<p align="center">
  <a href="https://github.com/SkillfulElectro/em_webshare/releases"><img src="https://img.shields.io/github/downloads/SkillfulElectro/em_webshare/total?label=all-time%20downloads&amp;color=2c725b" alt="All-time downloads across GitHub Releases"></a>
</p>

## Screenshots

<p align="center">
  <img src="site/screenshots/files.jpg" alt="EMWebShare Files tab: host a room with a port, optional password and HTTPS switch, then the shared files list" width="280">
  &nbsp;&nbsp;
  <img src="site/screenshots/chat.jpg" alt="EMWebShare Chat tab: display name, a message with a copy button at its bottom right, and the four-tab bar" width="280">
</p>

## Downloads

Choose the download for your platform from the [latest release](https://github.com/SkillfulElectro/em_webshare/releases/latest). On macOS, open the DMG and drag **EMWebShare** into **Applications**. For a ZIP (including older macOS releases), extract it before opening the app or installing the APK.

| Platform | Which download to choose |
| --- | --- |
| Android | **Universal** if you’re unsure; smaller builds are available for `arm64-v8a`, `armeabi-v7a`, `x86`, and `x86_64`. |
| Windows | **Windows x64** |
| macOS | **macOS arm64** for Apple silicon, or **macOS x64** for Intel. |
| Linux | **Linux x64** |

In the app, open **About → Updates** to check for updates, change startup checks, or opt in to prereleases. When a newer version is available, **Update details…** shows the version, release link, and notes.

## Quick start

1. **Host a room.** In **Files**, choose a port (`0` picks a free one), optionally set a password, and select **Start sharing**.
2. **Join from another device.** On the same network, open the displayed address in a browser or enter it in the app’s **Connect** tab. For private HTTPS, compare the fingerprint with the host’s before choosing **Trust and connect**. The app asks for explicit approval before joining a plain HTTP room.
3. **Share and chat.** Use **Add files** or **Add folder** to share content. Use **Save as…** to keep a permanent copy of a received file.

If you change networks, restart sharing to refresh the addresses. Your firewall or VPN must allow LAN connections.

Chat keeps Unicode text and emoji intact across native and browser rooms. Native message drafts, chat history, and shared filenames use system fonts to shape right-to-left and other complex scripts. Android uses its system renderer for color emoji. The characters and emoji you see depend on the fonts installed on your device. On Ubuntu, `fonts-noto-core`, `fonts-noto-cjk`, and `fonts-noto-color-emoji` provide broad coverage.

## Build from source

### Desktop

Install stable Rust and a native C build toolchain. For the **graphical app** on Ubuntu install `build-essential pkg-config libxkbcommon-dev libwayland-dev libx11-dev libgl1-mesa-dev libasound2-dev`. The Linux file picker uses the desktop's XDG portal. Windows can build natively with MSVC; the published Windows binaries are cross-compiled on Linux with MinGW-w64. macOS needs Xcode Command Line Tools.

Run `cargo run --release` on the host, or build for the matching Rust target:

| Host | `cargo build --release --target` argument |
| --- | --- |
| Windows x64 | `x86_64-pc-windows-msvc` |
| Linux x64 | `x86_64-unknown-linux-gnu` |
| macOS Apple silicon | `aarch64-apple-darwin` |
| macOS Intel | `x86_64-apple-darwin` |

### Android

Use a development machine with JDK 17, Gradle 8.9, Android SDK Platform 35, NDK r28 or newer, and `cargo-ndk`. Set `ANDROID_HOME` and `ANDROID_NDK_HOME`, put Gradle on `PATH`, then run `bash android/build-apk.sh`. Gradle writes unsigned release APKs for `arm64-v8a`, `armeabi-v7a`, `x86`, and `x86_64` under `android/app/build/outputs/apk/release/`; sign before installing. The CI ZIPs contain signed APKs. The Android activity bridges the document picker, system clipboard and local network information. Files selected with the picker do not require broad storage permissions.

### CI builds and publishing

In [Build all platforms](https://github.com/SkillfulElectro/em_webshare/actions/workflows/build_all.yml), select **Run workflow** and choose a version. Leave **Publish** unchecked to get downloadable build artifacts. For a preview, check **Prerelease**: `2.0.0` becomes `v2.0.0-rc.<run number>`, or enter an explicit version such as `2.0.0-beta.3`. To publish to GitHub Releases, check **Publish** and optionally fill in **Release notes** (`release_notes`). Your notes appear above the source link and GitHub's generated changelog.

macOS builds are compressed `EMWebShare-macOS-<architecture>-v<version>.dmg` disk images containing the signed app and an Applications shortcut. The other targets produce level-9 Deflate ZIPs named `EMWebShare-<platform>-<architecture>-v<version>.zip`.

After all nine packages pass validation, the Publish job creates the tagged release. Publishing an existing version stages and verifies the replacement assets before swapping them into the same release and pointing its tag at the new build. Use a new version if the app needs to notify existing installs. The job verifies uploads from GitHub's asset checksums and then updates the root [`version.json`](version.json) on the default branch. The feed tracks the highest stable and prerelease versions independently; an empty channel is `null`. The Publish job needs `contents: write` and repository rules that allow tag and feed updates.

The workflow reads these repository secrets:

| Secret | Purpose |
|---|---|
| `KEYSTORE_BASE64`, `KEY_ALIAS`, `KEYSTORE_PASSWORD`, `KEY_PASSWORD` | Android APK signing |
| `WIN_CERT_BASE64`, `WIN_CERT_PASSWORD` | Windows Authenticode signing |
| `MACOS_CERT_BASE64`, `MACOS_CERT_PASSWORD` | macOS app bundle signing |

A configured self-signed certificate still signs the artifact. If timestamping fails, Windows and macOS retry without a timestamp. Without the matching secret, macOS signs ad hoc, Android uses a temporary key, and Windows stays unsigned.

CI embeds the repository and version automatically. To test updates in a local build, set `EMWS_REPOSITORY=owner/repo` at compile time. The feed must be publicly readable for anonymous update checks.

## Session behavior

- **Saved rooms:** After a successful join, the app remembers the address and public CA certificate. Pick a saved or nearby room to fill in a new connection profile. Passwords and plaintext approvals are session-only. The host remembers its port, HTTPS setting, HTTP version, compact file view, and LAN advertising choice between launches.
- **Nearby discovery:** “Advertise room on LAN” is on by default. While hosting, it sends UDP discovery beacons every four seconds. Turn it off before starting sharing to hide the room from nearby discovery; joining by address still works. This does not disable HTTP/3 traffic.
- **Certificates:** Under **Files → Host certificate**, select the CA for the next room or use **Save certificate…** to export its public certificate. To supply a CA manually, paste it into **Connect → Host certificate**. On Android, use the keyboard clipboard or press and hold the field for clipboard actions.
- **Transport:** With HTTPS, **Auto** serves HTTP/2 and HTTP/1.1 over TCP and advertises HTTP/3 when UDP is available on the same port. **HTTP/3** requires that UDP bind and keeps HTTPS over TCP for initial connections. **HTTP/2** and **HTTP/1.1** pin browser traffic. Native peers prefer HTTP/3 for transfers after verified HTTPS sign-in and fall back to verified HTTPS if QUIC is unavailable. Browsers use HTTP/1.1 for plain HTTP; a saved TLS-only version switches to Auto.
- Uploads stream to a private staging file. A completed upload is published atomically to the shared list; interrupted uploads are discarded. Files with the same display name get separate entries. Downloads support HTTP byte ranges.
- **Temporary storage:** In **Files → Temporary storage**, the folder card shows **Default** or the selected folder's name, with the active session path below it (the selected parent while idle). Tap **Choose…** to select a folder; the change is applied immediately. **Reset** returns to the app's default temporary folder on every platform. Android requests storage permission on Android 10 and earlier, or opens the **All files access** setting on Android 11+ only when choosing custom storage, then opens the system folder picker. Choose a local device or SD-card folder: cloud/provider-only folders cannot be used by the native filesystem backend. Denying access, canceling, or selecting an unwritable folder leaves the current storage unchanged. New local imports and incoming uploads are written to the selected folder with their real names. Selected-folder files stay on disk when changing or resetting storage, when starting a new room, and when the app closes; files still in the shared list can be removed from the app, which deletes them from that folder. Existing files stay available in the shared list when changing storage until a new room starts. Chat messages are saved to `chat.txt` with timestamps and senders before being acknowledged, including messages beyond the UI's 500-message cache. The full log is copied when changing storage, including resetting to the default, and the old `chat.txt` is removed. Starting a new room clears the previous shared list and chat. Default temporary folders and their files are removed on each new room, restart, stop, and normal app closure; active transfers and pending Save as operations keep only the folders they need until they finish. No empty session folder is allocated until a file or message needs it. The selected parent and unrelated files are never removed. A force-kill or crash can bypass cleanup of default temporary files. The log is not automatically published in the shared file list. Use **Save as** for permanent files, or copy `chat.txt` elsewhere to retain the conversation.
- Stopping the listener disconnects clients. Files and the most recent 500 messages remain available to the host until the app exits. Use **Save as** for a permanent copy. The Android app runs a connected-device foreground service while hosting or holding a peer session. Its notification opens the app; stop sharing and disconnect the last peer to end it. On Android 13+, allow notifications to see it in the drawer. Switching apps keeps the session available; finishing the activity, removing the task or stopping the process ends it. The service does not restore rooms or passwords after a restart.
- HTTPS uses a local CA stored in the host's application data directory; several CAs are kept and the selected one is served. The browser can download that public certificate from `/cert.crt`; verify its provenance before installing it. Passwords travel in a login request, and subsequent requests use an HTTP-only session cookie. Plain HTTP is unencrypted. Opening a room with the other scheme redirects to the configured scheme on the same host and port. Browsers must trust the certificate before receiving an HTTPS-to-HTTP redirect; a plain room without a configured CA uses a temporary certificate for the redirect. Login and upload requests must use the displayed address directly. HTTPS responses expire HSTS and clear browser HTTP/3 advertisements when HTTP/3 is not offered to browsers.
- Live downloads of unfinished uploads are not part of this port. Browsers discover HTTP/3 through `Alt-Svc` on the same port, so no port redirect is needed.

## Support EMWebShare

Open **About** in the app or in a browser room for links to GitHub, support, and source code. The sponsor card has a refresh button and optional sound, off by default. It shows bundled artwork if no sponsor is active or the list can’t load.

- **Star the project:** Open [EMWebShare on GitHub](https://github.com/SkillfulElectro/em_webshare) and click **Star**.
- **Donate (optional):** Send **Gram (GRAM)** on **The Open Network (TON)** to this address:

  ```text
  UQAz9mcfJ5qlba97SPbrCw-Yt8OhhT58yG9PzARyu1Muz0jV
  ```

- **Sponsor the project:** Read the [sponsor policy](SPONSOR_POLICY.md) and contact [@mronoob on Telegram](https://t.me/mronoob) about a placement.
