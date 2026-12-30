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
