//! COLA: jeden backend budowania RDZA, działa jak dawna OdRdza, ale
//! nazywa się COLA. Zwykły program `cola` (binarka `src/bin/cola.rs`
//! albo wrapper `scripts/cola`), deskryptor `Cola.rdza`; legacy
//! `OdRdza.rdza` czytany tylko jako zgodność konfiguracji.
//!
//! COLA stoi w miejscu cargo: komendy jak cargo (build, check, test,
//! run, add, publish, ...) deleguje do prawdziwego cargo z tymi samymi
//! argumentami i kodem wyjścia, komendy jak make (cel domyślny, -j,
//! -C, -f, VAR=wartość, cele z Makefile) obsługuje przez make albo
//! deskryptor Cola.rdza, a APK buduje w Rust przez cargo-apk
//! (`cola apk build`, skrót `cola build --apk`). COLA nie reimplementuje
//! wnętrzności cargo/rustc — deleguje do nich.
//!
//! Moduły: Chimera CI (pipeline z deskryptora), Maltego (eksport encji
//! i transformów grafu pakietów), budowanie APK przez cargo-apk oraz
//! automatyczne tłumaczenie obcych entrypointów na Rust przed buildem.
//! Rdzeń Rust, transport Tor/HTTPS jak w RDZA.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Komendy tylko cargo: zawsze delegowane do cargo.
pub const CARGO_COMMANDS: &[&str] = &[
    "add",
    "remove",
    "update",
    "search",
    "publish",
    "login",
    "logout",
    "init",
    "new",
    "bench",
    "fetch",
    "tree",
    "metadata",
    "doc",
    "fmt",
    "clippy",
    "run",
    "fix",
    "generate-lockfile",
    "locate-project",
    "pkgid",
    "report",
    "rustc",
    "rustdoc",
    "yank",
    "owner",
    "vendor",
    "verify-project",
];

/// Komendy wspólne cargo i deskryptora Cola.rdza.
pub const SHARED_COMMANDS: &[&str] = &["build", "check", "test", "clean", "install", "package"];

/// Flagi oznaczające intencję cargo przy komendzie wspólnej.
const CARGO_FLAGS: &[&str] = &[
    "--release",
    "--target",
    "--features",
    "--all-features",
    "--no-default-features",
    "-p",
    "--package",
    "--all",
    "--workspace",
    "--manifest-path",
    "--locked",
    "--offline",
    "--frozen",
    "--verbose",
    "-v",
    "-q",
    "--quiet",
    "--bin",
    "--lib",
    "--example",
    "--examples",
    "--tests",
    "--benches",
    "--all-targets",
    "--profile",
    "--timings",
    "--path",
    "--git",
    "--root",
    "--version",
    "--registry",
    "--index",
    "--branch",
    "--tag",
    "--rev",
    "--force",
    "--list",
    "--doc",
    "--message-format",
    "--color",
    "--config",
    "-Z",
    "--future-incompat",
    "--exclude",
    "--keep-going",
    "--no-deps",
    "--open",
    "--document-private-items",
];

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ProjectKind {
    pub descriptor: bool,
    pub cargo_toml: bool,
    pub makefile: bool,
    pub apk: bool,
}

impl ProjectKind {
    pub fn detect(root: &Path) -> Self {
        Self {
            descriptor: descriptor_path(root).is_some(),
            cargo_toml: root.join("Cargo.toml").is_file(),
            makefile: ["Makefile", "makefile", "GNUmakefile"]
                .iter()
                .any(|n| root.join(n).is_file()),
            apk: is_apk_project(root),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    Cargo(Vec<String>),
    Descriptor(String, Vec<String>),
    Make(Vec<String>),
    Apk(String, Vec<String>),
    Chimera(Vec<String>),
    Maltego(Vec<String>),
    Doctor(Vec<String>),
    Android(Vec<String>),
    Flash(Vec<String>),
    Serial(Vec<String>),
    Usb(Vec<String>),
    Watch(Vec<String>),
    Image(String, Vec<String>),
    Help(Option<String>),
    InstallAlias,
    Error(String),
}

fn is_var(arg: &str) -> bool {
    arg.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !name.chars().next().is_some_and(|c| c.is_ascii_digit())
    })
}

/// Argumenty przed `--`: po `--` idą do programu użytkownika
/// i nie mogą zmieniać routingu (np. `cola run -- --release`).
fn before_dashdash(args: &[String]) -> &[String] {
    match args.iter().position(|a| a == "--") {
        Some(pos) => &args[..pos],
        None => args,
    }
}

fn has_cargo_flag(args: &[String]) -> bool {
    before_dashdash(args).iter().any(|a| {
        CARGO_FLAGS.contains(&a.as_str())
            || CARGO_FLAGS.iter().any(|f| a.starts_with(&format!("{f}=")))
    })
}

/// Czysty routing komend cola: cargo / deskryptor / make / apk.
/// `args` bez -C/--dir (katalog wyciągnięty wcześniej).
/// `cola build --target android-arm64` -> cargo --target aarch64-linux-android.
/// Prawdziwe triple Rusta przechodzą bez zmian.
pub fn map_target_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--" {
            out.extend_from_slice(&args[i..]);
            break;
        }
        if args[i] == "--target" {
            if let Some(v) = args.get(i + 1) {
                if let Some(p) = crate::platform::Platform::parse(v) {
                    out.push("--target".into());
                    out.push(p.rust_triple().into());
                    i += 2;
                    continue;
                }
            }
        }
        if let Some(v) = args[i].strip_prefix("--target=") {
            if let Some(p) = crate::platform::Platform::parse(v) {
                out.push(format!("--target={}", p.rust_triple()));
                i += 1;
                continue;
            }
        }
        out.push(args[i].clone());
        i += 1;
    }
    out
}

