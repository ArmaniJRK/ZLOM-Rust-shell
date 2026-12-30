# ZLOM plugins — Plugin API 2.0

ZLOM has two kinds of extensions:

- **legacy** `~/.zlom/plugins/*.zlom` — shell scripts run at startup
  (aliases, functions, variables), full user rights,
- **API 2.0 plugins** — directories `~/.zlom/plugins/<name>/` with a
  `plugin.rdza` manifest, loaded dynamically on demand, no shell restart.

## Commands

    plugin list
    plugin search [query]
    plugin info <name>
    plugin install <directory> [--force]
    plugin install <name>[@version] [--force]
    plugin publish <name> [--version V] [--force]
    plugin enable <name>
    plugin disable <name>
    plugin run <name> [--trust-native] [args...]

A plugin may declare its own shell commands (`commands` in the manifest);
calling one loads the plugin dynamically. `ZLOM_NO_PLUGINS=1` disables
both kinds.

## Manifest plugin.rdza

    plugin {
        name = "witaj"
        version = "0.1.0"
        api = "2.0"
        kind = "python"
        entry = "witaj.py"
        description = "Example plugin"
        commands = ["witaj"]
        sandbox = "limits"
        timeout = 10
        permissions {
            fs_read = ["~/docs"]
            fs_write = []
            network = false
            exec = false
            env = ["MY_TOKEN"]
        }
    }

- `api`: API versioning. The host supports 2.x; another major (1.x, 3.x)
  is rejected at install and load time.
- `kind`: `python` (python3 + `zlom_plugin` shim), `rust` or `process`
  (a binary speaking the protocol), `native` (.so via dlopen).
- `entry`: relative path inside the plugin directory; `../` rejected.
- `sandbox`: `full | limits | off`, per plugin (see Isolation).
- `timeout`: seconds 1..3600, default 30; on expiry the plugin process
  group gets SIGTERM/SIGKILL, status 124.

Install copies the directory to `~/.zlom/plugins/<name>` (0700/0600,
binaries 0700), rejects symlinks and packages over 512 files / 64 MiB.
The manifest must be trusted like a startup file (owner, no group/other
write), otherwise the plugin is skipped with a warning.

## Protocol (python / rust / process)

JSON-RPC 2.0 over stdio, one message = one JSON line. The host sends:

    {"jsonrpc":"2.0","id":1,"method":"plugin.run",
     "params":{"api":"2.0","args":["..."],"cwd":"/current/dir"}}

