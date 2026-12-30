# RDZA/COLA security audit — 2026-12-30

Scope: `Programs/rdza` (the `rdza` and `cola` binaries): archive
extraction, maintainer scripts, Ed25519 index signatures and keyring,
TLS/Tor transport, secrets and file permissions, command injection in
backends/descriptor steps, traversal in install/remove/purge,
panic/DoS on malformed manifests/archives, `unsafe` code.

Method: code review, probes (including a write-escape attempt under
sandbox `full`) and regression tests. Test results at the end.

## Script/build sandbox (user choice)

Maintainer scripts, COLA descriptor steps, RDZA build backends, cola
build delegation (cargo/make), APK tools, auto-translate rustc
compilation and audit modules run in a sandbox:

    rdza --sandbox=full install <package>
    rdza install --sandbox=limits <package>
    cola --sandbox=off build

Resolution order: `--sandbox` flag > `RDZA_SANDBOX` > config >
default `limits`. Config `~/.rdza/config.rdza`:

    sandbox {
        mode = "limits"
    }

| Mode | Provides | Does NOT provide |
| --- | --- | --- |
| `full` | Linux + bubblewrap (`bwrap` in PATH): user/mount/pid/net/ipc/uts/cgroup namespaces, read-only root, writable only project/package dir and `/tmp`, no network, clean environment (allowlist), seccomp filter (administrative-syscall denylist, EPERM), timeout killing the whole process group, CPU/file-size/core rlimits | Not a VM; the host kernel is shared. The whole project dir is writable, so a build can destroy the project. Caches under `$HOME` (e.g. `~/.cargo`) are read-only — builds needing writes there fail; move caches into the project or consciously choose `limits` |
| `limits` (default) | Environment allowlist (secrets, `LD_*`, `GIT_SSH*` dropped), timeout killing the process group, CPU/file-size/core rlimits, open-file cap | **No filesystem or network isolation** — the process sees the whole disk and network as the user. No memory limit (RLIMIT_AS deliberately omitted: Termux/Android often rejects it and builds exceed it) |
| `off` | Nothing — explicit user choice: full environment, no rlimits, no sandbox timeout | Everything above |

`full` never silently downgrades: it first probes the same sandbox
with `/bin/true`; if that fails (no `bwrap`, user namespaces blocked,
unknown seccomp architecture) the command is **not run** and a clear
`sandbox=full is unavailable ... NOT run ... no silent downgrade`
error is returned.

Platforms, honestly:

- Linux: `full` works when `bwrap` exists and user namespaces are
  allowed. In containers that cannot mount `/proc`, an empty tmpfs is
  used for `/proc` (still full namespaces; tools needing `/proc` may
  fail).
- Termux/Android: user namespaces are usually blocked and `bwrap` is
  not standard — `full` errors out (no downgrade); `limits` is the
  realistic mode. This is a platform limitation, not an isolation
  promise.
- macOS/Windows: `full` unavailable (error, no downgrade); `limits`
  gives the env allowlist and timeout (rlimits are Unix-only).

Exception: non-build cargo commands in `cola` (`run`, `login`,
`logout`, `publish`, `search`, `owner`, `yank`) run normally when the
mode comes from config/default. An explicit `--sandbox` with them is
an error instead of being silently ignored. `rdza run` executes the
user's installed application — not a build, not sandboxed.

Maintainer-script consent is separate from install confirmation:
prompt or `RDZA_ALLOW_SCRIPTS=1`. `RDZA_YES=1` (install confirmation)
no longer authorizes scripts. Refusing consent skips the script;
installation may proceed without it (package may be incomplete).

## Findings and fixes

### Critical / high (fixed)

1. Registry package-name traversal: an entry selected via `provides`
   could carry a name like `../../...` flowing into `package_dir`,
   cache filename and remove paths — write/delete outside `~/.rdza`.
   Every index entry (fresh, cached, bundle) is now validated: name,
   semver version, SHA-256 (64 hex), URL, dependency/relation names.
