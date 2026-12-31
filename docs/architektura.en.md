# Architecture and module boundaries

Polski: [architektura.md](architektura.md)

The ecosystem is a set of separate programs, not one monolith.
Each program is its own binary with its own crate, tests and
documentation; the scope is large, so the boundaries below are a
rule, not a wish: a program does its own job and does not take
over another program's responsibility.

## Program map

| Program | Responsibility | What it does NOT do |
|---|---|---|
| `Programs/zlom` (ZLOM) | shell: REPL, scripts, jobs, mux, plugins, automation (cron/queue/notify), command guard | not a package manager or builder; does not isolate programs it runs (see SECURITY.en.md) |
| `Programs/rdza` (RDZA) | package manager: indexes, install, transactions, signature verification, autopsy/meth | does not build projects (that is COLA), not a shell |
| `Programs/rdza` (COLA) | builder standing in for cargo/make: build/test, APK, .img/.iso images, backends | does not manage installed system packages (that is RDZA); invoked as `cola <action>`, never `rdza cola` |
| `Translations/` | code translators for 8 languages: `translate` + 56 language2language programs, shared IR | does not run code without explicit `--run`; no Go/Java/PHP (those live only in CX80) |
| `Programs/mould` (MOULD) | the MOULD language: `mouldc`, shapes, in-code capabilities, compilation via Rust | not a shell or package manager |
| `Programs/cx80` (CX80) | x11 language engine: 11 cores over a shared AST/IR, mixed syntax, emit, zlom-ai guard | does not replace Translations or the language2language scripts; execution via compilation to Rust, not native runtimes |
| `Programs/swapsrv` (SWAPSRV) | local module/artifact server: program and module index, put/get with token and consent, autostart | not a public registry; localhost only by default, never exposes itself to the network |
| `Programs/zlom-ai` | offline assistant and auditing app: module tests, combined audit and schedule, rule-based fixer, self-learning (weights + BM25) | not an LLM and does not train a model; the audit is heuristics, not a SIEM or antivirus |
| `Programs/zlom-edit` | TUI text and code editor | not an IDE with a debugger or LSP server |
| `Programs/zlom-proc` | processes from `/proc`, tree, priorities, user services | does not manage root system services |
| `Programs/zlom-db` | local KV/table/config/service-registry store | not a database server or SQL |
| `Programs/zlom-dev` | dev centre: git, build/test via COLA/cargo, doctor | push only with explicit `--yes`; does not publish releases itself |
| `Programs/zlom-usb` | USB devices, mount/eject/modeswitch, adb/fastboot/heimdall detection | format only removable media with confirmation; does not bypass device locks |
| `Programs/zlom-clover` | demo slot in the terminal, virtual credits | no real money, deposits or casino links |

The discreet communicator and Przypał are a separate project
outside this repo and deliberately not part of the ZLOM ecosystem.

## How programs talk to each other

- **CLI, no hidden dependencies.** A program calls another program
  as a process (CX80 asks `zlom-ai explain command`, zlom-ai calls
  `rdza meth analyze --json`, ZLOM has an `rdza` passthrough
  builtin), or through a path crate from this repo (`translations`,
  `mould`). A missing binary in PATH means a clear error or a
  documented fallback, never silent pretending.
- **The SWAPSRV index** (`swapsrv index`, `GET /index`) lists
  shareable programs and modules: name, version, capabilities,
  published modules with SHA-256. Other programs consume it
  (zlom-ai takes its audit list from it, `zlom wrapper discover`,
  `cx80 index`); local reads without a token only from loopback,
  publishing still needs token + consent.
- **Wrappers** (`Programs/wrappers/*.rdza`) describe autonomous
  modules: manifest, capabilities, publish/subscribe. Wrapper IPC
  is SWAPSRV artifacts (registration, heartbeat, last message per
  topic with polling) with a local fallback when the server is down.
- **SWAPSRV autostart:** on ecosystem program start a hook checks
  the local server's health and raises the daemon under a lock,
  localhost only; failure is a warning, the program runs on.
  Disable with `SWAPSRV_AUTOSTART=0` or config.

## Copied shared modules

Three modules are deliberately copied into programs instead of a
shared crate, so each program builds on its own:

- `mould_core.rs` — the MOULD core beside the Rust core in every app;
- `swapsrv_autostart.rs` — canonical copy in `Programs/common/`;
- `platform.rs` — platform and capability detection.

Synchronisation rule: a fix in the canonical copy (`Programs/common/`,
and for `mould_core` the program it originated in) is carried to
every copy in the same package; copies stay identical apart from
the program header. Drift between copies is a bug, not a variant.

## Boundary rules

1. Separate binary, crate, tests and PL+EN documentation.
2. Rust core + MOULD core side by side in every application.
3. COLA and RDZA are separate programs; `cola <action>`, never `rdza cola`.
4. Communication via CLI, the SWAPSRV index or wrapper IPC —
   no hidden dependencies, no reaching into another program's state.
5. Consent and control both ways: nothing sends, publishes or
   changes another system without the user's explicit consent.
6. A feature is not done when only its flag or module exists —
   end-to-end verification and honest limits in the docs count.