pub fn route(args: &[String], project: ProjectKind) -> Route {
    if args.is_empty() {
        // Jak make bez celu: cel domyślny projektu.
        if project.descriptor {
            return Route::Descriptor("build".into(), Vec::new());
        }
        if project.makefile {
            return Route::Make(Vec::new());
        }
        if project.cargo_toml {
            return Route::Cargo(vec!["build".into()]);
        }
        return Route::Error(
            "cola: brak Cola.rdza, Makefile i Cargo.toml w katalogu (cola --help)".into(),
        );
    }
    let cmd = args[0].as_str();
    let rest = &args[1..];
    match cmd {
        "doctor" => return Route::Doctor(rest.to_vec()),
        "android" => return Route::Android(rest.to_vec()),
        "flash" => return Route::Flash(rest.to_vec()),
        "serial" => return Route::Serial(rest.to_vec()),
        "usb" => return Route::Usb(rest.to_vec()),
        "watch" => return Route::Watch(rest.to_vec()),
        "img" | "iso" => return Route::Image(cmd.to_string(), rest.to_vec()),
        "chimera" => return Route::Chimera(rest.to_vec()),
        "maltego" => return Route::Maltego(rest.to_vec()),
        "apk" => {
            let action = rest.first().map(String::as_str).unwrap_or("build");
            let extra = if rest.is_empty() {
                Vec::new()
            } else {
                rest[1..].to_vec()
            };
            return Route::Apk(action.to_string(), extra);
        }
        "--install-alias" => return Route::InstallAlias,
        "help" | "--help" | "-h" => {
            return match rest.first() {
                Some(topic)
                    if CARGO_COMMANDS.contains(&topic.as_str())
                        || SHARED_COMMANDS.contains(&topic.as_str()) =>
                {
                    Route::Cargo(vec!["help".into(), topic.clone()])
                }
                other => Route::Help(other.cloned()),
            };
        }
        _ => {}
    }
    // Make: -f plik, zmienne VAR=wartość, albo same cele przy Makefile.
    if cmd == "-f" || is_var(cmd) {
        return Route::Make(args.to_vec());
    }
    if before_dashdash(args).iter().any(|a| is_var(a)) && project.makefile && !project.cargo_toml {
        return Route::Make(args.to_vec());
    }
    if CARGO_COMMANDS.contains(&cmd) {
        if cmd == "publish"
            && !before_dashdash(rest)
                .iter()
                .any(|a| a == "--yes" || a == "--dry-run")
        {
            return Route::Error(
                "cola publish: publikacja jest nieodwracalna; dodaj --yes (albo --dry-run do próby)".into(),
            );
        }
        let mut cleaned: Vec<String> = Vec::with_capacity(args.len());
        let mut literal = false;
        for arg in args {
            if arg == "--" {
                literal = true;
            }
            // --yes to flaga cola, nie cargo: zdejmij ją tylko
            // sprzed `--`; po `--` należy do użytkownika.
            if arg == "--yes" && !literal {
                continue;
            }
            cleaned.push(arg.clone());
        }
        return Route::Cargo(cleaned);
    }
    if SHARED_COMMANDS.contains(&cmd) {
        if before_dashdash(rest).iter().any(|a| a == "--apk") {
            let action = match cmd {
                "build" => "build",
                "check" => "check",
                "install" => "install",
                other => {
                    return Route::Error(format!(
                        "cola {other} --apk: --apk działa z build|check|install"
                    ))
                }
            };
            let mut extra: Vec<String> = Vec::new();
            let mut literal = false;
            for arg in rest {
                if arg == "--" {
                    literal = true;
                }
                if arg == "--apk" && !literal {
                    continue;
                }
                extra.push(arg.clone());
            }
            return Route::Apk(action.into(), extra);
        }
        if has_cargo_flag(rest) {
            return Route::Cargo(args.to_vec());
        }
        if project.descriptor {
            return Route::Descriptor(cmd.to_string(), rest.to_vec());
        }
        if project.cargo_toml {
            return Route::Cargo(args.to_vec());
        }
        if project.makefile {
            return Route::Make(args.to_vec());
        }
        return Route::Cargo(args.to_vec());
    }
    if crate::descriptor::actions().contains(&cmd) {
        // deps/configure/rebuild: tylko deskryptor.
        return Route::Descriptor(cmd.to_string(), rest.to_vec());
    }
    if project.makefile {
        // Cel z Makefile, też kilka celów naraz jak w make.
        return Route::Make(args.to_vec());
    }
    // Nieznana komenda: zewnętrzna podkomenda cargo (cargo-<nazwa>).
    Route::Cargo(args.to_vec())
}

/// Wyciąga -C/--dir (też `-Cdir` i `--dir=dir`) z argumentów;
/// reszta bez zmian. Po `--` nic nie wyciągamy: `cola run -- -C x`
/// przekazuje `-C x` programowi. Brak wartości to błąd, nie ciche
/// przekazanie `-C` dalej do cargo/make.
fn split_root(args: &[String]) -> Result<(PathBuf, Vec<String>), String> {
    let mut root = PathBuf::from(".");
    let mut rest = Vec::new();
    let mut literal = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if literal {
            rest.push(arg.clone());
            i += 1;
            continue;
        }
        if arg == "--" {
            literal = true;
            rest.push(arg.clone());
            i += 1;
        } else if arg == "-C" || arg == "--dir" {
            let value = args
                .get(i + 1)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| format!("cola: {arg} requires a directory"))?;
            root = PathBuf::from(value);
            i += 2;
        } else if let Some(value) = arg.strip_prefix("--dir=") {
            if value.is_empty() {
                return Err("cola: --dir requires a directory".into());
            }
            root = PathBuf::from(value);
            i += 1;
        } else if arg.len() > 2 && arg.starts_with("-C") {
            root = PathBuf::from(&arg[2..]);
            i += 1;
        } else {
            rest.push(arg.clone());
            i += 1;
        }
    }
    Ok((root, rest))
}

fn find_tool(env_key: &str, name: &str) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(env_key) {
        return Some(PathBuf::from(path));
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            // Pomiń własny wrapper scripts/cargo, żeby nie zapętlić.
            if name == "cargo"
                && fs::read_to_string(&candidate)
                    .map(|t| t.contains("COLA_REAL_CARGO"))
                    .unwrap_or(false)
            {
                continue;
            }
            return Some(candidate);
        }
    }
    None
}

/// Komendy cargo, które nie są buildem: sandbox builda ich nie
/// obejmuje (run = uruchomienie aplikacji, login/publish = token).
const NON_BUILD_CARGO: &[&str] = &[
    "run", "login", "logout", "publish", "search", "owner", "yank",
];

/// Delegacja do narzędzia z tymi samymi argumentami; zwraca kod wyjścia.
/// Buildy (cargo build/test/..., make) idą przez wybrany sandbox
/// (--sandbox=full|limits|off, domyślnie limits); jawny --sandbox przy
/// komendzie nie-buildowej to błąd zamiast cichego ignorowania.
fn delegate(env_key: &str, name: &str, args: &[String], root: &Path) -> Result<i32, String> {
    let program = find_tool(env_key, name).ok_or_else(|| {
        format!(
            "cola: brak programu {name} w PATH; cola deleguje komendy {name} do prawdziwego {name} (zainstaluj {name} albo ustaw {env_key})"
        )
    })?;
    let explicit = std::env::var_os("RDZA_SANDBOX_CLI").is_some();
    let non_build = name == "cargo"
        && args
            .first()
            .is_some_and(|cmd| NON_BUILD_CARGO.contains(&cmd.as_str()));
    if non_build {
        if explicit {
            return Err(format!(
                "cola {}: --sandbox applies to builds and maintainer scripts, not to this command; refusing to silently ignore it",
                args.first().map(String::as_str).unwrap_or("")
            ));
        }
        let status = Command::new(&program)
            .args(args)
            .current_dir(root)
            .status()
            .map_err(|e| format!("cola: nie mogę uruchomić {}: {e}", program.display()))?;
        return Ok(status.code().unwrap_or(1));
    }
    let mode = crate::sandbox::resolve_mode(None)?;
    let spec =
        crate::sandbox::SandboxSpec::new(mode, root, Some(std::time::Duration::from_secs(3600)));
    let status = crate::sandbox::run(&spec, &program, args, root, &[], &format!("cola {name}"))?;
    Ok(status.code().unwrap_or(1))
}

pub const HELP_PL: &str = "\
COLA — backend budowania w miejscu cargo i make, rdzeń Rust

UŻYCIE:
  cola [KOMENDA] [OPCJE]
  cola                     cel domyślny (jak make): Cola.rdza, Makefile albo cargo build

KOMENDY CARGO (delegowane do prawdziwego cargo, te same argumenty):
  cola build [--release] [--target T] [--features F] [-p PAKIET]
  cola check | test | run [-- ARGUMENTY] | bench | doc | fmt | clippy
  cola add|remove <PAKIET> | update | search <TEKST> | tree | metadata
  cola init|new <NAZWA> | fetch | package | install --path .
  cola publish --yes       publikacja wymaga --yes (albo --dry-run)
  cola login|logout        token przez cargo
  cola help <KOMENDA>      pomoc cargo dla komendy

