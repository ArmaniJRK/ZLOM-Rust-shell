//! ZLOM-DEV — centrum deweloperskie ZLOM: git, build/test/check/
//! fmt/clippy przez COLA (albo cargo), RDZA, doctor projektu.
//! Rdzeń Rust + rdzeń MOULD obok (`mould_core`, wzorzec swapsrv).
//!
//! Bezpieczeństwo: push i rdza install tylko z jawnym `--yes`,
//! destrukcyjne komendy git (reset/clean/checkout/restore/rebase/
//! merge/stash/...) nie są wystawiane w ogóle.

pub mod mould_core;
pub mod swapsrv_autostart;
pub mod project;
pub mod runner;

use project::Project;
use runner::ToolResult;
use std::path::PathBuf;
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const HELP: &str = "\
ZLOM-DEV — centrum deweloperskie (git + Rust/COLA + RDZA + MOULD)

UŻYCIE:
  zlom-dev [--json] [--dir KATALOG] <KOMENDA> [OPCJE]
  zlom-dev -h|--help        ta pomoc
  zlom-dev -V|--version     wersja

PROJEKT:
  info                      wykryj projekt (Cargo.toml/Cargo.rdza/Cola.rdza)
  doctor                    diagnostyka projektu i narzędzi

GIT (bezpieczne wrappery, bez destrukcyjnych komend):
  git status                status --short --branch
  git log [-n N] [--graph]  log --oneline (domyślnie 20)
  git branch [NAZWA]        lista gałęzi albo utwórz NAZWĘ
  git diff [--staged]       diff (opcjonalnie --cached)
  git add <ŚCIEŻKA...>      add -- <ścieżki> (bez flag)
  git commit -m WIADOMOŚĆ   commit (bez --amend)
  git pull [REMOTE [GAŁĄŹ]] pull --ff-only
  git push --yes [REMOTE [GAŁĄŹ]]
                            push TYLKO z jawnym --yes; bez niego
                            nic nie jest wysyłane. Bez --force.

RUST (cola, gdy dostępna, inaczej cargo; argumenty dalej jak są):
  build|test|check|fmt|clippy [ARGUMENTY...]

RDZA:
  rdza search <TEKST...>    rdza search
  rdza info <PAKIET>        rdza info (alias: show)
  rdza install --yes <PAKIET...>
                            instalacja tylko z --yes (rdza -y)
  rdza doctor|list          rdza doctor / rdza list

COLA (jawnie, bez cichego fallbacku do cargo):
  cola build|test|check|clean|package|rebuild [ARGUMENTY...]
  cola apk [build|check|install|run] [ARGUMENTY...]
  cola img|iso build|verify|info [ARGUMENTY...]
  cola doctor [ARGUMENTY...]

MOULD (rdzeń MOULD obok rdzenia Rust):
  mould check|info|emit|run <PLIK.mould>
  mould translate <JĘZYK> <PLIK.mould>

OPCJE GLOBALNE:
  --json                    wynik jako JSON (info/doctor/git/rdza/
                            cola/build/.../mould info)
  --dir KATALOG, -C KATALOG katalog projektu (domyślnie bieżący;
                            projekt wykrywany też w katalogach wyżej)

ŚRODOWISKO:
  ZLOM_DEV_GIT/COLA/CARGO/RDZA   ścieżka narzędzia; pusta wartość
                                 wyłącza narzędzie (np. wymusza cargo)

Kody wyjścia: 0 ok, 1 błąd narzędzia/doctor FAIL, 2 błąd użycia
albo odmowa bezpieczeństwa (push/install bez --yes).
";

// ---------- JSON ----------

pub fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn jstr(s: &str) -> String {
    format!("\"{}\"", escape_json(s))
}
fn jopt(s: &Option<String>) -> String {
    s.as_deref().map(jstr).unwrap_or_else(|| "null".into())
}
fn jarr(items: &[String]) -> String {
    let inner: Vec<String> = items.iter().map(|i| jstr(i)).collect();
    format!("[{}]", inner.join(","))
}

