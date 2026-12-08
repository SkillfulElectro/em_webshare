#!/usr/bin/env bash
set -euo pipefail

log="$RUNNER_TEMP/gradle-assemble.log"
for attempt in 1 2 3; do
    if gradle --console=plain -p android -PemwsAbi="$1" :app:assembleRelease 2>&1 | tee "$log"; then
        exit 0
    fi
    if [[ "$attempt" == 3 ]] || ! grep -Fq 'Received status code 429' "$log"; then
        exit 1
    fi
    sleep $((20 * attempt + RANDOM % 16))
done
