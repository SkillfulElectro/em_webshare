# Architecture

EMWebShare is one Rust codebase that runs as a desktop app (Windows, macOS, Linux) and an Android app. It can host a room or join one as a native peer. A host also serves a small browser room, so guests do not need to install anything.

## Overview

```text
                    local network (same Wi-Fi / LAN)
  Browser  ──HTTP(S)──┐
                      ▼
  Native peer ──HTTP(S)/HTTP3──► Host app
                                  ├─ Axum HTTP server + TLS (src/server.rs)
                                  ├─ Room state + storage (src/share.rs)
                                  ├─ Embedded browser room (web/)
                                  ├─ TLS local CA (src/tls.rs)
                                  ├─ HTTP/3 QUIC (src/http3.rs)
                                  └─ LAN discovery beacon (src/discovery.rs)
```

The host is the source of truth for the file list and chat history. Native peers and browsers are clients of the host's HTTP API. Transfers are host-mediated rather than direct device-to-device connections.

## Main components

| Area | Location | Responsibility |
| --- | --- | --- |
| Entry point | `src/main.rs`, `src/lib.rs` | Starts the desktop or Android app and chooses the platform data directory. |
| Native UI | `src/ui.rs`, `src/widgets.rs`, `src/signal.rs`, `src/native_text.rs` | `egui` screens, Files / Chat / Connect / About tabs, theming, glyphs, text shaping, and Android input handling. |
| HTTP server | `src/server.rs` | Axum routes, session cookie guard, uploads, downloads, SSE events, chat API, and HTTP version negotiation. |
| Peer client | `src/peer.rs`, `src/peer_ui.rs` | Native room client: login, file/chat API calls, progress and cancellation, saved rooms, and HTTP/3 preference. |
| Room state | `src/share.rs` | Shared file catalog, staging files, upload registry, chat cache and `chat.txt`, storage switching, and cleanup. |
| TLS and HTTP/3 | `src/tls.rs`, `src/http3.rs` | Local CA generation/selection, certificate fingerprints, QUIC server/client integration. |
| Discovery | `src/discovery.rs` | UDP `37771` room beacons and expiry tracking for nearby room lists. |
| Platform bridges | `src/android_host.rs`, `src/android_text.rs`, `src/documents.rs`, `src/session.rs`, `android/app/src/main/java/` | Document picker, clipboard, foreground service, Android networking/insets, and platform UI integration. |
| Browser room | `web/index.html`, `web/styles.css`, `web/theme.css`, `web/scripts.js`, `web/sponsor.js` | Embedded Files / Chat / About UI, responsive layout, live updates, transfer controls, and sponsor card. |
| Project site | `site/` | Static download/features site deployed with GitHub Pages. |
| CI and releases | `.github/workflows/`, `.github/scripts/` | Manual test workflow, cross-platform release builds, Android smoke emulators, package validation, signing, and GitHub release/feed publishing. |

## Room lifecycle

1. The host creates or resets a `Room` for the active storage folder. Each room has a generation number so delayed requests from an older room cannot publish files or messages into a new room.
2. Starting a room binds the configured TCP port and, when HTTPS is enabled, prepares the selected local CA. `Auto` and `HTTP/3` also try the matching UDP port for QUIC; `Auto` continues with HTTPS over TCP if UDP is unavailable.
3. The room starts advertising on the LAN unless the host disabled advertising. Beacons include the room address, scheme, and HTTP/3 capability, but never the password or file names.
4. Stopping sharing disconnects clients. The host keeps the most recent files and chat messages until the next room or app exit.
5. A new room clears the previous catalog and chat, cancels outstanding uploads, and retires default temporary storage. Selected persistent storage keeps its files and log.

## HTTP surface

The server serves embedded browser assets from memory with `Cache-Control: no-store` so the page always matches the running host.

| Endpoint | Access | Purpose |
| --- | --- | --- |
| `/` and `/scripts.js`, `/styles.css`, `/theme.css`, `/sponsor.js` | Public | Embedded browser room assets. |
| `/license`, `/sponsor-policy`, `/icon.png`, `/sponsor.png` | Public | Legal text, policy, and bundled images. |
| `/source` | Public | Redirects to the configured source revision or project URL. |
| `/cert.crt` | Public when HTTPS is active | Downloads the host CA certificate for browser trust setup. |
| `/api/login` | Public | Checks the room password and sets an `HttpOnly`, `SameSite=Strict` session cookie. |
| `/api/files`, `/api/files/page?page=N` | Session | Returns the full file snapshot or a bounded page for large rooms. |
| `/api/upload` (`POST` multipart or `PUT` raw) | Session | Streams a file into a private staging file, then publishes it atomically. |
| `/api/upload/cancel` | Session | Cancels an active upload by ID; returns `204` when cancelled, `404` when unknown. |
| `/api/download?file=NAME` | Session | Downloads a shared file and supports HTTP byte ranges. |
| `/api/events` | Session | Server-sent events for file, chat, transfer, and room changes. |
| `/api/chat`, `/api/chat/history?offset=…&limit=…` | Session | Appends a chat message and reads history with gap-free catch-up. |

