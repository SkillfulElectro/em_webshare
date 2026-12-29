# Security policy

## Reporting a vulnerability

Please do not report security vulnerabilities in public issues, pull requests, or discussions.

Use the repository's **Security** tab to submit a private vulnerability report if available, or contact the maintainer privately through GitHub (`@SkillfulElectro`). Include:

- the affected version and platform;
- whether the room used plain HTTP or HTTPS, and which HTTP mode;
- steps to reproduce or a proof-of-concept that does not include real user data;
- the expected and actual impact;
- any suggested fix or mitigation.

Security fixes target the latest published release and the `main` branch. This is a small volunteer project, so response times are best effort; please allow time for a fix before public disclosure.

## Security model

EMWebShare is designed for trusted local networks.

### Transport

- **Plain HTTP rooms** are unencrypted. Anyone able to observe or modify traffic on the network can read or alter it. The native app asks for explicit approval before joining a plain HTTP room.
- **HTTPS rooms** use a local CA generated and stored by the host. Native peers verify the CA chain and require the user to compare and approve the fingerprint before sending credentials. Browsers must install or trust the host CA themselves; browsers will show a certificate warning otherwise.
- **HTTP/3** requires HTTPS and is encrypted by QUIC. Browsers discover it through `Alt-Svc` on the same port.
- The `/cert.crt` endpoint serves the public host CA. Verify its provenance before installing it; never trust a certificate from a room you do not recognize.

### Authentication

- A room password is optional. When set, `/api/login` checks it and issues an `HttpOnly`, `SameSite=Strict` session cookie; HTTPS adds the `Secure` flag.
- Login attempts are rate-limited per peer IP in memory for the lifetime of the host process.
- The displayed host address must be used directly for login and uploads; requests to an unexpected host or scheme are rejected or redirected according to the configured room scheme.
- Passwords and plaintext approvals are session-only and are not written to saved-room files.

### Files and storage

- Uploaded files stream to a private staging file and are published atomically only after completion. Filenames are validated to prevent directory traversal and collisions never overwrite existing room entries.
- Interrupted uploads are discarded. Download responses keep their storage lease until streaming finishes.
- Default temporary storage is removed on room reset, stop, or normal exit. A crash or force-kill may leave temporary files behind.
- Custom storage folders are chosen by the user and are never cleaned automatically. Removing a file from the shared list deletes it from that folder.
- The chat log `chat.txt` is private to the storage folder and is not published automatically in the shared file list.

### Platform and network exposure

- The app binds the room listener to the local network interface so other devices on the LAN can connect. It is not intended to face the public internet; do not port-forward it without adding your own protections.
- Nearby discovery uses unauthenticated UDP beacons on port `37771`. Beacons contain the room address, scheme, and HTTP/3 capability, but not the password or file names.
- Update checks and the optional sponsor card fetch GitHub-hosted data. They do not send room files or chat messages.

## Hardening advice

- Use HTTPS and a strong room password on shared or untrusted Wi-Fi.
- Prefer joining known hosts and verify certificate fingerprints out of band.
- Do not install random host CA certificates into your device's trust store; trust only certificates from hosts you control or recognize.
- Keep the app updated from the official GitHub releases and review release notes before installing.
- Stop sharing when you are done; do not leave a host running on a network you do not trust.

## Out of scope

The following are generally not treated as vulnerabilities unless they bypass an intended protection:

- traffic interception or tampering on a plain HTTP room that the user explicitly joined;
- expected browser certificate warnings for a self-signed local CA;
- denial of service from an attacker who already shares the local network or has the room password;
- issues requiring a compromised host device, browser, or operating system;
- vulnerabilities in third-party dependencies without a practical impact on EMWebShare (please still report them upstream).