2. Bundle traversal: bundle manifest did not validate `name`,
   `version`, `file`, SHA; `file` was used for both reading and
   writing into cache. `file` must now be a single `.tar.gz`
   filename; name/version/SHA validated; bundle size capped.
3. Cached index bypassed signatures: `cached_index()` accepted any
   JSON in `lists/` without Ed25519 verification, even with
   `require_signatures=true`. Cache now follows the same policy as a
   fresh index; repository name validated before use as a filename.
4. Signature failure could be masked by another repository's
   success. Parse/signature failure is now a hard error; only network
   unavailability allows fallback.
5. Transport downgrade via redirects: only the initial URL was
   validated; reqwest could redirect HTTPS→HTTP or onion→clearnet.
   Every redirect (max 5) must now pass the same validation; URLs
   with credentials, whitespace/control/backslash rejected; Tor
   proxy without credentials/paths, port != 0, raw value not echoed
   in errors.
6. Archive extraction followed symlinks: tar via `Archive::unpack`,
   external formats validated only after extraction (symlink then
   write through it before validation), device/FIFO/socket entries,
   setuid/setgid/sticky, duplicates, entry-count/size bombs,
   unbounded single-file decompression into memory. Now: own safe
   tar extractor (regular files and directories only; links/devices/
   FIFOs rejected; limits 100k entries, 1 GiB/file, 2 GiB total;
   setuid/setgid/sticky stripped), tar.bz2/xz/zst/lz4 streamed
   through the decompressor into that extractor, own ZIP/JAR/APK
   extractor (stored+deflate, ZIP64, CRC-32, rejects encrypted/
   link/traversal/duplicate entries), 7z/RAR prefer `bsdtar`
   (secure extraction) with `7z`/`unrar` fallback only after listing
   preflight rejecting traversal and links, RPM with
   `rpm2cpio | cpio -itv` preflight and `--no-absolute-filenames`,
   streaming capped single-file decompression.
7. `.deb`: ar member name flowed into a temp path (`../` = write
   outside destination); control dir lived inside the data
   destination (data.tar could overwrite `postinst`). Now member
   allowlist, fixed temp names, control in a separate temp dir
   outside data.
8. Manifest traversal: `conffiles` joined to package paths
   unvalidated; `application.bin` with `../` could overwrite
   `target/release/<bin>`; runtime/tool/library names starting with
   `-` were option injection (pkg-config now called with `--`).
   Manifest validates conffiles, scripts, bin, entrypoint, runtime,
   tools/runtimes/libraries and relations; manifest size max 1 MiB.
9. Script consent: `RDZA_YES=1` also authorized maintainer scripts;
   timeout killed only the direct child. Now separate consent (see
   above) and sandbox process-group kill.
10. Git: no `--`, submodules, terminal prompt, SCP host starting
    with `-` = ssh option injection, credentials in URL. Now URL
    validation (only https/ssh/git@host:path, no credentials),
    `--no-recurse-submodules`, `--`, `GIT_TERMINAL_PROMPT=0`,
    `GIT_CONFIG_NOSYSTEM=1`.
11. Prefetch wrote downloaded bytes to cache before SHA-256
    verification, unbounded thread count, cache filename from
    unvalidated name/version. Now validation, chunks of 8 threads,
    SHA before write, private atomic write.

### Medium (fixed)

12. State files (config, keyring, status, history, audit log) had
    default permissions and followed symlinks on write/append. Now
    `RDZA_HOME` 0700, private atomic 0600 writes (rename replaces a
    symlink), appends refuse symlinks, URLs in errors/logs without
    userinfo/query/fragment, token/password/secret/api-key arguments
    redacted in logs.
13. Parser DoS: the `.rdza` format parser recursed without a depth
    limit (stack overflow on a crafted manifest/config), no document
    size cap. Now depth max 32, source max 16 MiB; translation_ir
    expression parser depth max 128, input max 1 MiB. Size caps also
    for keyring (1 MiB), key file (64 KiB), bundle (512 MiB),
    autopsy/meth analysis (512 MiB), archive listings (16 MiB) and
    audit-module output (1 MiB, 30 s timeout, sandbox).