Requests to a host on the wrong scheme redirect to the configured scheme on the same host and port for `GET`/`HEAD`, and return `421 Misdirected Request` for writes so credentials or uploads are not replayed. Login rate limiting is tracked per peer IP in memory.

## Transfers and storage

- Uploads stream to a private staging file inside the active storage folder. A completed upload is moved into the catalog atomically; interrupted uploads are discarded and their folder lease is released.
- Each upload has an ID and a `TransferControl` with atomic loaded/total counters and a cancel flag. Cancelling wakes the active request and returns a timeout or conflict depending on whether the room changed.
- Files with the same display name are stored as separate entries. Names are validated so they cannot escape the room directory.
- Downloads hold a temporary-directory lease until the body finishes streaming, keeping in-flight downloads readable across a room reset.
- The default storage mode uses a per-session temporary directory that is cleaned up when the room resets or the app exits normally. Custom storage keeps files with real names in the selected folder, including after restarting or turning storage off.
- Chat messages are appended to `chat.txt` with timestamps and senders before being acknowledged. The in-memory UI cache holds the most recent 500 messages; the log can contain more. Changing storage copies the complete log.

## Discovery and trust

- **Discovery:** UDP port `37771` carries small JSON beacons every four seconds. Hosts that go silent for twelve seconds leave the nearby list. Discovery failures never prevent joining by address.
- **Saved rooms:** A successful join stores the address and public CA certificate in `saved-rooms.json` under the app data directory. Passwords and plaintext approvals are never saved.
- **HTTPS:** The host keeps local CA certificates under its application data directory and serves the selected public certificate. Native first-use verification checks the certificate chain without sending credentials; the user compares the fingerprint before trusting the CA. Browsers must install or trust the CA themselves.
- **Plain HTTP:** Allowed only after explicit approval in the native app and is unencrypted. It serves HTTP/1.1 only because browsers require TLS for HTTP/2 and HTTP/3.
- **HTTP/3:** Optional over QUIC when HTTPS is active. Native peers prefer it for transfers after sign-in and fall back to HTTPS over TCP. Browsers discover it through `Alt-Svc` on the same port.

## Browser client

The browser room is dependency-free vanilla JavaScript with no build step. Its main responsibilities are:

- rendering the Files, Chat, and About tabs and keeping the layout responsive on phones, tablets, and desktops;
- loading file pages, upload queue state, and chat history from the host API;
- filling history gaps after reconnects using message IDs and cursors;
- showing incoming and outgoing transfer metrics with cancel controls;
- preserving chat drafts and display names across room updates;
- tracking the visible viewport so the composer and navigation stay usable with mobile keyboards;
- rendering the sponsor card with bundled artwork fallback and optional sound off by default.

## Platform notes

- **Desktop:** `eframe` with a custom-painted title bar, platform data directories, and the desktop XDG portal file picker on Linux.
- **Android:** The native Rust library is loaded by a small Java activity. JNI bridges the document picker, clipboard, network information, and foreground service. Android uses system fonts and its system emoji renderer for color emoji.
- **Fonts:** Bundled Noto Sans and Symbols2 fonts keep the desktop UI consistent; complex-script shaping uses the system text stack.

## Release and update flow

- `.github/workflows/build_all.yml` is a manual matrix build. It prepares the version, builds Linux, Windows, two macOS architectures, and five Android packages, signs where secrets are configured, and can publish or refresh an existing release.
- `.github/scripts/release.py` validates the nine expected assets, swaps replacement assets atomically for an existing tag, points the tag at the build revision, and updates `version.json` on the default branch.
- The app's update checker fetches `version.json` from the configured repository and compares stable and prerelease channels with the compiled version. Local builds without `EMWS_REPOSITORY` show that no update feed is configured.
- `.github/workflows/tests.yml` runs Rust and browser checks on Linux, macOS, and Windows plus Android 12/15 emulator smoke tests. It is triggered manually to avoid unnecessary compute use during small changes.
