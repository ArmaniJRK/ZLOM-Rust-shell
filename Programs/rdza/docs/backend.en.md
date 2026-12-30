# RDZA build backends — writing your own

A build backend tells RDZA how to build, test, install and clean a
project. Registered backends:

    rdza backend list
    # cola, cargo, cmake, make, script, npm, gradle, python

Detection is automatic by marker file (`Cargo.toml`,
`CMakeLists.txt`, `Makefile`, `build.sh`, `package.json`, Gradle
files, `pyproject.toml`/`setup.py`/`requirements.txt`; the
`Cola.rdza` descriptor wins). Manual choice:
`rdza build --system <backend>`, or in the `rdza.rdza` manifest:

    build {
        system = "script"
    }

Shared actions: `rdza backend run <build|test|install|clean>
[--system BACKEND] [--dir DIR]`, detection:
`rdza backend detect [--dir DIR]`.

## Way 1: descriptor, no code (like COLA)

Put `Cola.rdza` in the project root with action blocks and steps:

    dependencies {
        tools = ["sh"]
        libraries = []
    }

    build {
        step {
            program = "sh"
            args = ["build.sh"]
        }
    }

    test {
        step {
            program = "sh"
            args = ["test.sh"]
        }
    }

Works immediately: `rdza build`, `cola test|install|clean`.
A step may set `cwd` (must stay inside the project) and an `env`
block. `dependencies.tools` are checked before running, `libraries`
via pkg-config. Full example: `examples/backend-przyklad/`.

## Way 2: script backend

A project with `build.sh` is auto-detected as the `script` backend:
actions are `build.sh`, `test.sh`, `install.sh`, `clean.sh`
(missing `test.sh`/`install.sh` is a clear error, missing
`clean.sh` cleans nothing). Good when a tool has no format of its own.

## Way 3: Rust module

Quick start:

    rdza backend new ninja
    # creates ninja-backend/ with Cola.rdza, src/ninja.rs,
    # README and build/test/install/clean.sh scripts

Or copy the template `src/backend_template.rs` (TODO markers, not
registered). The contract is the `BuildBackend` trait in
`src/backend.rs`:

```rust
pub trait BuildBackend {
    fn name(&self) -> &'static str;
    fn detect(&self, root: &Path) -> bool; // marker file
    fn build(&self, root: &Path, extra: &[String]) -> Result<(), String>;
    fn test(&self, root: &Path, extra: &[String]) -> Result<(), String>;
    fn install(&self, root: &Path, extra: &[String]) -> Result<(), String>;
    fn clean(&self, root: &Path) -> Result<(), String>;
}
```

Steps:

1. Module in `Programs/rdza/src/<name>.rs` implementing the trait;
   run commands via `crate::build::execute(program, args, root)`.
2. `mod <name>;` in `src/main.rs`.
3. Register in `backend::registry()` (order = detection priority)
   and add the name plus auto-detection in `build::detect_backend`
   (for `--system <name>`).
4. Tests: detection in a temp dir and building a sample project,
   pattern in `src/backend.rs`.

Return a clear error for a missing standard action (e.g. Gradle
install) instead of faking success.

## Security

- Steps run in the project directory, without a shell; pass
  arguments as a list, never build command strings.
- An COLA step `cwd` cannot leave the project (checked, including
  symlinks).
- A descriptor and scripts are an executable recipe, not a sandbox:
  run only trusted projects; installation needs user consent like
  packages do.
- A backend does not install system packages; a missing tool is an
  error naming the tool.