14. `autopsy` followed symlinked directories (cycles, escaping the
    tree); `walk_files` listed symlinks (pack/status could wander
    e.g. into `~/.ssh`); `copy_tree` had no depth cap. Now no symlink
    following, depth/count limits.
15. OpenSSH Ed25519 key parsing took the last 32 bytes of an
    arbitrary blob. Now strict structure validation; verification
    uses `verify_strict`.
16. Index signature v2: optional `repository` and `expires_at`
    fields bind the signature to a repository and expiry (payload
    `rdza-index-v2\0<repo>\0<expires>\0<packages-json>`); v1
    (packages JSON only) still accepted for compatibility.

## Residual risks (conscious, documented)

- Without `require_signatures=true` an unsigned index is accepted
  with a warning. Signature v1 has no expiry or repository binding —
  an old signed index can be replayed. There is no per-archive
  publisher signature; archive integrity is the index SHA-256.
- Git installs are not pinned to a commit or signed.
- Build recipes (Cola.rdza, Makefile, Cargo build.rs, backend
  scripts) are executable code. The sandbox limits impact but does
  not make an untrusted recipe safe — especially `limits`/`off`.
- 7z/rar fallback through external tools: listing preflight rejects
  traversal/links, but listing-parser vs extractor differences are a
  residual risk; `bsdtar` is preferred.
- A local attacker with write access to `RDZA_HOME` can still tamper
  with state; 0700/0600 permissions protect against other users, not
  same-account compromise.
- The crypto module (age) was sound: no-echo passphrase, 0600
  output, no overwrite, no passphrase logging.

## `unsafe`

The only new `unsafe` is in `src/sandbox.rs` (Unix): `pre_exec` with
async-signal-safe `setpgid`/`setrlimit`/`getrlimit`/`dup2`/`fcntl`
and process-group `kill` on timeout, with safety comments. Elsewhere
there is no `unsafe` (only the word in strings/comments).

## Tests

- `cargo test` does not run on this machine: cargo/rustc 1.75.0,
  `Cargo.lock` v4 (`lock file version 4 requires
  -Znext-lockfile-bump`), and `Cargo.toml` requires Rust 1.85. A
  toolchain limitation, not a test result.
- Standalone `rustc --test` (1.75): rdza library + Translations +
  tempfile stub: **35/35 tests pass**, including new sandbox tests
  (mode/flag parsing, env allowlist drops secrets/`LD_*`,
  `full`-unavailable is a clear error with no downgrade, `limits`
  runs and timeout kills) and format tests (deep nesting rejected).
- `full` probe on this machine: after the `/proc` fallback the probe
  passed, writing inside the project dir works, writing to `$HOME`
  is refused (read-only), no escape file was created. Earlier, when
  the probe failed mounting `/proc`, an error was returned with no
  downgrade — as designed.
- `cola` binary built with standalone rustc: `cola --sandbox=limits
  build` does not leak `MY_SECRET_TOKEN` into the step,
  `--sandbox=full build` works, `--sandbox=banana` and
  `--sandbox=full publish` are clear errors.
- New regression tests in `src/main.rs`/`src/polish.rs` (index-name
  traversal, bundle, deb, zip-slip, tar link/setuid, URL/git,
  conffiles/bin) are written but **not run**: the `rdza` binary needs
  crates (reqwest, serde, tar, flate2, ed25519-dalek...) that
  standalone rustc here does not have. `src/main.rs` passed rustc
  syntax/type checking down to the missing-crate level; real errors
  found that way (usage format string, `rsplit_whitespace`, deb path
  types) were fixed.
- Two previously broken library tests were fixed along the way: a
  missing `read_descriptor` wrapper (tests did not compile) and the
  chimera test with same-line assignments (parser requires separate
  lines) — both failed independently of this audit.
