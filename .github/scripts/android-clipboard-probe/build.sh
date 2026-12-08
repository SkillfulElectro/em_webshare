#!/usr/bin/env bash
set -euo pipefail

probe="$(dirname "$0")"
work="$RUNNER_TEMP/clipboard-probe"
tools="$ANDROID_HOME/build-tools/35.0.0"
platform="$ANDROID_HOME/platforms/android-35/android.jar"
mkdir -p "$work/classes" "$work/dex"
javac --release 8 -classpath "$platform" -d "$work/classes" "$probe/ClipboardProbe.java"
"$tools/d8" --min-api 24 --lib "$platform" --output "$work/dex" \
    "$work/classes/org/emwebshare/clipboardprobe/ClipboardProbe.class"
"$tools/aapt2" link --manifest "$probe/AndroidManifest.xml" -I "$platform" -o "$work/unsigned.apk"
jar uf "$work/unsigned.apk" -C "$work/dex" classes.dex
bash "$probe/../sign-apk.sh" "$work/unsigned.apk" "$RUNNER_TEMP/clipboard-probe.apk"
