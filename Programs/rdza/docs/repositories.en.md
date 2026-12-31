# RDZA repositories

Default set of four repositories (`repositories` block in
`~/.rdza/config.rdza`, generated on the first
`rdza repo add|remove|enable|disable` when the config has none):

| name | priority | state | transport | signature |
|---|---|---|---|---|
| main | 1000 | enabled, placeholder | auto | required |
| swapsrv | 900 | enabled, http://127.0.0.1:7421/index.json | direct | optional |
| testing | 700 | disabled, placeholder | auto | required |
| mirror | 100 | enabled, placeholder | auto | required |

Official repository addresses (`*.example.invalid`) are
PLACEHOLDERS: they do not exist publicly and are skipped when
fetching. Replace them with real addresses once they exist.
Local SWAPSRV works immediately if the module server listens
on 127.0.0.1:7421.

Higher priority wins candidate selection. Index fetching goes
from highest to lowest priority; a network error in one
repository does not block the others (fallback, mirror last),
but a signature error is hard.

Per-repository transport: `auto` (global Tor/HTTPS), `tor`
(always Tor, fail-closed), `https`/`direct` (direct).
URLs: HTTPS, http only for .onion and loopback.

Commands:

rdza repo list
rdza repo add NAME URL [--priority N] [--transport auto|tor|https|direct] [--signed]
rdza repo remove NAME
rdza repo enable|disable NAME

Legacy `registries { name = "url" }` and `priorities` blocks
still work.

## Signing the index (Ed25519)

An index may carry a `signature` field (`key_id`, base64
`signature`, optionally `repository` and `expires_at`). The client
verifies it on `rdza update`: a repository added with `--signed`
(or `require_signatures = true` in the config) rejects an unsigned
index, an unknown key, an expired signature, a signature bound to
a different repository name, or a mismatched signature — a
signature error is hard, another mirror does not mask it. The
client's trusted public key: `rdza key add <ID.pub> --id ID
--trust full` (keyring `~/.rdza/keyring.rdza`).

The publisher generates a key once and signs every new index:

rdza repo keygen --id main
rdza repo sign repo/index.json --key-file ~/.rdza/keys/main.key --repository main --expires-days 90
rdza repo verify repo/index.json --repository main --key-file ~/.rdza/keys/main.pub

`keygen` writes the pair to `~/.rdza/keys/` (`RDZA_HOME/keys`):
`main.key` private (0600, directory 0700, base64 seed) and
`main.pub` public (base64, `rdza key add` format). Without
`--force` an existing key is never overwritten. The private key
never goes into a repository: `keygen` refuses to write inside a
tree with `.git` in a parent directory (`--out-dir` only outside a
checkout), and RDZA's `.gitignore` ignores `*.key`. Publish only
`main.pub` (e.g. next to the index) and its SHA256 fingerprint
from `keygen`; clients compare the fingerprint out of band.

`sign` signs the file in place by default (`-o OUT.json` writes
elsewhere), validates index entries before signing, and verifies
its own result before writing. `--key-id` defaults to the key
file stem. `--repository NAME` binds the signature to the name
clients add the repository under (`rdza repo add NAME ...`), and
`--expires-days N` (or `--expires-at UNIX`, requires
`--repository`) limits validity — after expiry clients reject the
index, so re-sign before it lapses. Without `--repository` the
signature is unbound and never expires (v1 payload): an old signed
index can be replayed, and `sign` warns about it. The signature
covers the RDZA parser's canonical package list; unknown entry
fields are dropped when signing and missing default fields are
filled in. Re-signing replaces the previous signature.

`--key-file` also accepts an `openssl genpkey -algorithm ed25519`
key (PEM PKCS8) and a hex seed. On platforms without
`/dev/urandom`, `keygen` refuses and points at openssl; keep that
key outside any repository too, e.g. `~/.rdza/keys/main.key`.

A client enforcing the signature:

rdza key add main.pub --id main --trust full
rdza repo add main https://example.test/index.json --priority 1000 --transport https --signed
rdza update