KOMENDY MAKE / DESKRYPTORA Cola.rdza:
  cola deps|configure|build|test|check|install|package|clean|rebuild
  cola <CEL> [CEL...]      cel z Makefile
  cola -C KATALOG | -f PLIK | -j N | VAR=wartość

APK W RUST (cargo-apk + adb z android-tools):
  cola apk build|check|install|run
  cola apk install [-s SERIAL] [--dry-run] [PLIK.apk]
  cola apk run [-s SERIAL] [--activity AKTYWNOŚĆ] [--dry-run]
  cola build --apk         skrót
  cola android tools|devices|install|shell|logcat|reboot|push|pull
  cola flash devices|info|PARTYCJA OBRAZ [--confirm SERIAL] [--dry-run]
  cola flash heimdall PARTYCJA OBRAZ|pit
  cola serial list|open [PORT] [BAUD]|plink HOST|--serial PORT
  cola usb [switch -v VID -p PID]  lsusb / usb_modeswitch
  Flash tylko własnego urządzenia, z potwierdzeniem serialem;
  unlock/FRP/erase odrzucane. Instalacja: rdza install android-tools

MODUŁY:
  cola doctor [--offline]  toolchain: rustc/cargo/rustfmt/clippy/
                           rustdoc/make/cc, targety, manifest/
                           workspace, SWAPSRV; kod 1 tylko przy FAIL
  cola chimera             Chimera CI z bloku chimera w Cola.rdza
  cola watch [--once] [--interval 500ms] [--command check|build|test]
                           [--path ŚCIEŻKA]... [-- ARGUMENTY]
                           obserwuje pliki projektu i ponawia komendę
                           po zmianie (cola watch --help)
  cola maltego export      encje i transformy Maltego
  cola img build KATALOG -o PLIK.img [--fs fat16|fat32|ext4]
                 [--size 64M] [--label NAZWA] [--partitioned]
                 [--bootable] [--bootloader PLIK]
  cola iso build KATALOG -o PLIK.iso [--label NAZWA] [--bootable]
                 [--boot-image PLIK] [--efi-image PLIK]
  cola img|iso verify|info PLIK [--sha256 SUMA]
                 obrazy FAT/ext4/ISO9660, El Torito, suma .sha256;
                 instalacja zawartości: rdza install ./PLIK.img
  cola --install-alias     jak postawić cola w miejscu cargo
  cola --sandbox=full|limits|off <KOMENDA>
                           sandbox builda (domyślnie limits; full =
                           namespace/seccomp, błąd gdy niedostępny,
                           nigdy cichy downgrade; off = jawnie bez)
  cola --version

Natywny projekt Cola.rdza (blok package/workspace) buduje COLA
native przez rustc: zależności path/workspace/swapsrv:nazwa@^1.2
(semver ze SWAPSRV) i crates.io, kilka wersji tego samego crate'a
w niezgodnych klasach semver naraz, dev-dependencies budowane
tylko dla test/bench, workspace members z -p/--workspace/--exclude,
cola doc z indeksem (--document-private-items, --open, --no-deps).
Priorytet poza native: flagi cargo idą do cargo; bez flag deskryptor,
Cargo.toml cargo, Makefile make.";

pub const HELP_EN: &str = "\
COLA — build backend standing in for cargo and make, Rust core

USAGE:
  cola [COMMAND] [OPTIONS]
  cola                     default target (like make)

CARGO COMMANDS (delegated to real cargo, identical arguments):
  cola build [--release] [--target T] [--features F] [-p PACKAGE]
  cola check | test | run [-- ARGS] | bench | doc | fmt | clippy
  cola add|remove <PACKAGE> | update | search | tree | metadata
  cola init|new <NAME> | fetch | package | install --path .
  cola publish --yes       publishing requires --yes (or --dry-run)
  cola login|logout        token via cargo
  cola help <COMMAND>      cargo help for the command

MAKE / Cola.rdza DESCRIPTOR COMMANDS:
  cola deps|configure|build|test|check|install|package|clean|rebuild
  cola <TARGET>...         Makefile target
  cola -C DIR | -f FILE | -j N | VAR=value

APK IN RUST (cargo-apk + adb from android-tools):
  cola apk build|check|install|run
  cola apk install [-s SERIAL] [--dry-run] [FILE.apk]
  cola apk run [-s SERIAL] [--activity ACTIVITY] [--dry-run]
  cola build --apk         shortcut
  cola android tools|devices|install|shell|logcat|reboot|push|pull
  cola flash devices|info|PARTITION IMAGE [--confirm SERIAL] [--dry-run]
  cola flash heimdall PARTITION IMAGE|pit
  cola serial list|open [PORT] [BAUD]|plink HOST|--serial PORT
  cola usb [switch -v VID -p PID]  lsusb / usb_modeswitch
  Flash own device only, serial confirmation; unlock/FRP/erase
  rejected. Install: rdza install android-tools

MODULES:
  cola doctor [--offline]  toolchain: rustc/cargo/rustfmt/clippy/
                           rustdoc/make/cc, targets, manifest/
                           workspace, SWAPSRV; exit 1 only on FAIL
  cola chimera             Chimera CI from the chimera block
  cola watch [--once] [--interval 500ms] [--command check|build|test]
                           [--path PATH]... [-- ARGS]
                           watch project files, re-run command on
                           change (cola watch --help)
  cola maltego export      Maltego entities and transforms
  cola img build DIR -o FILE.img [--fs fat16|fat32|ext4]
                 [--size 64M] [--label NAME] [--partitioned]
                 [--bootable] [--bootloader FILE]
  cola iso build DIR -o FILE.iso [--label NAME] [--bootable]
                 [--boot-image FILE] [--efi-image FILE]
  cola img|iso verify|info FILE [--sha256 SUM]
                 FAT/ext4/ISO9660 images, El Torito, .sha256 sum;
                 install contents: rdza install ./FILE.img
  cola --install-alias     put cola in place of cargo
  cola --sandbox=full|limits|off <COMMAND>
                           build sandbox (default limits; full =
                           namespaces/seccomp, error when unavailable,
                           never a silent downgrade; off = explicit)
  cola --version

A native Cola.rdza project (package/workspace block) builds via
COLA native on rustc: path/workspace/swapsrv:name@^1.2 deps (semver
from SWAPSRV) and crates.io deps, several versions of one crate in
incompatible semver classes at once, dev-dependencies built only
for test/bench, workspace members with -p/--workspace/--exclude,
cola doc with an index (--document-private-items, --open, --no-deps).
Outside native: cargo flags go to cargo; without flags descriptor,
Cargo.toml cargo, Makefile make.";

fn install_alias_text() -> String {
    "Postaw cola w miejscu cargo:\n\n\
     ZLOM / bash / sh:\n  alias cargo=cola\n\n\
     Albo wrapper scripts/cargo z tego repo w PATH przed prawdziwym cargo:\n  \
     cp Programs/rdza/scripts/cargo ~/.local/bin/cargo\n  \
     chmod +x ~/.local/bin/cargo\n\n\
     Wrapper sam znajduje prawdziwe cargo dalej w PATH i ustawia\n\
     COLA_REAL_CARGO, więc cola deleguje do niego bez zapętlenia.\n\
     COLA nie reimplementuje cargo/rustc — deleguje komendy cargo\n\
     do prawdziwego cargo z tymi samymi argumentami i kodem wyjścia."
        .to_string()
}

