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

## External crates.io dependencies (no cargo, no TOML)

dependencies {
    serde = "crates:serde@^1+derive"
    serde_json = "^1"
}

Bare semver requirement or `crates:name@req[+feature,...]`.
COLA fetches the crates.io sparse index, resolves versions with
backtracking and feature unification, downloads `.crate` files,
verifies SHA-256 against the index and builds the graph with
rustc: proc-macros as dylibs via `--extern` (with an explicit
`--extern proc_macro` like cargo), implicit features of
optional dependencies and weak `dep?/feat` dependencies,
cargo-compatible
build scripts (CARGO_*/OUT_DIR/TARGET/HOST/PROFILE/
CARGO_FEATURE_*/CARGO_CFG_* env, cargo:rustc-cfg/link-lib/
link-search/env, rerun-if-changed, warning directives). Cache in
`~/.cola/registry`, `COLA_REGISTRY_INDEX`/`COLA_REGISTRY_DL`
mirror overrides, `--offline` cache-only, HTTPS_PROXY/ALL_PROXY
proxy support. Downloaded crates' Cargo.toml is only read; the
user project keeps a .rdza manifest only, no Cargo.toml is created.

Ecosystem tools: test (unit + tests/*.rs), bench (benches/*.rs),
fmt [--check], clippy with dependencies and flags after `--`,
doc, doctor.

## Several versions of one crate

Like cargo: the resolver keeps one version per semver
compatibility class (`^1.x` within the major, `^0.22.x`
within the minor, `^0.0.x` exact patch only), so incompatible
classes coexist in one graph — e.g. `base64 0.22` (rdza,
reqwest) and `base64 0.23` (age, hyper-util) at once.
Requirements in the same class unify to one version (features
too, per version), and a conflict inside a class forces
backtracking. Artifacts and rlib metadata are per (crate,
version, features): `target/cola/deps-registry/
libbase64-0.22.1.rlib` and `libbase64-0.23.1.rlib` link into
one graph without collisions. Two versions directly in a
project: rename one, e.g. `base64 = "^0.22"` and
`base64_new = "crates:base64@^0.23"`. Versions from an
existing `Cargo.lock` (duplicates included) are preferred.

## Dev-dependencies

dependencies {
    pomoc = "path:../pomoc"
}
dev-dependencies {
    tempfile = "^3"
    pomoc = "path:../pomoc-dev"
}

The `dev-dependencies` block (same specs as `dependencies`:
path/workspace/swapsrv/crates/bare semver) is built only for
`cola test` and `cola bench` — in workspaces too, per member
and for the root package. `build`, `run`, `check`, `doc` and
`clippy` neither resolve nor build dev-dependencies, so a
broken/missing dev dep cannot block a build. Normal and dev
registry deps resolve in one graph (cargo-style unification),
but dev externs are added only when compiling tests (unit
tests in lib, `tests/*.rs`) and benches (`benches/*.rs`);
lib and bins build without them. A dev dep with the same
local name as a normal dep overrides it in tests (e.g. dev
`base64 ^0.23` over normal `^0.22`) while the lib still links
the normal one. Dependencies' own dev-dependencies (path and
downloaded crates) are ignored, like cargo — only the built
project root's count. The lockfile after `test`/`bench` also
lists dev deps; after `build` only normal ones.

Honest limits: target cfg evaluated by simplified triple
matching; the same crate version as a normal and a build
dependency shares one feature set (cargo builds separate
units); examples (`examples/`) have no build command, so
dev-dependencies do not cover them.

## Without cargo: tests, targets, features, Cargo.toml

`cola test` like cargo: unit tests of the lib and every bin,
integration tests `tests/*.rs` and `tests/*/main.rs`,
doctests (rustdoc --test), examples compiled
(`examples/*.rs`, `examples/*/main.rs`). Selectors `--lib
--bins --bin NAME --tests --test NAME --doc --examples
--example NAME --benches --bench NAME --all-targets
--no-run --no-fail-fast`, a positional filter and harness
args after `--` (e.g. `cola test --lib filter --
--nocapture`). An unknown flag is an error, not a cargo
delegation. Tests see `CARGO_BIN_EXE_<bin>` for every bin.
Bin autodiscovery `src/bin/*.rs` and `src/bin/*/main.rs`
(Translations: translate + 56 programs), built in parallel
(`COLA_JOBS`). `cola run --bin NAME` / `--example NAME`,
`cola build --examples/--all-targets`.

Features like cargo: a `features` block with values (other
features, `dep:name`, `crate/feature`), `--features a,b`,
`--all-features`, `--no-default-features`; a typo in
`--features` is an error. `optional` dependencies build only
when a feature enables them.

A Cargo.toml-only project also builds natively: the manifest
is read natively ([package]/[lib]/[[bin]]/[dependencies]/
[dev-dependencies]/[features]/[workspace], version/path/
features/default-features/optional/package rename), with no
cargo delegation. Git and per-target dependencies
(`[target.'cfg(...)'.dependencies]`) are not supported.

Toolchain: `rust-toolchain.toml` upward from the project
directory selects `~/.rustup/toolchains/<channel>-*/bin/rustc`
(also rustfmt/rustdoc/clippy-driver), like rustup but without
cargo or the shim; `COLA_RUSTC` overrides. The cache
fingerprint includes the rustc version, manifest, build.rs
and dependency artifact stamps — a toolchain change no
longer yields E0786 from a stale .rlib. Registry artifacts
have a stamp cache (rustc/features/target/profile/checksum),
so a repeated `cola test` does not rebuild the whole graph.

The repo root has a workspace `Cargo.rdza` with all
projects: `cola test` / `cola build` / bare `cola` at the
root run over the members; `cola run -p rdza --bin cola`.
