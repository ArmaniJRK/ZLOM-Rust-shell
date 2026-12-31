# zlom-ai auditing app and SWAPSRV autostart

A small security package for the ZLOM ecosystem: the ClamAV,
auditd, Wazuh, OpenDKIM and meth modules gathered into the zlom-ai
auditing app, which tests all programs periodically, while the
SWAPSRV server starts itself when any program starts and exposes
an index of shareable programs/modules.

Assumption: Armani's "OpenDKM" is understood as OpenDKIM (DKIM
mail signing and verification, a milter), because no security
tool named OpenDKM exists. If something else was meant, say so
and the module can be swapped.

## Combined audit

```bash
zlom-ai audit all          # 12 programs + ClamAV/auditd/Wazuh/OpenDKIM/meth (17 modules)
zlom-ai audit security     # only the 4 security modules
zlom-ai audit modules      # only the 12 programs
zlom-ai audyt              # alias
zlom-ai audit all --json
zlom-ai audit report       # last audit
zlom-ai audit history      # audit history
```

One combined report: verdict (OK/WARN/FAIL/CRITICAL, exit codes
0/1/2/3), the WARN/CRITICAL/INFECTED/SKIP list, the trend vs the
previous audit of the same scope (better/worse/unchanged/first)
and SWAPSRV status (autostart, index program count, localhost-only
bind — WARN when wider). SKIP (missing tool, e.g. auditd/Wazuh/
OpenDKIM on Termux) is not an audit failure but is counted
explicitly. History: `~/.zlom-ai/audits/` (0600, rotated at 100
audits). The program list comes from the SWAPSRV index when the
server runs; otherwise the built-in list applies.

Security modules individually:
`zlom-ai test clamav|auditd|wazuh|opendkim|meth` (details:
docs/zlom-ai-testy.en.md). Read-only/report by default, offline;
quarantine, rules and config only explicitly with `--apply` and
a backup. ClamAV never updates its database (freshclam manually),
OpenDKIM checks DNS only with explicit `--dns`.
Meth (`test meth [path]`, alias `meth`) analyzes ELF/PE/APK
binary metadata offline: sections with entropy, imports,
PIE/NX/RELRO hardening; without a path, the ecosystem
binaries. It prefers `rdza meth analyze --json`, otherwise
a built-in parser. Findings are heuristics (entropy > 7.2,
.symtab, missing PIE/NX/RELRO, undeclared network imports,
SHA-256 change), with no payload signatures — hints, not
proof.

## Periodic testing (schedule)

The schedule is **off** by default. You enable it explicitly:

```bash
zlom-ai audit schedule --every daily            # dry-run: what it would install
zlom-ai audit schedule --every 6h --modules security --notify --apply
zlom-ai audit schedule status
zlom-ai audit schedule off
zlom-ai audit daemon --once                     # one manual run
zlom-ai audit daemon                            # background loop
```

Intervals: `6h|12h|daily|weekly`, scope `--modules all|security|list`.
Backend on `--apply`: ZLOM cron first
(`zlom cron add --name zlom-ai-audit --every 6h -- zlom-ai audit all`;
needs the ZLOM cron daemon: `zlom cron daemon --detach`),
otherwise a systemd user timer (Linux with systemd only),
otherwise the daemon with clear instructions. State:
`~/.zlom-ai/schedule.rdza` (0600): last/next run, last verdict,
missed runs detected and reported. The daemon has a
single-instance lock and a rotating log. Notifications are
opt-in `--notify` only (bell + notify-send/termux-notification
when available) and only on failure or a verdict change — no
spam on OK.

On the phone (Termux): the daemon in a separate Termux session
or ZLOM cron with its daemon is simplest. Android may kill the
background process — the next audit/status shows missed runs.
auditd/Wazuh/OpenDKIM are usually SKIP on Termux; ClamAV works
after `pkg install clamav` and a one-off online `freshclam`.

## SWAPSRV autostart and index

When ecosystem programs start (zlom, cx80, rdza, cola, mouldc,
translate, zlom-ai, zlom-edit, zlom-proc, zlom-db, zlom-dev,
zlom-usb), the shared `swapsrv_autostart` module checks the local
SWAPSRV health (GET /health on 127.0.0.1:7421, short timeout,
never blocks startup). If the server is down it starts a
background daemon under a lock against several programs racing
(pid/log in `~/.swapsrv/`, 0700/0600, localhost-only bind by
default, write token as before). Autostart failure is only a
warning; the program runs on. Skipped for `-h`/`--version` and
in tests (`SWAPSRV_AUTOSTART=0`). SWAPSRV never autostarts itself.

```bash
swapsrv autostart status|on|off
swapsrv ensure     # idempotently ensure the server
swapsrv stop       # only its own pidfile daemon (process verified)
swapsrv index [--json] [--capability X] [--search TEXT] [--format rdza]
cx80 index [--json]
zlom wrapper discover   # discovery via the index + registrations
```

Disable with `SWAPSRV_AUTOSTART=0` or `autostart = false` in
`~/.swapsrv/config.rdza`. Autostart works when the swapsrv binary
is on PATH, beside the program, in `$PREFIX/bin` or the RDZA
cache; otherwise a warning only when forced with env=1.

The index (`GET /index`, JSON or `?format=rdza`, `?capability=`
and `?search=` filters) exposes for sharing: ecosystem programs
with versions, wrappers from `Programs/wrappers/*.rdza` (name,
version, description, capabilities, publish/subscribe,
autonomous) and published modules (name, version, kind,
platform, SHA-256, size). The cache refreshes when manifests or
modules change. Local reads need no token only from loopback;
publishing still needs a token and consent. The index holds no
secrets, tokens or home paths and is local — not a public
registry. The daemon lives until `swapsrv stop` or a device
restart; on Termux Android may kill the background process, and
the next ecosystem program raises it again.

## Honest limits

- ClamAV: detection quality = the signature database and its
  freshness; an offline scan never updates it; quarantine moves
  a file, it does not cure it.
- auditd: practically unavailable on Termux without root; logs
  usually need root; anomalies are a heuristic, not a SIEM.
- Wazuh: local files/commands only, no API/dashboard/network;
  the report does not replace the Wazuh console.
- OpenDKIM: config and format; full verification needs the DNS
  public key and MTA canonicalization; it does not replace a
  mail-sending test.
- Schedule: the daemon works only while the process lives; ZLOM
  cron needs the ZLOM cron daemon; the systemd timer is Linux-only.
- Autostart: needs the swapsrv binary on PATH/beside the program;
  the index is local, not a public registry.