fn watch_english() -> bool {
    std::env::var("COLA_LANG").as_deref() == Ok("en")
        || std::env::var("LANG")
            .map(|l| l.starts_with("en"))
            .unwrap_or(false)
}

/// `cola watch [--once] [--interval CZAS] [--command KOMENDA]
/// [--path ŚCIEŻKA]... [-- ARGUMENTY]`: komenda cola (check/build/
/// test/run/clean) idzie przez ten sam routing co ręczne wywołanie
/// (native/deskryptor/cargo/make), komenda ze spacjami przez shell.
/// Zwraca kod ostatniego uruchomienia.
pub fn watch_command(root: &Path, args: &[String]) -> Result<i32, String> {
    if matches!(
        args.first().map(String::as_str),
        Some("--help" | "-h" | "help")
    ) {
        if watch_english() {
            println!("{}", crate::watch::WATCH_HELP_EN);
        } else {
            println!("{}", crate::watch::WATCH_HELP_PL);
        }
        return Ok(0);
    }
    let opts = crate::watch::parse_watch_args(args)?;
    if !root.is_dir() {
        return Err(format!("cola watch: {} is not a directory", root.display()));
    }
    // Walidacja ścieżek przed pierwszym uruchomieniem komendy:
    // literówka w --path ma być błędem od razu, nie po buildzie.
    crate::watch::snapshot(root, &opts.paths)?;
    if !opts.once {
        eprintln!(
            "[cola watch] watching {} (every {:?}), command: {}; Ctrl-C to stop",
            root.display(),
            opts.interval,
            opts.command
        );
    }
    let command = opts.command.clone();
    let extra = opts.extra_args.clone();
    let root_owned = root.to_path_buf();
    let mut runner = move || -> Result<i32, String> {
        if command.contains(char::is_whitespace) {
            // Komenda shella użytkownika, w katalogu projektu.
            #[cfg(windows)]
            let mut cmd = {
                let mut cmd = Command::new("cmd");
                cmd.args(["/C", &command]);
                cmd
            };
            #[cfg(not(windows))]
            let mut cmd = {
                let mut cmd = Command::new("sh");
                cmd.args(["-c", &command]);
                cmd
            };
            let status = cmd
                .args(&extra)
                .current_dir(&root_owned)
                .status()
                .map_err(|e| format!("cola watch: cannot run shell command: {e}"))?;
            return Ok(status.code().unwrap_or(1));
        }
        let mut nested = vec![
            "-C".to_string(),
            root_owned.to_string_lossy().into_owned(),
            command.clone(),
        ];
        nested.extend(extra.iter().cloned());
        cola_command(&nested)
    };
    crate::watch::run_watch(root, &opts, None, &mut runner)
}

/// Program `cola`: komendy cargo, make, deskryptora i modułów.
/// Zwraca kod wyjścia delegowanego narzędzia.
pub fn cola_command(args: &[String]) -> Result<i32, String> {
    let (sandbox_mode, args) = crate::sandbox::extract_flag(args)?;
    if let Some(mode) = sandbox_mode {
        std::env::set_var("RDZA_SANDBOX", mode.as_str());
        std::env::set_var("RDZA_SANDBOX_CLI", "1");
    }
    let (root, rest) = split_root(&args)?;
    let project = ProjectKind::detect(&root);
    // Konflikt języka: obcy entrypoint bez Cargo.toml — cola
    // build|run|test|check tłumaczy go na Rust automatycznie
    // (Translations) i kompiluje; run uruchamia binarkę.
    if !project.cargo_toml
        && matches!(
            rest.first().map(String::as_str),
            Some("build" | "run" | "test" | "check")
        )
        && !rest.iter().any(|a| a == "--apk")
    {
        if let Some(bin) = auto_translate_entrypoint(&root)? {
            if rest[0] == "run" {
                let run_args: Vec<String> = rest[1..]
                    .iter()
                    .skip_while(|a| *a != "--")
                    .skip(1)
                    .cloned()
                    .collect();
                let bin_abs = bin.canonicalize().unwrap_or_else(|_| bin.clone());
                let status = Command::new(&bin_abs)
                    .args(&run_args)
                    .current_dir(&root)
                    .status()
                    .map_err(|e| format!("cola run: {e}"))?;
                return Ok(status.code().unwrap_or(1));
            }
            if !project.descriptor {
                return Ok(0);
            }
        }
    }
    // Natywny builder: manifest .rdza z blokiem package buduje bez
    // cargo i bez Cargo.toml; --compat-cargo generuje Cargo.toml
    // i deleguje do cargo (legacy opt-in).
    if crate::native::is_native_project(&root)
        && (rest.is_empty()
            || matches!(
                rest.first().map(String::as_str),
                Some(
                    "build"
                        | "check"
                        | "test"
                        | "run"
                        | "clean"
                        | "doc"
                        | "fmt"
                        | "clippy"
                        | "bench"
                )
            ))
        && !rest.iter().any(|a| a == "--apk")
    {
        let (cmd, cmd_args): (&str, &[String]) = if rest.is_empty() {
            ("build", &[])
        } else {
            (&rest[0], &rest[1..])
        };
        let code = crate::native::native_command(&root, cmd, cmd_args)?;
        if code >= 0 {
            return Ok(code);
        }
        return delegate("COLA_REAL_CARGO", "cargo", &map_target_args(&rest), &root);
    }
    match route(&rest, project) {
        Route::Cargo(cargo_args) => delegate(
            "COLA_REAL_CARGO",
            "cargo",
            &map_target_args(&cargo_args),
            &root,
        ),
        Route::Make(make_args) => delegate("COLA_MAKE_BIN", "make", &make_args, &root),
        Route::Descriptor(action, extra) => {
            if matches!(action.as_str(), "build" | "test" | "check" | "rebuild") {
                auto_translate_entrypoint(&root)?;
            }
            run(&root, &action, &extra).map(|()| 0)
        }
        Route::Apk(action, extra) => {
            let mut apk_args = vec![action];
            apk_args.extend(extra);
            apk_command_root(&apk_args, &root).map(|()| 0)
        }
        Route::Doctor(extra) => crate::native::doctor_command(&root, &extra),
        Route::Android(extra) => crate::android_tools::android_command(&root, &extra),
        Route::Flash(extra) => crate::android_tools::flash_command(&root, &extra),
        Route::Serial(extra) => crate::android_tools::serial_command(&root, &extra),
        Route::Usb(extra) => crate::android_tools::usb_command(&root, &extra),
        Route::Watch(extra) => watch_command(&root, &extra),
        Route::Image(kind, extra) => crate::image::image_command(&kind, &extra, &root),
        Route::Chimera(extra) => {
            let mut a = extra;
            a.push("--dir".into());
            a.push(root.to_string_lossy().into_owned());
            chimera_command(&a).map(|()| 0)
        }
        Route::Maltego(extra) => maltego_command(&extra).map(|()| 0),
        Route::Help(topic) => {
            let english = std::env::var("COLA_LANG").as_deref() == Ok("en")
                || std::env::var("LANG")
                    .map(|l| l.starts_with("en"))
                    .unwrap_or(false);
            if matches!(topic.as_deref(), Some("img" | "iso")) {
                if english {
                    println!("{}", crate::image::IMAGE_HELP_EN);
                } else {
                    println!("{}", crate::image::IMAGE_HELP_PL);
                }
            } else if matches!(
                topic.as_deref(),
                Some("android" | "flash" | "serial" | "usb" | "apk")
            ) {
                if english {
                    println!("{}", crate::android_tools::ANDROID_HELP_EN);
                } else {
                    println!("{}", crate::android_tools::ANDROID_HELP_PL);
                }
            } else if topic.as_deref() == Some("watch") {
                if english {
                    println!("{}", crate::watch::WATCH_HELP_EN);
                } else {
                    println!("{}", crate::watch::WATCH_HELP_PL);
                }
            } else if english {
                println!("{HELP_EN}");
            } else {
                println!("{HELP_PL}");
            }
            Ok(0)
        }
        Route::InstallAlias => {
            println!("{}", install_alias_text());
            Ok(0)
        }
        Route::Error(e) => Err(e),
    }
}

