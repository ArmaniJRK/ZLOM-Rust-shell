# COLA native builder
Projects with a Cola.rdza/Cargo.rdza manifest (package block) build
natively via rustc, no Cargo.toml. Cargo.toml is generated only
with --compat-cargo (legacy opt-in). Path dependencies build
recursively to rlib, swapsrv: deps are fetched from SWAPSRV,
incremental fingerprint cache, cola.lock.rdza lockfile, build.rs
with clean env and 60 s timeout. Commands build/check/test/run/
clean/doc/fmt/clippy. Honest limits: no crates.io ecosystem,
registry proc-macros or full cargo workspaces; APK packaging still
needs Android tools or cola apk via cargo-apk.

A `swapsrv:name@version` dependency: COLA first tries a ready
`.rlib` library (`?kind=rlib`) and uses it directly as `--extern`;
only without one does it fetch and compile the source. The `.rlib`
ABI depends on the rustc version — SWAPSRV artifact metadata
carries a `rustc` field.

Semver from SWAPSRV: `swapsrv:name@req` accepts `^1.2`, `~1.2.3`,
`>=1,<2`, `=1.2.3`, `1.x`, `*`, `latest`; a bare full `x.y.z` is
exact (as before), bare `1`/`1.2` is caret like cargo. COLA reads
`GET /module/<name>`, picks the highest matching version
(prereleases only when the requirement names one), and records the
resolved version in the lockfile. `--offline` resolves from the
`target/cola/deps` cache only.

Basic workspaces: a root `workspace { members = [...] }` block
(optional `exclude`, optional root package). build/check/test/
clean/doc/fmt/clippy run over members in dependency order; `-p
NAME` selects one, `--workspace`/`--all` all (the default),
`--exclude NAME` skips. Member deps: `workspace:pomoc@^0.2` or
`path:../pomoc@^0.2` (requirement checked). No shared target,
profiles or field inheritance. Example: examples/native/.

`cola doctor [--offline]` checks the toolchain: rustc (required,
warns below 1.85), cargo/rustfmt/clippy-driver/rustdoc/make/cc,
installed rustc targets, the project manifest/workspace and
SWAPSRV reachability; exit 1 only on FAIL.

`cola doc` runs rustdoc over lib and bins with dependency
`--extern`s (unless `--no-deps`), `--crate-version`, optional
`--document-private-items`/`--open`, and writes a landing
`target/cola/doc/index.html` (shared index for a workspace).
