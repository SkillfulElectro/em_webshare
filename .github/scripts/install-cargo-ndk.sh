#!/usr/bin/env bash
set -euo pipefail

# GitHub's Android jobs run on Linux x64. Use the pinned upstream binary
# rather than rebuilding the tool and its dependencies on every runner.
archive=cargo-ndk-x86_64-unknown-linux-gnu-v4.1.2
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl --fail --silent --show-error --location --retry 3 \
    "https://github.com/bbqsrc/cargo-ndk/releases/download/v4.1.2/$archive.tgz" \
    -o "$work/$archive.tgz"
(cd "$work" && sha256sum -c <<< "9451622c4567e8abb2c8005001855e32901c0b716ccdd3a173a4375fd03426e1  $archive.tgz")
tar -xzf "$work/$archive.tgz" -C "$work"
mkdir -p "$HOME/.cargo/bin"
install "$work/$archive/cargo-ndk" "$HOME/.cargo/bin/"