pub fn project_json(p: &Project) -> String {
    let manifests: Vec<String> = p
        .manifests
        .iter()
        .map(|m| {
            format!(
                "{{\"file\":{},\"name\":{},\"version\":{},\"workspace\":{}}}",
                jstr(&m.file),
                jopt(&m.name),
                jopt(&m.version),
                m.workspace
            )
        })
        .collect();
    format!(
        "{{\"root\":{},\"kind\":{},\"name\":{},\"version\":{},\"workspace\":{},\
         \"manifests\":[{}],\"has_main\":{},\"has_lib\":{},\"has_readme\":{},\
         \"has_readme_en\":{},\"has_changelog\":{},\"has_man\":{},\"has_git\":{},\
         \"lockfiles\":{}}}",
        jstr(&p.root.display().to_string()),
        jstr(&p.kind),
        jopt(&p.name),
        jopt(&p.version),
        p.workspace,
        manifests.join(","),
        p.has_main,
        p.has_lib,
        p.has_readme,
        p.has_readme_en,
        p.has_changelog,
        p.has_man,
        p.has_git,
        jarr(&p.lockfiles),
    )
}

pub fn tool_json(r: &ToolResult) -> String {
    format!(
        "{{\"tool\":{},\"program\":{},\"args\":{},\"exit_code\":{},\"success\":{},\
         \"truncated\":{},\"stdout\":{},\"stderr\":{}}}",
        jstr(&r.tool),
        jstr(&r.program.display().to_string()),
        jarr(&r.args),
        r.code
            .map(|c| c.to_string())
            .unwrap_or_else(|| "null".into()),
        r.success(),
        r.truncated,
        jstr(&r.stdout),
        jstr(&r.stderr),
    )
}

// ---------- parsowanie CLI ----------

#[derive(Debug, Clone, PartialEq)]
pub struct Cli {
    pub json: bool,
    pub dir: Option<PathBuf>,
    pub cmd: Vec<String>,
}

/// `--json`/`--dir` przed komendą zawsze; po komendzie tylko dla
/// info/doctor/git/rdza/mould (dla build/cola argumenty idą dalej
/// bez zmian, więc tam `--json` należy do narzędzia).
pub fn parse_cli(argv: &[String]) -> Result<Cli, String> {
    let mut json = false;
    let mut dir: Option<PathBuf> = None;
    let mut cmd: Vec<String> = Vec::new();
    let mut i = 0;
    let mut passthrough = false;
    while i < argv.len() {
        let a = &argv[i];
        if passthrough {
            cmd.push(a.clone());
            i += 1;
            continue;
        }
        let extractable = cmd.is_empty()
            || matches!(
                cmd[0].as_str(),
                "info" | "detect" | "doctor" | "git" | "rdza" | "mould"
            );
        if extractable && a == "--json" {
            json = true;
        } else if extractable && (a == "--dir" || a == "-C") {
            i += 1;
            let v = argv.get(i).ok_or_else(|| format!("{a} wymaga katalogu"))?;
            dir = Some(PathBuf::from(v));
        } else if extractable && a.starts_with("--dir=") {
            dir = Some(PathBuf::from(&a["--dir=".len()..]));
        } else {
            if a == "--" && !cmd.is_empty() {
                passthrough = true;
            }
            cmd.push(a.clone());
        }
        i += 1;
    }
    Ok(Cli { json, dir, cmd })
}

// ---------- planowanie komend (czyste, testowalne) ----------

pub fn choose_builder_from(cola: bool, cargo: bool) -> Result<&'static str, String> {
    if cola {
        Ok("cola")
    } else if cargo {
        Ok("cargo")
    } else {
        Err("brak cola i cargo w PATH — nie ma czym budować".into())
    }
}

pub fn choose_builder() -> Result<&'static str, String> {
    choose_builder_from(
        runner::tool_available("cola"),
        runner::tool_available("cargo"),
    )
}