/// Deskryptor COLA: Cola.rdza, legacy OdRdza.rdza tylko dla zgodności.
pub fn descriptor_path(root: &Path) -> Option<PathBuf> {
    crate::descriptor::descriptor_path(root)
}

pub fn run(root: &Path, action: &str, extra: &[String]) -> Result<(), String> {
    crate::descriptor::run(root, action, extra)
}

pub fn build(root: &Path, extra: &[String]) -> Result<(), String> {
    auto_translate_entrypoint(root)?;
    run(root, "build", extra)
}

pub fn clean(root: &Path) -> Result<(), String> {
    run(root, "clean", &[])
}

fn dir_arg(args: &[String]) -> PathBuf {
    split_root(args)
        .map(|(root, _)| root)
        .unwrap_or_else(|_| PathBuf::from("."))
}

/// Entrypoint w obcym języku (main.py, main.rb, ...) tłumaczy na Rust
/// i kompiluje do target/release/<nazwa-katalogu>. Brak entrypointa
/// albo RDZA_NO_AUTOTRANSLATE=1 oznacza brak działania.
pub fn auto_translate_entrypoint(root: &Path) -> Result<Option<PathBuf>, String> {
    const ENTRYPOINTS: &[&str] = &[
        "main.mould",
        "app.mould",
        "main.py",
        "app.py",
        "main.rb",
        "main.js",
        "main.mjs",
        "main.kt",
        "main.kts",
        "main.c",
        "main.cpp",
        "main.cc",
    ];
    for name in ENTRYPOINTS {
        let entry = root.join(name);
        if entry.is_file() {
            if crate::auto_translate::is_mould("rust", Some(&entry)) {
                let bin = root
                    .canonicalize()
                    .ok()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .unwrap_or_else(|| "app".to_string());
                return crate::auto_translate::translate_and_build_mould(root, &entry, &bin)
                    .map(Some);
            }
            if let Some(lang) =
                crate::auto_translate::needs_translation_for_file("rust", Some(&entry), &entry)
            {
                let bin = root
                    .canonicalize()
                    .ok()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .unwrap_or_else(|| "app".to_string());
                return crate::auto_translate::translate_and_build(root, &entry, lang, &bin)
                    .map(Some);
            }
            return Ok(None);
        }
    }
    Ok(None)
}

// --- APK (cargo-apk) ---

/// Projekt APK: Cargo.toml z sekcją [package.metadata.android].
pub fn is_apk_project(root: &Path) -> bool {
    fs::read_to_string(root.join("Cargo.toml"))
        .map(|text| text.contains("package.metadata.android"))
        .unwrap_or(false)
}

fn run_tool(program: &str, args: &[&str], root: &Path) -> Result<(), String> {
    let owned: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    eprintln!(
        "[cola:apk] {program} {}",
        crate::sandbox::redact_args(&owned).join(" ")
    );
    let mode = crate::sandbox::resolve_mode(None)?;
    let spec =
        crate::sandbox::SandboxSpec::new(mode, root, Some(std::time::Duration::from_secs(3600)));
    let status = crate::sandbox::run(&spec, Path::new(program), &owned, root, &[], program)
        .map_err(|e| format!("{e} (zainstaluj: cargo install cargo-apk, Android SDK/NDK)"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} {} failed with {status}", args.join(" ")))
    }
}

fn find_apk(root: &Path) -> Option<PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        if depth == 0 {
            return;
        }
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, depth - 1, out);
                } else if path.extension().is_some_and(|e| e == "apk") {
                    out.push(path);
                }
            }
        }
    }
    let mut found = Vec::new();
    walk(&root.join("target"), 6, &mut found);
    found.sort();
    found.pop()
}

/// `cola apk build|check|install|run [--dir KATALOG]`
pub fn apk_command(args: &[String]) -> Result<(), String> {
    let (root, rest) = split_root(args)?;
    apk_command_root(&rest, &root)
}

pub fn apk_command_root(args: &[String], root: &Path) -> Result<(), String> {
    let action = args.first().map(String::as_str).unwrap_or("build");
    // install/run: opcje android-tools (-s/--serial, --dry-run,
    // --activity, opcjonalny gotowy .apk) zdejmujemy przed cargo-apk.
    if matches!(action, "install" | "run") {
        let raw = &args[1..];
        let mut activity: Option<String> = None;
        let mut filtered: Vec<String> = Vec::new();
        let mut i = 0;
        while i < raw.len() {
            if raw[i] == "--activity" {
                activity = Some(
                    raw.get(i + 1)
                        .ok_or("cola apk run: --activity wymaga wartości")?
                        .clone(),
                );
                i += 2;
            } else if let Some(v) = raw[i].strip_prefix("--activity=") {
                activity = Some(v.to_string());
                i += 1;
            } else {
                filtered.push(raw[i].clone());
                i += 1;
            }
        }
        let opts = crate::android_tools::parse_opts(&filtered)?;
        // Gotowy .apk jako pierwszy argument pozycyjny: bez builda.
        let given_apk = opts
            .rest
            .first()
            .filter(|a| a.ends_with(".apk"))
            .map(PathBuf::from);
        let apk = match &given_apk {
            Some(apk) => {
                if !root.join(apk).is_file() && !apk.is_file() {
                    return Err(format!("cola apk {action}: brak pliku {}", apk.display()));
                }
                apk.clone()
            }
            None => {
                if !is_apk_project(root) {
                    return Err(
                        "cola apk: brak sekcji [package.metadata.android] w Cargo.toml                          (patrz examples/cola-apk) albo podaj gotowy PLIK.apk"
                            .into(),
                    );
                }
                if opts.dry_run {
                    println!("[cola:apk] cargo apk build --release (dry-run)");
                    root.join("target/release/apk/app.apk")
                } else {
                    run_tool("cargo", &["apk", "build", "--release"], root)?;
                    find_apk(root)
                        .ok_or("cola apk: nie znaleziono pliku .apk w target/ po buildzie")?
                }
            }
        };
        let code = crate::android_tools::adb_install(root, &apk, &opts)?;
        if code != 0 {
            return Err(format!(
                "cola apk {action}: adb install zakończył się kodem {code}"
            ));
        }
        if action == "run" {
            let activity = activity
                .or_else(|| crate::android_tools::apk_activity(root))
                .ok_or(
                    "cola apk run: nie znam aktywności; podaj --activity pakiet/.MainActivity",
                )?;
            let code = crate::android_tools::adb_start(root, &activity, &opts)?;
            if code != 0 {
                return Err(format!("cola apk run: adb shell am start kod {code}"));
            }
        }
        return Ok(());
    }
    let extra: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    if !is_apk_project(root) {
        return Err(
            "cola apk: brak sekcji [package.metadata.android] w Cargo.toml (patrz examples/cola-apk)"
                .into(),
        );
    }
    let with_extra = |base: &[&str]| -> Vec<String> {
        let mut v: Vec<String> = base.iter().map(|s| s.to_string()).collect();
        v.extend(extra.iter().map(|s| s.to_string()));
        v
    };
    let run = |program: &str, args: Vec<String>| {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        run_tool(program, &refs, root)
    };
    match action {
        "build" => run("cargo", with_extra(&["apk", "build", "--release"])),
        "check" => run("cargo", with_extra(&["apk", "check"])),
        other => Err(format!(
            "usage: cola apk <build|check|install|run> [--dir KATALOG] (nieznana akcja: {other})"
        )),
    }
}

