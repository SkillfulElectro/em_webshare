#!/usr/bin/env bash
set -euo pipefail

: "${GPG_PRIVATE_KEY:?Configure GPG_PRIVATE_KEY to sign this build}"
umask 077
export GNUPGHOME
GNUPGHOME="$(mktemp -d "$RUNNER_TEMP/emws-gpg.XXXXXXXX")"
trap 'gpgconf --kill all; rm -rf "$GNUPGHOME"' EXIT
printf '%s\n' "$GPG_PRIVATE_KEY" | gpg --batch --import

pass=(--pinentry-mode loopback)
if [[ -n "${GPG_KEY_PASSPHRASE:-}" ]]; then
  pass+=(--passphrase "$GPG_KEY_PASSPHRASE")
fi
for file in "$@"; do
  gpg --batch --yes "${pass[@]}" --armor --detach-sign "$file"
  gpg --batch --verify "$file.asc" "$file"
done
