#!/usr/bin/env bash
set -euo pipefail

if (( $# == 0 || $# % 2 != 0 )); then
    echo "Usage: $0 unsigned.apk signed.apk [unsigned.apk signed.apk ...]" >&2
    exit 2
fi

umask 077
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if [[ -n "${KEYSTORE:-}" ]]; then
    base64 -d <<< "$KEYSTORE" > "$work/signing.jks"
else
    export STORE_PASSWORD="$(openssl rand -hex 24)"
    export KEY_PASSWORD="$STORE_PASSWORD" KEY_ALIAS=emws-ci
    keytool -genkeypair -storetype JKS -keystore "$work/signing.jks" \
        -alias "$KEY_ALIAS" -storepass:env STORE_PASSWORD -keypass:env KEY_PASSWORD \
        -keyalg RSA -keysize 2048 -validity 365 -dname 'CN=EMWebShare CI'
fi
tools="$ANDROID_HOME/build-tools/35.0.0"
while (( $# )); do
    "$tools/zipalign" -P 16 -f 4 "$1" "$work/aligned.apk"
    "$tools/apksigner" sign --ks "$work/signing.jks" --ks-key-alias "$KEY_ALIAS" \
        --ks-pass env:STORE_PASSWORD --key-pass env:KEY_PASSWORD --out "$2" "$work/aligned.apk"
    "$tools/apksigner" verify "$2"
    shift 2
done