pub const RUST_ACTIONS: [&str; 5] = ["build", "test", "check", "fmt", "clippy"];

fn validate_ref(value: &str, what: &str) -> Result<(), String> {
    let ok = !value.is_empty()
        && !value.starts_with('-')
        && !value.starts_with('/')
        && !value.ends_with('/')
        && !value.ends_with(".lock")
        && !value.contains("..")
        && !value.contains("//")
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'));
    if ok {
        Ok(())
    } else {
        Err(format!("nieprawidłowa nazwa {what}: {value:?}"))
    }
}

fn validate_package(value: &str) -> Result<(), String> {
    let ok = !value.is_empty()
        && !value.starts_with('-')
        && value.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | '@' | '+' | ':')
        });
    if ok {
        Ok(())
    } else {
        Err(format!("nieprawidłowa nazwa pakietu: {value:?}"))
    }
}

const GIT_FORBIDDEN: [&str; 16] = [
    "reset",
    "clean",
    "checkout",
    "restore",
    "rebase",
    "merge",
    "cherry-pick",
    "stash",
    "reflog",
    "gc",
    "prune",
    "filter-branch",
    "switch",
    "rm",
    "mv",
    "config",
];

/// Argumenty dla git z `zlom-dev git ...`. Odmowa (push bez --yes,
/// destrukcyjne) to Err — narzędzie w ogóle nie jest uruchamiane.
pub fn git_args(rest: &[String]) -> Result<Vec<String>, String> {
    let (sub, args) = rest
        .split_first()
        .ok_or("usage: zlom-dev git status|log|branch|diff|add|commit|pull|push")?;
    let v = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    match sub.as_str() {
        "status" => {
            if !args.is_empty() {
                return Err("git status: bez dodatkowych argumentów".into());
            }
            Ok(v(&["status", "--short", "--branch"]))
        }
        "log" => {
            let mut limit = 20u32;
            let mut graph = false;
            let mut i = 0;
            while i < args.len() {
                match args[i].as_str() {
                    "-n" | "--limit" => {
                        i += 1;
                        let raw = args.get(i).ok_or("git log: -n wymaga liczby")?;
                        limit = raw
                            .parse::<u32>()
                            .ok()
                            .filter(|n| (1..=1000).contains(n))
                            .ok_or("git log: -n musi być 1..=1000")?;
                    }
                    "--graph" => graph = true,
                    other => return Err(format!("git log: nieznana opcja {other}")),
                }
                i += 1;
            }
            let mut out = v(&["log", "--oneline", "-n", &limit.to_string()]);
            if graph {
                out.push("--graph".into());
            }
            Ok(out)
        }
        "branch" => match args {
            [] => Ok(v(&["branch", "--list"])),
            [name] => {
                validate_ref(name, "gałęzi")?;
                Ok(vec!["branch".into(), name.clone()])
            }
            _ => Err("usage: git branch [NAZWA] (bez -d/-D/-m)".into()),
        },
        "diff" => match args {
            [] => Ok(v(&["diff"])),
            [flag] if flag == "--staged" || flag == "--cached" => Ok(v(&["diff", "--cached"])),
            _ => Err("usage: git diff [--staged]".into()),
        },
        "add" => {
            if args.is_empty() {
                return Err("usage: git add <ŚCIEŻKA...> (jawne ścieżki, bez flag)".into());
            }
            if let Some(flag) = args.iter().find(|a| a.starts_with('-')) {
                return Err(format!(
                    "git add: flaga {flag} niedozwolona, podaj jawne ścieżki"
                ));
            }
            let mut out = v(&["add", "--"]);
            out.extend(args.iter().cloned());
            Ok(out)
        }
        "commit" => {
            let mut message: Option<String> = None;
            let mut i = 0;
            while i < args.len() {
                let a = &args[i];
                if a == "-m" || a == "--message" {
                    i += 1;
                    message = Some(
                        args.get(i)
                            .ok_or("git commit: -m wymaga wiadomości")?
                            .clone(),
                    );
                } else if let Some(m) = a.strip_prefix("--message=") {
                    message = Some(m.to_string());
                } else {
                    return Err(format!(
                        "git commit: opcja {a} niedozwolona (tylko -m WIADOMOŚĆ, bez --amend)"
                    ));
                }
                i += 1;
            }
            let message = message
                .filter(|m| !m.trim().is_empty())
                .ok_or("usage: git commit -m WIADOMOŚĆ")?;
            Ok(vec!["commit".into(), "-m".into(), message])
        }
        "pull" => {
            let mut out = v(&["pull", "--ff-only"]);
            match args {
                [] => {}
                [remote] => {
                    validate_ref(remote, "remote")?;
                    out.push(remote.clone());
                }
                [remote, branch] => {
                    validate_ref(remote, "remote")?;
                    validate_ref(branch, "gałęzi")?;
                    out.push(remote.clone());
                    out.push(branch.clone());
                }
                _ => return Err("usage: git pull [REMOTE [GAŁĄŹ]]".into()),
            }
            Ok(out)
        }
        "push" => {
            let mut yes = false;
            let mut positional: Vec<&String> = Vec::new();
            for a in args {
                if a == "--yes" {
                    yes = true;
                } else if a.starts_with('-') {
                    return Err(format!(
                        "git push: flaga {a} niedozwolona (bez --force/--delete)"
                    ));
                } else {
                    positional.push(a);
                }
            }
            if !yes {
                return Err("git push wymaga jawnego --yes; nic nie wysłano".into());
            }
            let mut out = v(&["push"]);
            match positional.as_slice() {
                [] => {}
                [remote] => {
                    validate_ref(remote, "remote")?;
                    out.push((*remote).clone());
                }
                [remote, branch] => {
                    validate_ref(remote, "remote")?;
                    validate_ref(branch, "gałęzi")?;
                    out.push((*remote).clone());
                    out.push((*branch).clone());
                }
                _ => return Err("usage: git push --yes [REMOTE [GAŁĄŹ]]".into()),
            }
            Ok(out)
        }
        other if GIT_FORBIDDEN.contains(&other) => Err(format!(
            "git {other}: niedostępne w zlom-dev (destrukcyjne/poza zakresem); \
             jeśli naprawdę trzeba, użyj git bezpośrednio i świadomie"
        )),
        other => Err(format!(
            "nieznana komenda git {other}; dostępne: status log branch diff add commit pull push"
        )),
    }
}

