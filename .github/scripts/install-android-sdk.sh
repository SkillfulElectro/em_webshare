#!/usr/bin/env bash
set -euo pipefail

# SDK downloads can be truncated in transit; retry before starting the build.
for attempt in 1 2 3; do
    if sdkmanager 'platforms;android-35' 'build-tools;35.0.0' 'ndk;28.2.13676358'; then
        exit 0
    fi
    if [[ "$attempt" != 3 ]]; then
        sleep $((10 * attempt + RANDOM % 10))
    fi
done

echo 'Android SDK installation failed after three attempts.' >&2
exit 1
