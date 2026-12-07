#!/usr/bin/env bash
set -euo pipefail

# Use the pinned NDK already present on GitHub's Ubuntu 24.04 image.
ndk_version=29.0.14206865
ndk="$ANDROID_HOME/ndk/$ndk_version"
packages=('platforms;android-35' 'build-tools;35.0.0')
if [[ ! -x "$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin/clang" ]]; then
    packages+=("ndk;$ndk_version")
fi

# SDK downloads can be truncated in transit; retry before starting the build.
for attempt in 1 2 3; do
    if sdkmanager "${packages[@]}"; then
        # Point both names at the pinned NDK. The runner image predefines
        # ANDROID_NDK_ROOT with a different version, and cargo-ndk warns when
        # the two disagree.
        printf 'ANDROID_NDK_HOME=%s\n' "$ndk" >> "$GITHUB_ENV"
        printf 'ANDROID_NDK_ROOT=%s\n' "$ndk" >> "$GITHUB_ENV"
        printf 'Using Android NDK %s\n' "$ndk_version"
        exit 0
    fi
    if [[ "$attempt" != 3 ]]; then
        sleep $((10 * attempt + RANDOM % 10))
    fi
done

echo 'Android SDK installation failed after three attempts.' >&2
exit 1