pub fn rdza_args(rest: &[String]) -> Result<Vec<String>, String> {
    let (sub, args) = rest
        .split_first()
        .ok_or("usage: zlom-dev rdza search|info|install|doctor|list")?;
    match sub.as_str() {
        "search" => {
            if args.is_empty() || args[0].starts_with('-') {
                return Err("usage: rdza search <TEKST...>".into());
            }
            let mut out = vec!["search".to_string()];
            out.extend(args.iter().cloned());
            Ok(out)
        }
        "info" | "show" => match args {
            [pkg] => {
                validate_package(pkg)?;
                Ok(vec!["info".into(), pkg.clone()])
            }
            _ => Err("usage: rdza info <PAKIET>".into()),
        },
        "install" => {
            let mut yes = false;
            let mut pkgs: Vec<&String> = Vec::new();
            for a in args {
                if a == "--yes" {
                    yes = true;
                } else if a.starts_with('-') {
                    return Err(format!("rdza install: flaga {a} niedozwolona"));
                } else {
                    pkgs.push(a);
                }
            }
            if pkgs.is_empty() {
                return Err("usage: rdza install --yes <PAKIET...>".into());
            }
            if !yes {
                return Err("rdza install wymaga jawnego --yes; nic nie zainstalowano".into());
            }
            let mut out = vec!["install".to_string(), "-y".to_string()];
            for p in pkgs {
                validate_package(p)?;
                out.push(p.clone());
            }
            Ok(out)
        }
        "doctor" | "list" => {
            if !args.is_empty() {
                return Err(format!("rdza {sub}: bez dodatkowych argumentów"));
            }
            Ok(vec![sub.clone()])
        }
        other => Err(format!(
            "nieznana komenda rdza {other}; dostępne: search info install doctor list"
        )),
    }
}

