# Release signing and update channels

`rdza release sign <FILE> --version X [--name N]
[--channel stable|beta|nightly] (--key-file K | --unsigned)
[-o MANIFEST]` writes a `.rdza` manifest (`release` block): name,
version, channel, file, size, SHA-256, signature, timestamp. The
signed payload is canonical metadata plus the SHA-256, so tampering
with version/channel in the manifest breaks the signature. A
`.pem` key means Ed25519 via openssl; any other key file (16+
bytes) means HMAC-SHA256. Prerelease versions cannot go to stable.

`rdza release verify <MANIFEST> [--key-file K]
[--require-signature] [--dir DIR]` checks artifact size/SHA-256
(relative to the manifest directory) and the signature when a key
is given (`.pem` = Ed25519 public key). A signature without a key
is reported as unverified, not OK.

`rdza release check <MANIFEST> [--channel K] [--current X]`:
stable users see only stable, beta sees beta+stable, nightly sees
all. A manifest may carry many `release` blocks (a channel index);
the highest allowed version newer than current wins. Output:
`status=update-available|up-to-date|not-in-channel ...`.

Honestly: no network and no binary self-update — the manifest is a
local file (fetch it e.g. from SWAPSRV via `rdza module install`
or `swapsrv get`); check only reports availability.