The plugin replies with a result or an error:

    {"jsonrpc":"2.0","id":1,"result":{"status":0,"output":"text"}}
    {"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"..."}}

While running, the plugin may call host methods (separate ids):

- `host.log {message}` — message to the shell's stderr,
- `host.env {name}` — variable value, only from `permissions.env`,
- `host.fs.read {path}` — file content, only under `fs_read` prefixes,
- `host.fs.write {path, content}` — write, only under `fs_write`,
- `host.exec (optional exec_allow allowlist in permissions; clean env, argv/output caps, process-group timeout; host.fs canonical O_NOFOLLOW, atomic 0600, 1 MiB cap) {argv}` — run a command, only with `exec = true`;
  returns `{status, output}`.

Missing permission = JSON-RPC error -32001. host.fs paths are
canonicalized, so symlinks and `../` cannot escape a declared prefix.

Python: the host sets `PYTHONPATH` to the `zlom_plugin` shim
(`~/.zlom/plugin-api/zlom_plugin.py`):

    import zlom_plugin

    @zlom_plugin.command
    def run(args, host):
        host.log("start")
        return (0, "hello!")

    zlom_plugin.main()

Rust: the binary reads the `plugin.run` line from stdin and replies
with one JSON line (example: `examples/plugins/witaj-rust/`).

## Permissions

`permissions` declares: `fs_read`, `fs_write` (path prefixes for
host.fs.*), `network`, `exec`, `env` (extra variables beyond the
PATH/HOME/TERM/LANG whitelist; the process environment is cleaned).

Honest limit: permissions are enforced by the host API and environment
cleaning. In `limits`/`off` mode the plugin is a separate process of
the same user and can reach files or the network outside the host API
on its own. Full isolation requires `sandbox = "full"`.

## Isolation (per-plugin sandbox)

- `full`: bubblewrap — plugin directory read-only at `/plugin`, system
  read-only, tmpfs `/tmp`, declared `fs_read`/`fs_write` mounted at
  their own paths, network only with `network = true`. Missing `bwrap`
  or a startup failure = clear error 126, never a silent downgrade to
  `limits`. On Termux/Android bwrap is usually unavailable — choose
  `limits` consciously.
- `limits`: resource limits (CPU, memory, files, fds), timeout, clean
  environment. No file/network isolation.
- `off`: explicitly no sandbox (timeout and clean environment still apply).

## Native plugins (.so)

`kind = "native"` loads a library with dlopen in a separate helper process (`zlom plugin-native-helper`), with CPU/RAM/time limits and, under `sandbox = "full"`, bubblewrap (network only with `network = true`).
Symbols:

    const char *zlom_plugin_api(void);            // e.g. "2.0"
    int zlom_plugin_run(const char *request_json,
                        char *out, size_t cap);   // status, text in out

This is code inside the host process: **no isolation and no permission
enforcement**. Explicit trust is required: `native_trust = true` in the manifest AND the `--trust-native` flag on `plugin run`. In-process loading only via `--trust-native-inprocess` with `sandbox = "off"` (no isolation or permission enforcement). Example: `examples/plugins/witaj-native/`.

## Package signing and integrity

    plugin sign <dir> [--key key-file]
    plugin verify <dir|name> [--key key-file]
    plugin install <dir> [--key key-file] [--require-signature]

`plugin sign` writes `plugin.integrity.rdza`: SHA-256 of every package file and, with a key (`--key` or `ZLOM_PLUGIN_SIGN_KEY`), an HMAC-SHA256 signature. Install verifies integrity before copying: a changed, missing or extra file, a symlink or a bad signature rejects the package; a signed package without a key is rejected too. The same applies to SWAPSRV registry installs.

Per-plugin limits: a `limits { cpu_secs, memory_mb, max_output_kb }` manifest block (setrlimit CPU/RAM, timeout, output cap). Network: `permissions.network_hosts` allowlist (e.g. `["example.com", "*.example.org"]`) checked by `host.net.check`; raw sockets are blocked only by `sandbox = "full"`.

## Registry via SWAPSRV

A plugin lives in SWAPSRV as module `plugin-<name>`, a
`rdza-package` artifact: one .rdza file (bundle) with a
`plugin_bundle { name, version, api, kind, description }` block
and `file { path, mode, encoding = "base64", content }` blocks
for the manifest and every plugin file. `plugin publish <name>`
builds the bundle from the installed plugin and sends it with
`swapsrv put` (server token/upload consent as usual);
`plugin search [query]` lists packages from `swapsrv list`
(latest version per name, installed marker); `plugin install
<name>[@version]` downloads the bundle (`swapsrv get`, the client
verifies the artifact SHA-256), validates the manifest and paths
(no `../`, duplicates, or limit breaches) and installs through
the same path as a local directory. A bare name with no existing
path means the registry; `--from-swapsrv` forces it.
`native_trust` from a bundle is always cleared — only the local
user grants native trust. The SWAPSRV metadata signature is not
verified cryptographically: the registry is a code source you
trust. Address/token: `SWAPSRV_URL`/`SWAPSRV_TOKEN`; the swapsrv
binary comes from PATH, the bundled `Programs/swapsrv`, or
`ZLOM_SWAPSRV_BIN`. Native .so only: `plugin publish <name>
--native-so [--platform P]` and `plugin fetch <name> [version]
[--platform P]` (dylib artifact).

## Examples

    plugin install examples/plugins/witaj-python
    plugin run witaj Armani
    witaj Armani

    cd examples/plugins/witaj-rust && rustc -O main.rs -o witaj-rust
    plugin install examples/plugins/witaj-rust
    plugin run witaj-rust Armani