// --- Chimera CI ---

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ChimeraPipeline {
    pub stages: Vec<String>,
    pub artifacts: Vec<String>,
    pub targets: Vec<String>,
}

/// Parsuje blok `chimera { stages = [...] artifacts = [...] targets = [...] }`
/// z deskryptora Cola.rdza. Brak bloku = domyślny pipeline.
pub fn parse_chimera(source: &str) -> Result<ChimeraPipeline, String> {
    let document = crate::format::parse(source).map_err(|e| e.to_string())?;
    let Some(block) = document.block("chimera") else {
        return Ok(ChimeraPipeline {
            stages: vec!["build".into(), "test".into(), "package".into()],
            artifacts: Vec::new(),
            targets: Vec::new(),
        });
    };
    let pipeline = ChimeraPipeline {
        stages: block
            .get_string_list("stages")
            .unwrap_or_else(|| vec!["build".into(), "test".into()]),
        artifacts: block.get_string_list("artifacts").unwrap_or_default(),
        targets: block.get_string_list("targets").unwrap_or_default(),
    };
    validate_chimera(&pipeline)?;
    Ok(pipeline)
}

fn validate_chimera(pipeline: &ChimeraPipeline) -> Result<(), String> {
    // Etapy to wyłącznie akcje deskryptora; pusta lista etapów
    // nie może raportować sukcesu bez wykonania czegokolwiek.
    if pipeline.stages.is_empty() || pipeline.stages.len() > 64 {
        return Err("cola chimera: stages must contain 1..=64 stages".into());
    }
    for stage in &pipeline.stages {
        if !crate::descriptor::actions().contains(&stage.as_str()) {
            return Err(format!(
                "cola chimera: unknown stage {stage:?} (available: {})",
                crate::descriptor::actions().join(", ")
            ));
        }
    }
    if pipeline.artifacts.len() > 1024 || pipeline.targets.len() > 64 {
        return Err("cola chimera: too many artifacts/targets".into());
    }
    for artifact in &pipeline.artifacts {
        // Artefakt musi być ścieżką względną wewnątrz projektu:
        // wcześniej artifacts = ["/etc/passwd"] albo ["../../.ssh/id"]
        // kopiowało dowolny plik do target/chimera.
        let path = Path::new(artifact);
        if artifact.is_empty()
            || artifact.len() > 512
            || path.is_absolute()
            || !path.components().all(|c| {
                matches!(
                    c,
                    std::path::Component::Normal(_) | std::path::Component::CurDir
                )
            })
        {
            return Err(format!(
                "cola chimera: artifact must stay inside the project: {artifact:?}"
            ));
        }
    }
    for target in &pipeline.targets {
        if target.is_empty()
            || target.len() > 64
            || !target
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(format!("cola chimera: invalid target {target:?}"));
        }
    }
    Ok(())
}

/// `cola chimera [--dir KATALOG]`: wykonuje etapy pipeline'u jako akcje
/// deskryptora, kopiuje artefakty do target/chimera/ i pisze raport.
pub fn chimera_command(args: &[String]) -> Result<(), String> {
    // Tylko --dir/-C KATALOG; nieznane argumenty to błąd, nie cisza.
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dir" | "-C" => i += 2,
            a if a.starts_with("--dir=") => i += 1,
            other => return Err(format!("cola chimera: unknown argument {other:?}")),
        }
    }
    let root = dir_arg(args);
    let descriptor =
        descriptor_path(&root).ok_or("cola chimera: brak deskryptora Cola.rdza w projekcie")?;
    if fs::metadata(&descriptor)
        .map(|m| m.len() > 1024 * 1024)
        .unwrap_or(false)
    {
        return Err("cola chimera: descriptor exceeds the 1 MiB limit".into());
    }
    let source = fs::read_to_string(&descriptor).map_err(|e| e.to_string())?;
    let pipeline = parse_chimera(&source)?;
    let root_real = fs::canonicalize(&root).map_err(|e| e.to_string())?;
    let out_dir = root.join("target").join("chimera");
    fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    if out_dir
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("cola chimera: target/chimera is a symlink; refusing".into());
    }
    let mut report = String::from("Chimera CI report\n");
    if !pipeline.targets.is_empty() {
        report.push_str(&format!("targets: {}\n", pipeline.targets.join(", ")));
    }
    for stage in &pipeline.stages {
        eprintln!("[chimera] stage {stage}");
        match run(&root, stage, &[]) {
            Ok(()) => report.push_str(&format!("stage {stage}: ok\n")),
            Err(e) => {
                report.push_str(&format!("stage {stage}: FAILED: {e}\n"));
                let _ = crate::native::write_atomic_path(
                    &out_dir.join("report.txt"),
                    report.as_bytes(),
                );
                return Err(format!("chimera stage {stage} failed: {e}"));
            }
        }
    }
    let mut copied_names: std::collections::BTreeSet<String> = Default::default();
    for artifact in &pipeline.artifacts {
        let from = root.join(artifact);
        // Symlink artefaktu też nie może wyjść poza projekt.
        let real = fs::canonicalize(&from).ok();
        match real {
            Some(real) if real.starts_with(&root_real) && real.is_file() => {
                let name = real
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "artifact".into());
                if name == "report.txt" || !copied_names.insert(name.clone()) {
                    return Err(format!("cola chimera: artifact name collision: {name}"));
                }
                if fs::metadata(&real)
                    .map(|m| m.len() > 512 * 1024 * 1024)
                    .unwrap_or(false)
                {
                    return Err(format!(
                        "cola chimera: artifact {artifact} exceeds the 512 MiB limit"
                    ));
                }
                // Kopiowanie przez tmp+rename: symlink w miejscu
                // docelowym nie przekierowuje zapisu.
                let data = fs::read(&real).map_err(|e| e.to_string())?;
                crate::native::write_atomic_path(&out_dir.join(&name), &data)?;
                report.push_str(&format!("artifact {artifact}: copied\n"));
            }
            Some(_) => {
                return Err(format!(
                    "cola chimera: artifact escapes the project: {artifact}"
                ));
            }
            None => report.push_str(&format!("artifact {artifact}: missing\n")),
        }
    }
    crate::native::write_atomic_path(&out_dir.join("report.txt"), report.as_bytes())?;
    print!("{report}");
    println!("chimera: artefakty i raport w {}", out_dir.display());
    Ok(())
}

// --- Maltego ---

/// Encje i transformy Maltego dla grafu pakietów: pakiet, zależność,
/// repozytorium, klucz. Format tekstowy zgodny z eksportem encji
/// Maltego (CSV) plus lista transformów; bez zależności od Maltego.
/// Węzeł grafu pakietów do eksportu Maltego.
#[derive(Debug, Clone)]
pub struct PkgNode {
    pub name: String,
    pub version: String,
    pub manual: bool,
    pub depends: Vec<String>,
    pub provides: Vec<String>,
}

