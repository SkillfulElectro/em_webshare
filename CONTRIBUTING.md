# Contributing to EMWebShare

Thanks for helping improve EMWebShare. Bug reports, documentation fixes, tests, platform fixes, and focused feature pull requests are welcome.

## Before you start

- Search [existing issues](https://github.com/SkillfulElectro/em_webshare/issues) and [docs/FAQ.md](docs/FAQ.md), then open an issue using the templates for larger changes so the approach can be discussed first.
- For security vulnerabilities, follow [SECURITY.md](SECURITY.md) instead of opening a public issue.
- Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) to understand where a change belongs.
- Keep changes focused. Avoid unrelated refactors, broad formatting churn, or version bumps in ordinary pull requests.
- Contributions are accepted under the repository's [AGPL-3.0 license](LICENSE).

## Development setup

The project needs stable Rust and a C build toolchain.

### Desktop

On Ubuntu, install the graphical build dependencies:

```sh
sudo apt-get install -y build-essential pkg-config libxkbcommon-dev libwayland-dev \
  libx11-dev libgl1-mesa-dev libasound2-dev
```

Windows can build natively with MSVC; release Windows binaries are cross-compiled on Linux with MinGW-w64. macOS needs Xcode Command Line Tools.

Run the app with `cargo run --release`.

### Android

Follow the Android section of [README.md](README.md#android): JDK 17, Gradle 8.9, Android SDK Platform 35, NDK r28+, `cargo-ndk`, and `ANDROID_HOME` / `ANDROID_NDK_HOME`. The Android build is heavy; use the manual Tests workflow if you cannot build locally.

### Browser room

The browser UI in `web/` is plain HTML, CSS, and JavaScript with no package manager or build step. Node.js is only needed for the syntax checks and browser room tests.

## Checks to run

Run the checks relevant to your change before opening a pull request:

```sh
cargo fmt --check
cargo test --locked --lib
node --check web/scripts.js
node --check web/sponsor.js
node --test .github/scripts/web-room.test.cjs
```

On Linux, include system-font shaping tests with `EMWS_TEST_SYSTEM_FONTS=true cargo test --locked --lib`. The ignored HTTPS throughput benchmark is run separately:

```sh
cargo test --locked --lib transfer_comparison -- --ignored --nocapture
```

The manual [Tests workflow](https://github.com/SkillfulElectro/em_webshare/actions/workflows/tests.yml) runs the same checks on Linux, macOS, and Windows plus Android 12 and Android 15 emulator smoke tests. Trigger it from the Actions tab or with `gh workflow run tests.yml` when a change needs cross-platform or Android verification.

## Code guidelines

- Match the surrounding style and naming; keep browser UI code dependency-free and consistent with the existing `web/` files.
- Keep the build warning-free. Fix warnings at their source rather than adding blanket `#[allow]` attributes or suppressing output.
- Preserve cross-platform behavior, keyboard and clipboard support, touch target sizes, RTL/Unicode handling, and the dark/light theme palette.
- Keep browser UI responsive on phones, tablets, and desktops; test at narrow and wide widths when changing layout.
- Validate paths, filenames, and room generations carefully. Uploads must stay inside the room storage and must not leak between rooms.
- Prefer small, focused tests in the relevant module and update `.github/scripts/web-room.test.cjs` when browser behavior or CSS contracts change.
- Update documentation when behavior, setup, or user-visible controls change. Add release-note wording only when needed for a user-facing change.

## Pull requests

Include:

- a short summary of what changed and why;
- the platforms you checked;
- commands or workflow runs used for testing;
- screenshots or short recordings for UI changes;
- linked issues where applicable.

Keep pull requests draft until checks pass. Maintainers may ask for changes or close stale proposals that conflict with the project's scope.

## Releases

Releases are produced by the manual **Build all platforms** workflow rather than by editing a version constant in a pull request. Enter the version (and optional prerelease flag, publish flag, and release notes) when running the workflow. Publishing verifies all nine assets, updates the release tag and root `version.json` feed. See [README.md](README.md#ci-builds-and-publishing) for details.

The feed tracks stable and prerelease channels independently. Only bump the fallback package version in `Cargo.toml` or workflow defaults during an intentional release-maintenance change.
