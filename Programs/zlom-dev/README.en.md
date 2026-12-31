# ZLOM-DEV — dev center

One program for day-to-day work on a project in the ZLOM
ecosystem: git, Rust builds via COLA (or cargo), RDZA, project
diagnostics, and a MOULD core beside the Rust core (the
`mould_core` pattern from SWAPSRV, dependencies `../mould`
and `../../Translations`).

## Running

    cd Programs/zlom-dev && cargo build --release
    ./target/release/zlom-dev --help
    ./target/release/zlom-dev doctor

The project is detected from the current directory upwards via
`Cola.rdza` / `Cargo.rdza` / `Cargo.toml` (legacy `OdRdza.rdza`);
`--dir DIR` (or `-C`) points at another starting directory.

## Commands

Project:

    zlom-dev info              detected project: root, kind, manifests
    zlom-dev doctor            diagnostics: manifests, layout, git, tools

Git — safe wrappers; destructive commands
(reset/clean/checkout/restore/rebase/merge/stash/...) are not
exposed at all:

    zlom-dev git status
    zlom-dev git log [-n N] [--graph]
    zlom-dev git branch [NAME]
    zlom-dev git diff [--staged]
    zlom-dev git add <PATH...>
    zlom-dev git commit -m MESSAGE
    zlom-dev git pull [REMOTE [BRANCH]]     # --ff-only only
    zlom-dev git push --yes [REMOTE [BRANCH]]

Push without an explicit `--yes` is refused and nothing is sent;
`--force`/`--delete` never pass through.

Rust — `cola` when available, otherwise `cargo`; arguments are
forwarded unchanged (for these commands `--json` belongs to the
tool; put the global `--json` before the command):

    zlom-dev build|test|check|fmt|clippy [ARGS...]

RDZA and COLA explicitly (no silent fallback):

    zlom-dev rdza search <TEXT...>
    zlom-dev rdza info <PACKAGE>
    zlom-dev rdza install --yes <PACKAGE...>  # refused without --yes
    zlom-dev rdza doctor|list
    zlom-dev cola build|test|check|clean|package|rebuild [ARGS...]
    zlom-dev cola apk [build|check|install|run] [ARGS...]
    zlom-dev cola img|iso build|verify|info [ARGS...]
    zlom-dev cola doctor [ARGS...]

MOULD:

    zlom-dev mould check|info|emit|run <FILE.mould>
    zlom-dev mould translate <LANGUAGE> <FILE.mould>

## JSON

`--json` (before the command, or after it for info/doctor/git/
rdza/mould) returns JSON: the project, doctor checks, or
`{tool, program, args, exit_code, success, stdout, stderr}`
for tool commands.

## Environment

`ZLOM_DEV_GIT`, `ZLOM_DEV_COLA`, `ZLOM_DEV_CARGO`, `ZLOM_DEV_RDZA`
override a tool's path; an empty value disables the tool
(e.g. `ZLOM_DEV_COLA=` forces cargo). Also useful in tests with
fake tools.

Exit codes: 0 ok, 1 tool error or doctor FAIL,
2 usage error / safety refusal.