pub fn cola_args(rest: &[String]) -> Result<Vec<String>, String> {
    let (sub, args) = rest
        .split_first()
        .ok_or("usage: zlom-dev cola build|test|check|clean|package|rebuild|apk|img|iso|doctor")?;
    match sub.as_str() {
        "build" | "test" | "check" | "clean" | "package" | "rebuild" | "doctor" => {
            let mut out = vec![sub.clone()];
            out.extend(args.iter().cloned());
            Ok(out)
        }
        "apk" => {
            let action = args.first().map(|s| s.as_str()).unwrap_or("build");
            if !matches!(action, "build" | "check" | "install" | "run") {
                return Err(format!(
                    "cola apk: nieznana akcja {action} (build|check|install|run)"
                ));
            }
            let mut out = vec!["apk".to_string()];
            if args.is_empty() {
                out.push("build".into());
            } else {
                out.extend(args.iter().cloned());
            }
            Ok(out)
        }
        "img" | "iso" => {
            let action = args.first().map(|s| s.as_str()).unwrap_or("");
            if !matches!(action, "build" | "verify" | "info") {
                return Err(format!(
                    "usage: cola {sub} build|verify|info [ARGUMENTY...]"
                ));
            }
            let mut out = vec![sub.clone()];
            out.extend(args.iter().cloned());
            Ok(out)
        }
        other => Err(format!(
            "nieznana komenda cola {other}; dostępne: build test check clean package rebuild apk img iso doctor"
        )),
    }
}

// ---------- doctor ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Fail,
    Info,
}