fn spec_name(spec: &str) -> String {
    spec.split(|c: char| {
        c.is_whitespace() || c == '@' || c == '(' || c == '<' || c == '>' || c == '='
    })
    .next()
    .unwrap_or(spec)
    .trim()
    .to_string()
}

/// Zainstalowane pakiety z bazy statusu RDZA (~/.rdza/status.rdza,
/// albo $RDZA_HOME/status.rdza). Brak pliku = pusta lista.
pub fn installed_nodes() -> Vec<PkgNode> {
    let home = std::env::var_os("RDZA_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(|p| PathBuf::from(p).join(".rdza"))
        });
    let Some(home) = home else { return Vec::new() };
    let status = home.join("status.rdza");
    if fs::metadata(&status)
        .map(|m| m.len() > 16 * 1024 * 1024)
        .unwrap_or(false)
    {
        return Vec::new();
    }
    let Ok(text) = fs::read_to_string(&status) else {
        return Vec::new();
    };
    let Ok(doc) = crate::format::parse(&text) else {
        return Vec::new();
    };
    doc.blocks_named("package")
        .filter(|b| b.get_str("state").unwrap_or("installed") == "installed")
        .map(|b| PkgNode {
            name: b.get_str("name").unwrap_or_default().to_string(),
            version: b.get_str("version").unwrap_or_default().to_string(),
            manual: b.get_bool("manual").unwrap_or(true),
            depends: b
                .get_string_list("depends")
                .unwrap_or_default()
                .iter()
                .map(|d| spec_name(d))
                .collect(),
            provides: b
                .get_string_list("provides")
                .unwrap_or_default()
                .iter()
                .map(|d| spec_name(d))
                .collect(),
        })
        .filter(|n| !n.name.is_empty())
        .collect()
}

/// Pole CSV (RFC 4180) z neutralizacją formuł arkuszowych:
/// nazwa pakietu z przecinkiem/nową linią nie może wstrzyknąć
/// dodatkowych encji, a `=cmd` nie może stać się formułą.
fn csv_field(value: &str) -> String {
    let value = value.replace(['\r', '\n'], " ");
    let value = if value.starts_with(['=', '+', '-', '@', '\t']) {
        format!("'{value}")
    } else {
        value
    };
    if value.contains([',', '"']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value
    }
}

pub fn maltego_export(nodes: &[PkgNode]) -> String {
    let mut out = String::from("# Maltego entities (rdza.COLA)\n");
    out.push_str("Type,Value,Notes\n");
    for node in nodes {
        out.push_str(&format!(
            "rdza.Package,{},{}\n",
            csv_field(&format!("{}@{}", node.name, node.version)),
            csv_field(&format!("manual={}", node.manual))
        ));
        for dep in &node.depends {
            out.push_str(&format!(
                "rdza.Dependency,{},{}\n",
                csv_field(dep),
                csv_field(&format!("required by {}", node.name))
            ));
        }
        for provided in &node.provides {
            out.push_str(&format!(
                "rdza.VirtualPackage,{},{}\n",
                csv_field(provided),
                csv_field(&format!("provided by {}", node.name))
            ));
        }
    }
    out.push_str("# Transforms\n");
    out.push_str("rdza.Package -> rdza.Dependency (depends)\n");
    out.push_str("rdza.Dependency -> rdza.Package (provider)\n");
    out.push_str("rdza.Package -> rdza.VirtualPackage (provides)\n");
    out.push_str("rdza.Repository -> rdza.Package (index)\n");
    out.push_str("rdza.Key -> rdza.Repository (signs index)\n");
    out
}

