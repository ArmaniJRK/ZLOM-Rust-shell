# ZLOM-PROC — process manager

Process manager of the ZLOM ecosystem: process list from `/proc`, tree
view, one-shot top-like snapshot (also `--json`), start/stop/kill,
nice/renice priorities for your own processes, and user-service control
via `systemctl --user` with service-manager detection and `--dry-run`.
Rust core with a MOULD core beside it (dependencies are only this repo's
own crates: `../mould` and `../../Translations`).

## Running

    cd Programs/zlom-proc && cargo build --release
    ./target/release/zlom-proc list
    ./target/release/zlom-proc top --json --limit 10

## List, tree, top

    zlom-proc [list] [--user] [--sort pid|cpu|mem|name] [--limit N] [--json]
    zlom-proc tree [--pid PID] [--user] [--json]
    zlom-proc top [--sort cpu|mem|pid|name] [--limit N] [--json]
    zlom-proc show <pid> [--json]

Data comes from `/proc/<pid>/stat|status|cmdline`, `/proc/meminfo`,
`/proc/loadavg` and `/proc/uptime` (`--proc DIR` reads procfs from
elsewhere, e.g. test fixtures). `--user` shows only your own processes,
`--limit 0` disables the limit. `top` is a snapshot, not an interactive
screen; `%CPU` is the average since process start (a single read cannot
know instantaneous usage), `%MEM` is RSS against total RAM.

## Start, stop, kill

    zlom-proc start [--nice N] [--wait] [--log FILE] [--dry-run] -- <command> [args...]
    zlom-proc nice <N> [--wait] [--log FILE] -- <command> [args...]
    zlom-proc stop [--timeout SEC] [--force] [--yes] [--dry-run] <pid>...
    zlom-proc kill [-s SIGNAL|-SIGNAL] [--yes] [--dry-run] <pid>...

`start` runs in the background in a new session by default (output to
`/dev/null` or appended to `--log FILE`) and prints the pid; `--wait`
waits and returns the child's exit code (128+signal when killed by a
signal). `stop` sends SIGTERM and waits 5 s by default; `--force`
escalates to SIGKILL after the timeout (the target is re-checked before
escalating, in case the pid was reused). `kill` without `-s` sends
SIGTERM; the signal may be a name (`TERM`, `SIGKILL`, `usr1`) or a
number (`-9`).

Safety rules, no exceptions:

- never pid 1 or pid <= 0 (init and process groups),
- never the zlom-proc process itself,
- another user's process only after confirmation: interactively
  `[y/N]` or with `--yes` (no terminal and no `--yes` means refusal),
- `--dry-run` shows what would be sent/started and does nothing.

## Priorities

    zlom-proc renice <pid> <nice> [--dry-run]
    zlom-proc start --nice 10 -- <command>

Nice range -20..19, renice only your own processes (root may renice
others; pid 1 never). On start, nice is set in the child before exec
(`setpriority`), so there is no race with an already running process.
Lowering nice below the current value (higher priority) usually needs
root — the error is reported plainly, never silently clamped.

## Services

    zlom-proc service list|status|start|stop|restart|enable|disable|is-active [name]
                       [--user|--system] [--yes] [--dry-run]
    zlom-proc service detect

The default scope is user services: `systemctl --user <action> <name>`.
Detection: systemd only when it runs as PID 1 (`/run/systemd/system`)
and `systemctl` exists; a bare systemctl binary without a running
systemd (container, Termux) is not enough. Without systemd, SysV
(`service <name> <action>`) remains; it has no user services, so user
scope is an error there rather than a silent switch to system scope,
and `enable`/`disable`/`is-active` have no equivalent. With no service
manager at all (Android/Termux) the program says so plainly and points
to `start`/`stop`. Mutating a system service (`--system`) requires
confirmation or `--yes`. `--dry-run` prints the exact command and runs
nothing. The service command's exit code is passed through (e.g.
`status` of an inactive unit gives 3).

## MOULD core

A MOULD core runs beside the Rust core (the `mould_core` pattern from
SWAPSRV): embedded source with `Proces` and `Usluga` shapes, plus
support for user programs:

    zlom-proc mould check <file.mould>
    zlom-proc mould info <file.mould>
    zlom-proc mould emit <file.mould>   # Rust source on stdout
    zlom-proc mould run <file.mould>    # rustc compile + run

`run` compiles to Rust and executes with a time limit (10 s) and output
limit (1 MiB per stream) in a private 0700 temp directory; capabilities
declared in the MOULD source apply as in `mouldc`. Example:
`examples/proces.mould`.

## Help, version, exit codes

`-h`/`--help`, `-V`/`--version`, man page: `man/zlom-proc.1`.
Exit codes: 0 success, 1 error, 2 usage error.

## Limits

Linux/Android (Termux) with procfs; it compiles elsewhere, but process
listing and signals will not work there. No interactive top, no
cgroup/systemd-scope, no signalling process groups (deliberately).
Tests: `cargo test` (/proc fixture parsing, tree building, safety
rules, service detection, MOULD core, CLI smoke tests).