impl Status {
    pub fn as_str(&self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Warn => "warn",
            Status::Fail => "fail",
            Status::Info => "info",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub name: String,
    pub status: Status,
    pub detail: String,
}

fn check(name: &str, status: Status, detail: impl Into<String>) -> Check {
    Check {
        name: name.to_string(),
        status,
        detail: detail.into(),
    }
}

/// Diagnostyka projektu: manifesty, układ, git, narzędzia.
/// Niczego nie buduje i nie zmienia.
pub fn doctor(p: &Project) -> Vec<Check> {
    let mut out = Vec::new();
    if p.root.is_dir() {
        out.push(check("directory", Status::Ok, p.root.display().to_string()));
    } else {
        out.push(check(
            "directory",
            Status::Fail,
            format!("{} nie istnieje", p.root.display()),
        ));
        return out;
    }
    if p.manifests.is_empty() {
        out.push(check(
            "manifest",
            Status::Fail,
            "brak Cargo.toml/Cargo.rdza/Cola.rdza — to nie wygląda na projekt Rust/COLA",
        ));
    } else {
        let files: Vec<&str> = p.manifests.iter().map(|m| m.file.as_str()).collect();
        out.push(check(
            "manifest",
            Status::Ok,
            format!("{} ({})", files.join(", "), p.kind),
        ));
    }
    match (&p.name, &p.version) {
        (Some(n), Some(v)) => out.push(check("package", Status::Ok, format!("{n} {v}"))),
        _ => out.push(check(
            "package",
            Status::Warn,
            "nie udało się odczytać name/version z manifestu",
        )),
    }
    for mismatch in p.manifest_mismatches() {
        out.push(check("manifest-mismatch", Status::Warn, mismatch));
    }
    if p.workspace {
        out.push(check(
            "workspace",
            Status::Info,
            "manifest deklaruje workspace",
        ));
    }
    if p.has_main || p.has_lib {
        let mut parts = Vec::new();
        if p.has_main {
            parts.push("src/main.rs");
        }
        if p.has_lib {
            parts.push("src/lib.rs");
        }
        out.push(check("layout", Status::Ok, parts.join(", ")));
    } else {
        out.push(check(
            "layout",
            Status::Warn,
            "brak src/main.rs i src/lib.rs",
        ));
    }
    out.push(check(
        "readme",
        if p.has_readme && p.has_readme_en {
            Status::Ok
        } else {
            Status::Warn
        },
        format!(
            "README.md={} README.en.md={}",
            p.has_readme, p.has_readme_en
        ),
    ));
    out.push(check(
        "changelog",
        if p.has_changelog {
            Status::Ok
        } else {
            Status::Warn
        },
        if p.has_changelog {
            "jest"
        } else {
            "brak CHANGELOG"
        },
    ));
    out.push(check(
        "man",
        if p.has_man { Status::Ok } else { Status::Warn },
        if p.has_man {
            "man/*.1 jest"
        } else {
            "brak man/*.1"
        },
    ));
    if p.lockfiles.is_empty() {
        out.push(check(
            "lockfile",
            Status::Info,
            "brak Cargo.lock/cola.lock.rdza",
        ));
    } else {
        out.push(check("lockfile", Status::Ok, p.lockfiles.join(", ")));
    }

    // git: repo, gałąź, brudne pliki (tylko odczyt)
    if runner::tool_available("git") {
        let inside = runner::run_tool(
            "git",
            &["rev-parse".into(), "--is-inside-work-tree".into()],
            &p.root,
            Some(Duration::from_secs(5)),
        );
        match inside {
            Ok(r) if r.success() && r.stdout.trim() == "true" => {
                let branch = runner::run_tool(
                    "git",
                    &["rev-parse".into(), "--abbrev-ref".into(), "HEAD".into()],
                    &p.root,
                    Some(Duration::from_secs(5)),
                )
                .map(|r| r.stdout.trim().to_string())
                .unwrap_or_else(|_| "?".into());
                let dirty = runner::run_tool(
                    "git",
                    &["status".into(), "--porcelain".into()],
                    &p.root,
                    Some(Duration::from_secs(10)),
                )
                .map(|r| r.stdout.lines().filter(|l| !l.trim().is_empty()).count())
                .unwrap_or(0);
                out.push(check(
                    "git",
                    if dirty == 0 { Status::Ok } else { Status::Warn },
                    format!("gałąź {branch}, zmienionych wpisów: {dirty}"),
                ));
            }
            _ => out.push(check("git", Status::Warn, "katalog nie jest repo git")),
        }
    } else {
        out.push(check("git", Status::Warn, "brak git w PATH"));
    }

    for tool in ["git", "cola", "cargo", "rustc", "rdza", "rustfmt", "mouldc"] {
        match runner::find_tool(tool) {
            Some(path) => {
                let version =
                    runner::tool_version(tool, &p.root).unwrap_or_else(|| "wersja nieznana".into());
                out.push(check(
                    &format!("tool:{tool}"),
                    Status::Ok,
                    format!("{} ({version})", path.display()),
                ));
            }
            None => out.push(check(
                &format!("tool:{tool}"),
                Status::Warn,
                "brak w PATH".to_string(),
            )),
        }
    }
    match choose_builder() {
        Ok(builder) => out.push(check("builder", Status::Ok, builder)),
        Err(e) => out.push(check("builder", Status::Fail, e)),
    }
    out
}

pub fn doctor_json(p: &Project, checks: &[Check]) -> String {
    let items: Vec<String> = checks
        .iter()
        .map(|c| {
            format!(
                "{{\"name\":{},\"status\":{},\"detail\":{}}}",
                jstr(&c.name),
                jstr(c.status.as_str()),
                jstr(&c.detail)
            )
        })
        .collect();
    let count = |s: Status| checks.iter().filter(|c| c.status == s).count();
    format!(
        "{{\"project\":{},\"checks\":[{}],\"summary\":{{\"ok\":{},\"warn\":{},\"fail\":{},\"info\":{}}}}}",
        project_json(p),
        items.join(","),
        count(Status::Ok),
        count(Status::Warn),
        count(Status::Fail),
        count(Status::Info),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn builder_prefers_cola() {
        assert_eq!(choose_builder_from(true, true).unwrap(), "cola");
        assert_eq!(choose_builder_from(false, true).unwrap(), "cargo");
        assert!(choose_builder_from(false, false).is_err());
    }

    #[test]
    fn git_push_needs_yes_and_no_force() {
        assert!(git_args(&args(&["push"])).is_err());
        assert!(git_args(&args(&["push", "origin", "main"])).is_err());
        assert!(git_args(&args(&["push", "--yes", "--force"])).is_err());
        assert_eq!(
            git_args(&args(&["push", "--yes", "origin", "main"])).unwrap(),
            args(&["push", "origin", "main"])
        );
        assert!(git_args(&args(&["push", "--yes", "-evil"])).is_err());
        assert!(git_args(&args(&["push", "--yes", "origin", "../x"])).is_err());
    }

    #[test]
    fn git_destructive_refused() {
        for sub in ["reset", "clean", "checkout", "restore", "rebase", "stash"] {
            assert!(git_args(&args(&[sub])).is_err(), "{sub}");
        }
        assert!(git_args(&args(&["branch", "-D", "x"])).is_err());
        assert!(git_args(&args(&["commit", "--amend", "-m", "x"])).is_err());
        assert!(git_args(&args(&["add", "-A"])).is_err());
    }

    #[test]
    fn git_wrappers() {
        assert_eq!(
            git_args(&args(&["status"])).unwrap(),
            args(&["status", "--short", "--branch"])
        );
        assert_eq!(
            git_args(&args(&["log", "-n", "5"])).unwrap(),
            args(&["log", "--oneline", "-n", "5"])
        );
        assert!(git_args(&args(&["log", "-n", "0"])).is_err());
        assert_eq!(
            git_args(&args(&["pull"])).unwrap(),
            args(&["pull", "--ff-only"])
        );
    }

    #[test]
    fn rdza_install_needs_yes() {
        assert!(rdza_args(&args(&["install", "foo"])).is_err());
        assert_eq!(
            rdza_args(&args(&["install", "--yes", "foo"])).unwrap(),
            args(&["install", "-y", "foo"])
        );
        assert_eq!(
            rdza_args(&args(&["search", "zlom"])).unwrap(),
            args(&["search", "zlom"])
        );
        assert!(rdza_args(&args(&["info", "-evil"])).is_err());
    }

    #[test]
    fn cola_shortcuts() {
        assert_eq!(cola_args(&args(&["apk"])).unwrap(), args(&["apk", "build"]));
        assert_eq!(
            cola_args(&args(&["iso", "build", "dir", "-o", "x.iso"])).unwrap(),
            args(&["iso", "build", "dir", "-o", "x.iso"])
        );
        assert!(cola_args(&args(&["img"])).is_err());
        assert!(cola_args(&args(&["apk", "flash"])).is_err());
    }

    #[test]
    fn parse_cli_json_positions() {
        let cli = parse_cli(&args(&["--json", "doctor"])).unwrap();
        assert!(cli.json && cli.cmd == args(&["doctor"]));
        let cli = parse_cli(&args(&["doctor", "--json"])).unwrap();
        assert!(cli.json && cli.cmd == args(&["doctor"]));
        // build: --json należy do narzędzia, nie do zlom-dev
        let cli = parse_cli(&args(&["build", "--json"])).unwrap();
        assert!(!cli.json && cli.cmd == args(&["build", "--json"]));
        let cli = parse_cli(&args(&["--dir", "/tmp/x", "info", "--json"])).unwrap();
        assert!(cli.json);
        assert_eq!(cli.dir, Some(PathBuf::from("/tmp/x")));
        let cli = parse_cli(&args(&["git", "status", "--json"])).unwrap();
        assert!(cli.json && cli.cmd == args(&["git", "status"]));
    }

    #[test]
    fn json_escaping() {
        assert_eq!(escape_json("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
    }
}