/// `cola maltego export [-o PLIK]`
pub fn maltego_command(args: &[String]) -> Result<(), String> {
    if args.first().map(String::as_str) != Some("export") {
        return Err("usage: cola maltego export [-o PLIK]".into());
    }
    let rest = &args[1..];
    let output = match rest {
        [] => None,
        [flag, path] if flag == "-o" => Some(path.clone()),
        _ => return Err("usage: cola maltego export [-o PLIK]".into()),
    };
    let nodes = installed_nodes();
    let text = maltego_export(&nodes);
    if let Some(path) = output {
        crate::native::write_atomic_path(Path::new(&path), text.as_bytes())?;
        println!("maltego: zapisano {path} ({} pakietów)", nodes.len());
    } else {
        print!("{text}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chimera_pipeline_parses_descriptor_block() {
        let pipeline = parse_chimera(
            "build { step { program = \"cargo\" } }\n\
             chimera {\n stages = [\"build\", \"test\"]\n artifacts = [\"target/release/app\"]\n targets = [\"aarch64\"]\n }",
        )
        .unwrap();
        assert_eq!(pipeline.stages, ["build", "test"]);
        assert_eq!(pipeline.artifacts, ["target/release/app"]);
        assert_eq!(pipeline.targets, ["aarch64"]);
    }

    #[test]
    fn chimera_default_pipeline_without_block() {
        let pipeline = parse_chimera("build { step { program = \"cargo\" } }").unwrap();
        assert_eq!(pipeline.stages, ["build", "test", "package"]);
    }

    #[test]
    fn chimera_rejects_traversal_and_unknown_stage() {
        for source in [
            "chimera {\n stages = [\"build\"]\n artifacts = [\"../../.ssh/id_ed25519\"]\n }",
            "chimera {\n stages = [\"build\"]\n artifacts = [\"/etc/passwd\"]\n }",
            "chimera {\n stages = [\"rm-rf\"]\n }",
            "chimera {\n stages = []\n }",
        ] {
            assert!(parse_chimera(source).is_err(), "{source}");
        }
        assert!(parse_chimera(
            "chimera {\n stages = [\"build\"]\n artifacts = [\"target/release/app\"]\n }"
        )
        .is_ok());
        assert!(chimera_command(&["--bogus".into()]).is_err());
    }

    #[test]
    fn maltego_export_escapes_csv_and_formula_injection() {
        let nodes = vec![PkgNode {
            name: "evil,rdza.Key\ninjected".into(),
            version: "=cmd".into(),
            manual: true,
            depends: vec!["=2+2".into(), "a\"b".into()],
            provides: vec![],
        }];
        let text = maltego_export(&nodes);
        assert!(!text.contains("\ninjected"), "{text}");
        assert!(text.contains("\"evil,rdza.Key injected@=cmd\""), "{text}");
        assert!(text.contains("'=2+2"), "{text}");
        assert!(text.contains("\"a\"\"b\""), "{text}");
        assert!(maltego_command(&["export".into(), "--bogus".into()]).is_err());
    }

    #[test]
    fn maltego_export_has_entities_and_transforms() {
        let nodes = vec![PkgNode {
            name: "app".into(),
            version: "1.0.0".into(),
            manual: true,
            depends: vec!["lib".into()],
            provides: vec!["virt".into()],
        }];
        let text = maltego_export(&nodes);
        assert!(text.contains("rdza.Package,app@1.0.0"));
        assert!(text.contains("rdza.Dependency,lib"));
        assert!(text.contains("rdza.VirtualPackage,virt"));
        assert!(text.contains("Transforms"));
    }

    #[test]
    fn apk_project_detected_by_android_metadata() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!is_apk_project(dir.path()));
        fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"app\"\n[package.metadata.android]\npackage = \"pl.example.app\"\n",
        )
        .unwrap();
        assert!(is_apk_project(dir.path()));
    }
    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }
    fn proj(descriptor: bool, cargo: bool, make: bool) -> ProjectKind {
        ProjectKind {
            descriptor,
            cargo_toml: cargo,
            makefile: make,
            apk: false,
        }
    }

    #[test]
    fn cargo_commands_delegate_identical_args() {
        assert_eq!(
            route(
                &args(&["add", "serde", "--features", "derive"]),
                proj(false, true, false)
            ),
            Route::Cargo(args(&["add", "serde", "--features", "derive"]))
        );
        assert_eq!(
            route(&args(&["run", "--", "--help"]), proj(true, true, false)),
            Route::Cargo(args(&["run", "--", "--help"]))
        );
        assert_eq!(
            route(&args(&["fmt", "--check"]), proj(false, false, false)),
            Route::Cargo(args(&["fmt", "--check"]))
        );
    }

    #[test]
    fn shared_command_priority_flags_descriptor_cargo_make() {
        // Flagi cargo wygrywają nawet z deskryptorem.
        assert_eq!(
            route(&args(&["build", "--release"]), proj(true, true, false)),
            Route::Cargo(args(&["build", "--release"]))
        );
        assert_eq!(
            route(&args(&["test", "-p", "rdza"]), proj(true, true, false)),
            Route::Cargo(args(&["test", "-p", "rdza"]))
        );
        // Bez flag: deskryptor, potem Cargo.toml, potem Makefile.
        assert_eq!(
            route(&args(&["build"]), proj(true, true, true)),
            Route::Descriptor("build".into(), Vec::new())
        );
        assert_eq!(
            route(&args(&["build"]), proj(false, true, true)),
            Route::Cargo(args(&["build"]))
        );
        assert_eq!(
            route(&args(&["build"]), proj(false, false, true)),
            Route::Make(args(&["build"]))
        );
    }

    #[test]
    fn make_style_targets_vars_and_default() {
        assert_eq!(
            route(&args(&[]), proj(false, false, true)),
            Route::Make(Vec::new())
        );
        assert_eq!(
            route(&args(&["all", "install"]), proj(false, false, true)),
            Route::Make(args(&["all", "install"]))
        );
        assert_eq!(
            route(
                &args(&["-j4", "all", "PREFIX=/tmp/x"]),
                proj(false, false, true)
            ),
            Route::Make(args(&["-j4", "all", "PREFIX=/tmp/x"]))
        );
        assert_eq!(
            route(
                &args(&["-f", "Makefile.alt", "all"]),
                proj(false, true, false)
            ),
            Route::Make(args(&["-f", "Makefile.alt", "all"]))
        );
        assert_eq!(
            route(&args(&[]), proj(true, true, true)),
            Route::Descriptor("build".into(), Vec::new())
        );
        assert_eq!(
            route(&args(&[]), proj(false, true, false)),
            Route::Cargo(args(&["build"]))
        );
    }

    #[test]
    fn publish_guard_and_apk_shortcut() {
        assert!(matches!(
            route(&args(&["publish"]), proj(false, true, false)),
            Route::Error(_)
        ));
        assert_eq!(
            route(&args(&["publish", "--yes"]), proj(false, true, false)),
            Route::Cargo(args(&["publish"]))
        );
        assert_eq!(
            route(&args(&["publish", "--dry-run"]), proj(false, true, false)),
            Route::Cargo(args(&["publish", "--dry-run"]))
        );
        assert_eq!(
            route(&args(&["build", "--apk"]), proj(false, true, false)),
            Route::Apk("build".into(), Vec::new())
        );
        assert_eq!(
            route(&args(&["apk", "run"]), proj(false, true, false)),
            Route::Apk("run".into(), Vec::new())
        );
    }

    #[test]
    fn doctor_route() {
        assert_eq!(
            route(&args(&["doctor", "--offline"]), proj(false, false, false)),
            Route::Doctor(args(&["--offline"]))
        );
        assert!(HELP_PL.contains("cola doctor") && HELP_EN.contains("cola doctor"));
    }

    #[test]
    fn watch_route_and_help() {
        assert_eq!(
            route(&args(&["watch", "--once"]), proj(false, true, false)),
            Route::Watch(args(&["--once"]))
        );
        assert_eq!(
            route(&args(&["help", "watch"]), proj(false, true, false)),
            Route::Help(Some("watch".into()))
        );
        assert!(HELP_PL.contains("cola watch") && HELP_EN.contains("cola watch"));
        assert!(crate::watch::WATCH_HELP_PL.contains("--once"));
        assert!(crate::watch::WATCH_HELP_EN.contains("--interval"));
    }

    #[test]
    fn split_root_stops_at_dashdash() {
        // Regresja: `cola run -- -C x` gubiło argumenty programu.
        let (root, rest) = split_root(&args(&["run", "--", "-C", "x"])).unwrap();
        assert_eq!(root, PathBuf::from("."));
        assert_eq!(rest, args(&["run", "--", "-C", "x"]));
        let (root, rest) = split_root(&args(&["-C", "proj", "build"])).unwrap();
        assert_eq!(root, PathBuf::from("proj"));
        assert_eq!(rest, args(&["build"]));
        let (root, _) = split_root(&args(&["--dir=proj", "check"])).unwrap();
        assert_eq!(root, PathBuf::from("proj"));
        let (root, _) = split_root(&args(&["-Cproj", "check"])).unwrap();
        assert_eq!(root, PathBuf::from("proj"));
        assert!(split_root(&args(&["build", "-C"])).is_err());
        assert!(split_root(&args(&["--dir="])).is_err());
    }

    #[test]
    fn dashdash_args_do_not_change_routing() {
        // --yes po -- nie jest zgodą na publikację.
        assert!(matches!(
            route(&args(&["publish", "--", "--yes"]), proj(false, true, false)),
            Route::Error(_)
        ));
        // VAR=wartość po -- nie robi z komendy celu make.
        assert_eq!(
            route(&args(&["run", "--", "FOO=bar"]), proj(false, false, true)),
            Route::Cargo(args(&["run", "--", "FOO=bar"]))
        );
        // --target po -- należy do programu, nie do cola.
        assert_eq!(
            map_target_args(&args(&["run", "--", "--target", "termux"])),
            args(&["run", "--", "--target", "termux"])
        );
    }

    #[test]
    fn help_topic_and_unknown_external_cargo() {
        assert_eq!(
            route(&args(&["help", "build"]), proj(false, true, false)),
            Route::Cargo(args(&["help", "build"]))
        );
        assert_eq!(
            route(&args(&["help"]), proj(false, true, false)),
            Route::Help(None)
        );
        assert_eq!(
            route(&args(&["expand"]), proj(false, true, false)),
            Route::Cargo(args(&["expand"]))
        );
        assert_eq!(
            route(&args(&["deps"]), proj(true, false, false)),
            Route::Descriptor("deps".into(), Vec::new())
        );
    }

    #[test]
    fn android_flash_serial_usb_routes() {
        let p = proj(false, false, false);
        assert_eq!(
            route(&args(&["flash", "boot", "boot.img", "--dry-run"]), p),
            Route::Flash(args(&["boot", "boot.img", "--dry-run"]))
        );
        assert_eq!(
            route(&args(&["android", "devices"]), p),
            Route::Android(args(&["devices"]))
        );
        assert_eq!(
            route(&args(&["serial", "list"]), p),
            Route::Serial(args(&["list"]))
        );
        assert_eq!(
            route(&args(&["usb", "switch", "-v", "12d1"]), p),
            Route::Usb(args(&["switch", "-v", "12d1"]))
        );
        assert!(HELP_PL.contains("cola flash") && HELP_EN.contains("cola flash"));
        assert!(HELP_PL.contains("cola serial") && HELP_EN.contains("cola serial"));
    }
}
