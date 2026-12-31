# Wrapper modules: autonomous programs via SWAPSRV

Every ZLOM ecosystem program (`zlom-edit`, `zlom-proc`, `zlom-db`,
`zlom-dev`, `zlom-ai`, `zlom-usb`, and future ones) can run as an
autonomous module: the wrapper in `zlom` launches it from a manifest,
registers it with SWAPSRV, sends heartbeats, and exchanges IPC
messages. A module does not need to know about the wrapper — it
receives environment variables, and the protocol is plain SWAPSRV
artifacts (put/get), so any program can implement it itself,
including through the `swapsrv` CLI.

Implementation: `Programs/zlom/src/wrapper.rs` (zero dependencies),
manifests: `Programs/wrappers/<name>.rdza`.

## Commands

```sh
zlom wrapper list [--json]              # modules, binary, status, pid
zlom wrapper run <module>               # autonomous background start
zlom wrapper run <module> --foreground  # supervisor: heartbeat + restart
zlom wrapper run <module> -- <args>     # arguments for the program
zlom wrapper status [<module>] [--json]
zlom wrapper stop <module> [--force]    # SIGTERM, --force adds SIGKILL
zlom wrapper restart <module>
zlom wrapper discover [--json]          # SWAPSRV registrations + local
zlom wrapper heartbeat <module>         # one-shot heartbeat
zlom wrapper publish <topic> <text...> [--from NAME]
zlom wrapper subscribe <topic> [--raw] [--follow] [--interval SEC]
```

Global options before the command: `--server URL`,
`--state-dir DIR`, `--manifest-dir DIR`. SWAPSRV address:
`SWAPSRV_URL`, default `http://127.0.0.1:7421`; token only via
`SWAPSRV_TOKEN` (never argv — visible in `ps`). Writing to SWAPSRV
requires a server with uploads enabled
(`swapsrv serve --allow-upload --token ...`).

## Manifest

`Programs/wrappers/zlom-db.rdza` (search order: `--manifest-dir`,
`$ZLOM_WRAPPER_DIR`, `~/.zlom/wrappers`, `./Programs/wrappers`,
directories relative to the `zlom` binary; known programs also have
a built-in entry, so an installed `zlom` alone can run them from
PATH without the repo):

```text
wrapper {
    name = "zlom-db"                  # a-z, 0-9, -, _
    version = "0.1.0"
    description = "Local ZLOM database"
    command = ["zlom-db"]             # argv, no shell
    capabilities = ["database", "kv"] # declaration for discovery
    publish = ["zlom-db.events"]      # IPC topics (declaration)
    subscribe = ["zlom-db.queries"]
    autonomous = true                 # false = wrapper will not launch
    restart = "on-failure"            # never | on-failure (supervisor)
    restart_max = 3
    heartbeat_secs = 10               # 1..=3600
}
env { ZLOM_DB_PATH = "/tmp/db.rdza" }  # optional; not SWAPSRV_TOKEN
                                       # or ZLOM_WRAPPER* (wrapper sets those)
```

The module binary is looked up in: the explicit `command` path,
PATH, `~/.zlom/bin`, and
`Programs/<name>/target/{release,debug}/<name>` relative to the
working directory and the `zlom` binary (repo layout before
installation). A missing binary is an explicit error on `run` and a
"brak binarki" (missing binary) entry in `list` — that is how
`zlom-usb` behaves until the program is built.

## SWAPSRV protocol

SWAPSRV only knows artifacts, so registration and IPC are `.rdza`
artifacts (kind `rdza-package`) overwritten with `X-Force`,
protocol version `0.1.0`:

| Purpose | SWAPSRV module | File | Block |
| --- | --- | --- | --- |
| registration/heartbeat | `wrapper-<name>` | `registration.rdza` | `wrapper_registration` (name, version, pid, status, started, heartbeat, capabilities, publish, subscribe, host) |
| IPC message | `wrapper-ipc-<topic>` (dots → `_`) | `message.rdza` | `wrapper_message` (topic, from, ts, payload) |
| discovery | `GET /` + `GET /module/wrapper-<name>/0.1.0` | — | `wrapper-*` modules excluding IPC |

Equivalent manual use, e.g. a program's own heartbeat:

```sh
swapsrv put wrapper-my-program 0.1.0 registration.rdza --force
swapsrv get wrapper-ipc-zlom-db_events 0.1.0
```

IPC holds the **last message per topic** (a control/status channel,
not a queue): text payload up to 64 KiB, control characters other
than `\n\t\r` rejected. Files and larger data go through plain
`swapsrv put`. `subscribe --follow` polls every `--interval`
seconds (default 2) and prints only changes, until Ctrl-C.

## Local fallback

Starting a module never depends on SWAPSRV. When the server is
unreachable or refuses writes (e.g. uploads disabled, 403),
registration and IPC land in the state directory
(`~/.zlom/wrappers-state/registry|ipc`, change with
`$ZLOM_WRAPPER_STATE` or `--state-dir`), and the command states
plainly that it is operating locally and why. `discover` merges
SWAPSRV registrations with local ones (the SWAPSRV entry wins per
name) and, when the server is down, shows the local ones with the
reason.

Local state always exists: `<name>.state.rdza` (pid, status,
heartbeat, exit code, registration source) and `<name>.log`
(background module stdout/stderr). Status is computed from the
state file plus a live pid check: `running` in the file with a dead
pid shows as `stale`, never pretending the module is up.

## Module environment

A launched program receives `ZLOM_WRAPPER=1`,
`ZLOM_WRAPPER_MODULE=<name>`, `ZLOM_WRAPPER_STATE=<state dir>`,
`SWAPSRV_URL=<address>`, the inherited `SWAPSRV_TOKEN` (if present
in the wrapper's environment), and variables from the manifest
`env` block.

## Supervisor (`--foreground`)

The wrapper stays in the foreground: heartbeat every
`heartbeat_secs`, restart on `restart = "on-failure"` up to
`restart_max` times (1 s pause), SIGINT/SIGTERM to the supervisor
stops the module with SIGTERM and the supervisor returns
`128+signal`; otherwise it returns the module's exit code. In
background mode only the supervisor or an explicit
`zlom wrapper heartbeat <module>` refreshes the heartbeat — an
autonomous module may also publish its own registration using the
protocol above.

## Limitations (honestly)

- IPC is the last message per topic: no queue, no acknowledgements,
  no push subscriptions; `--follow` is polling.
- Registration is a declaration (pid/host from the publishing
  machine); discovery does not verify the process is really alive —
  heartbeat age and local `status` are for that.
- The client speaks HTTP only (localhost/Tor onion), like the
  `swapsrv` client; https is rejected explicitly.
- Manifest `publish`/`subscribe` topics are a declaration for
  discovery; the wrapper does not enforce them.
