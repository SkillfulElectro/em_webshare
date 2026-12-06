# EMWebShare

Share files and chat over a local network from the EMWebShare app. Peers can join using a browser or the native app.

## Quick start

1. Get the EMWebShare ZIP for your device from [Releases](https://github.com/SkillfulElectro/em_webshare/releases) or a completed [Build all platforms](https://github.com/SkillfulElectro/em_webshare/actions/workflows/build_all.yml) run. On Android, choose **Android Universal** if you don’t know your device’s architecture.
2. In the graphical app, choose a port (`0` picks a free one), optionally set a room password, and select **Start sharing**. Use **Add files** or **Add folder** to share content.
3. Open the displayed address in a browser on the same network, or enter it in the other app’s **Connect** tab. For private HTTPS, match the fingerprint shown on the host, then choose **Trust and connect**. The app remembers the approved certificate after a successful join. If you change networks, restart sharing to refresh the addresses. Your firewall or VPN must allow LAN connections. Picking a nearby room creates a new profile with its advertised address and scheme. Enter any room password and approve plaintext explicitly for HTTP rooms before connecting. Browsers use HTTP/1.1 for plain HTTP rooms; a saved TLS-only version switches back to Auto automatically.

The graphical app remembers the port, HTTPS switch, HTTP version choice and compact file view between launches. **Connect → Saved rooms** remembers successfully joined addresses and their public CA certificates. Select a saved room to fill in a new profile. Passwords and plaintext approval are session-only. **Auto** offers browsers HTTP/2 and HTTP/1.1 over TCP and advertises HTTP/3 over UDP when HTTPS is enabled and the UDP port is available. **HTTP/3** requires a successful UDP bind and also keeps HTTPS over TCP for initial connections. Picking **HTTP/2** or **HTTP/1.1** pins the browser protocol.

Native peers sign in over verified HTTPS, then prefer HTTP/3 for file transfers on the same host and numeric port, even when browsers are pinned to HTTP/2 or HTTP/1.1. If QUIC is unavailable or its handshake fails, they transfer over the verified HTTPS connection. Both directions stream without buffering whole files, and the connected screen shows the transfer transport.

Files you receive are streamed to a temporary folder inside the app’s own data directory as they arrive, never held in memory. Use **Save as…** to copy one to another location. Under **Files → Host certificate**, select the CA for the next room. **Save certificate…** writes the public CA directly to the destination picked in the system dialog. To specify the CA explicitly, paste it into **Connect → Host certificate**. On Android, paste from the keyboard clipboard or press and hold a text field for clipboard actions.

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

In GitHub Actions, open **Build all platforms → Run workflow**. Choose a version. Leave **Publish** unchecked to get downloadable build artifacts. For a preview, check **Prerelease**: `2.0.0` becomes `v2.0.0-rc.<run number>`, or enter an explicit version such as `2.0.0-beta.3`. To publish to GitHub Releases, check **Publish** and optionally fill in **Release notes** (`release_notes`). Your notes appear above the source link and GitHub's generated changelog.

Every target produces a release build in a level-9 Deflate ZIP named `EMWebShare-<platform>-<architecture>-v<version>.zip`. Extract the executable, macOS app or APK before opening it. Every build is signed when its certificate is configured, so development and release artifacts share one signature and need no uninstall between upgrades.

After all nine builds pass, the Publish job creates the tagged release with nine ZIPs, nine `.zip.asc` signatures, and a `version.json` snapshot. It then commits any changes to `version.json` on the default branch, where the app reads the live update feed. The feed tracks the highest stable and prerelease versions independently; an empty channel is `null`. The Publish job requests `contents: write` for its `GITHUB_TOKEN`. Repository and branch rules must allow it to create the release and push the feed update.

The workflow reads these repository secrets:

| Secret | Purpose |
|---|---|
| `KEYSTORE_BASE64`, `KEY_ALIAS`, `KEYSTORE_PASSWORD`, `KEY_PASSWORD` | Android APK signing |
| `WIN_CERT_BASE64`, `WIN_CERT_PASSWORD` | Windows Authenticode signing |
| `MACOS_CERT_BASE64`, `MACOS_CERT_PASSWORD` | macOS app bundle signing |
| `GPG_PRIVATE_KEY` | Detached signatures for the Linux executable in CI and for all nine published ZIPs |
| `GPG_KEY_PASSPHRASE` | Optional passphrase for the GPG signing key |

A configured self-signed certificate still signs the artifact. If timestamping fails, Windows and macOS retry without a timestamp. Without the matching secret, macOS signs ad hoc, Android uses a temporary key, and Windows stays unsigned. The Linux build and the Publish job use the configured GPG signing secret.

CI attaches one detached `.zip.asc` signature per published ZIP. No public-key file needs to be uploaded when you release. To verify a ZIP manually, import a trusted copy of the signer's public key and run `gpg --verify filename.zip.asc filename.zip`. You do not need the key to download or open a ZIP.

In the native app, **Updates** shows the installed version, a manual check, and saved options for startup checks and prereleases. When a newer version is available it links to the GitHub release for download. CI embeds the repository and version automatically. For a local build against a public feed, set `EMWS_REPOSITORY=owner/repo` at compile time. The feed must be publicly readable for anonymous update checks.

## Session behavior

- Uploads stream to a private staging file. A completed upload is published atomically to the shared list; interrupted uploads are discarded. Files with the same display name get separate entries. Downloads support HTTP byte ranges.
- Stopping the listener disconnects clients. Files and the most recent 500 messages remain available to the host until the app exits. Use **Save as** for a permanent copy. The Android app runs a connected-device foreground service while hosting or holding a peer session. Its notification opens the app; stop sharing and disconnect the last peer to end it. On Android 13+, allow notifications to see it in the drawer. Switching apps keeps the session available; finishing the activity, removing the task or stopping the process ends it. The service does not restore rooms or passwords after a restart.
- HTTPS uses a local CA stored in the host's application data directory; several CAs are kept and the selected one is served. The browser can download that public certificate from `/cert.crt`; verify its provenance before installing it. Passwords travel in a login request, and subsequent requests use an HTTP-only session cookie. Plain HTTP is unencrypted. EMWebShare does not redirect between schemes. HTTPS responses expire HSTS and clear browser HTTP/3 advertisements when HTTP/3 is not offered to browsers. A browser's own HTTPS-first setting can still try HTTPS before sending an HTTP request.
- Live downloads of unfinished uploads are not part of this port. Browsers discover HTTP/3 through `Alt-Svc` on the same port, so no port redirect is needed.

## License

EMWebShare is licensed under the [GNU Affero General Public License v3.0](LICENSE). The [trademark notice](TRADEMARKS.md) explains use of the EMWebShare name and logos.

To read the license offline, start sharing and open `/license` at the room address in your browser.

## Support EMWebShare

Select the circled **i** in the app or browser room for links to GitHub, this section, the source code, and the license.

- **Star the project:** Open [EMWebShare on GitHub](https://github.com/SkillfulElectro/em_webshare) and click **Star**.
- **Donate (optional):** Send **Gram (GRAM)** on **The Open Network (TON)** to this address:

  ```text
  UQAz9mcfJ5qlba97SPbrCw-Yt8OhhT58yG9PzARyu1Muz0jV
  ```

- **Sponsor the project:** Read the [sponsor policy](SPONSOR_POLICY.md) and contact [@mronoob on Telegram](https://t.me/mronoob) about a placement.
