//! Testy integracyjne zlom-dev: fałszywe narzędzia (skrypty sh),
//! tymczasowy projekt i — gdy git jest dostępny — tymczasowe repo.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_zlom-dev")
}

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!(
            "zlom-dev-it-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(bin());
    cmd.args(args).current_dir(dir);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().unwrap()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}
fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Fałszywe narzędzie: wypisuje "FAKE <nazwa> <argumenty>".
#[cfg(unix)]
fn fake_tool(dir: &Path, name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(
        &path,
        format!("#!/bin/sh\necho \"FAKE {name} $@\"\nif [ \"$1\" = \"--version\" ]; then echo \"{name} 9.9.9\"; fi\n"),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn make_project(dir: &Path) {
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.2.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("Cargo.rdza"),
        "package {\n    name = \"demo\"\n    version = \"0.2.0\"\n}\n",
    )
    .unwrap();
    std::fs::write(dir.join("README.md"), "# demo\n").unwrap();
    std::fs::write(dir.join("README.en.md"), "# demo\n").unwrap();
    std::fs::write(dir.join("CHANGELOG"), "# Changelog\n").unwrap();
}

#[test]
fn help_and_version() {
    let tmp = TempDir::new("help");
    let out = run(tmp.path(), &["--help"], &[]);
    assert!(out.status.success());
    assert!(stdout(&out).contains("git push --yes"), "{}", stdout(&out));
    let out = run(tmp.path(), &["-h"], &[]);
    assert!(out.status.success());
    let out = run(tmp.path(), &["--version"], &[]);
    assert!(out.status.success());
    assert!(
        stdout(&out).starts_with("zlom-dev 0.1.0"),
        "{}",
        stdout(&out)
    );
    let out = run(tmp.path(), &["nie-ma-takiej"], &[]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn info_and_doctor_json() {
    let tmp = TempDir::new("info");
    make_project(tmp.path());
    let out = run(tmp.path(), &["info", "--json"], &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let s = stdout(&out);
    assert!(s.contains("\"kind\":\"rdza-manifest\""), "{s}");
    assert!(s.contains("\"name\":\"demo\""), "{s}");
    assert!(s.contains("\"file\":\"Cargo.toml\""), "{s}");

    let out = run(
        tmp.path(),
        &["doctor", "--json"],
        &[("ZLOM_DEV_COLA", ""), ("ZLOM_DEV_RDZA", "")],
    );
    assert!(out.status.success(), "{} {}", stdout(&out), stderr(&out));
    let s = stdout(&out);
    assert!(s.contains("\"name\":\"manifest\",\"status\":\"ok\""), "{s}");
    assert!(s.contains("\"fail\":0"), "{s}");
    assert!(s.contains("\"name\":\"builder\""), "{s}");
}

#[test]
fn doctor_fails_without_manifest() {
    let tmp = TempDir::new("empty");
    let out = run(tmp.path(), &["doctor"], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    assert!(stdout(&out).contains("[fail] manifest"), "{}", stdout(&out));
}

#[cfg(unix)]
#[test]
fn build_prefers_cola_then_cargo() {
    let tmp = TempDir::new("build");
    make_project(tmp.path());
    let cola = fake_tool(tmp.path(), "cola");
    let cargo = fake_tool(tmp.path(), "cargo");
    let cola_s = cola.to_string_lossy().into_owned();
    let cargo_s = cargo.to_string_lossy().into_owned();

    let out = run(
        tmp.path(),
        &["build", "--release"],
        &[("ZLOM_DEV_COLA", &cola_s), ("ZLOM_DEV_CARGO", &cargo_s)],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("FAKE cola build --release"),
        "{}",
        stdout(&out)
    );

    // cola wyłączona -> cargo; fmt/clippy też przez builder
    let out = run(
        tmp.path(),
        &["clippy", "--", "-D", "warnings"],
        &[("ZLOM_DEV_COLA", ""), ("ZLOM_DEV_CARGO", &cargo_s)],
    );
    assert!(
        stdout(&out).contains("FAKE cargo clippy -- -D warnings"),
        "{}",
        stdout(&out)
    );
    let out = run(
        tmp.path(),
        &["fmt", "--check"],
        &[("ZLOM_DEV_COLA", ""), ("ZLOM_DEV_CARGO", &cargo_s)],
    );
    assert!(
        stdout(&out).contains("FAKE cargo fmt --check"),
        "{}",
        stdout(&out)
    );
    let out = run(
        tmp.path(),
        &["test"],
        &[("ZLOM_DEV_COLA", &cola_s), ("ZLOM_DEV_CARGO", &cargo_s)],
    );
    assert!(stdout(&out).contains("FAKE cola test"), "{}", stdout(&out));

    // --json przed komendą owija wynik narzędzia
    let out = run(
        tmp.path(),
        &["--json", "check"],
        &[("ZLOM_DEV_COLA", &cola_s)],
    );
    let s = stdout(&out);
    assert!(s.contains("\"tool\":\"cola\""), "{s}");
    assert!(s.contains("\"success\":true"), "{s}");
}

#[cfg(unix)]
#[test]
fn rdza_and_cola_shortcuts_with_fake_tools() {
    let tmp = TempDir::new("rdza");
    make_project(tmp.path());
    let rdza = fake_tool(tmp.path(), "rdza");
    let cola = fake_tool(tmp.path(), "cola");
    let rdza_s = rdza.to_string_lossy().into_owned();
    let cola_s = cola.to_string_lossy().into_owned();

    let out = run(
        tmp.path(),
        &["rdza", "search", "zlom"],
        &[("ZLOM_DEV_RDZA", &rdza_s)],
    );
    assert!(
        stdout(&out).contains("FAKE rdza search zlom"),
        "{}",
        stdout(&out)
    );
    let out = run(
        tmp.path(),
        &["rdza", "info", "demo"],
        &[("ZLOM_DEV_RDZA", &rdza_s)],
    );
    assert!(
        stdout(&out).contains("FAKE rdza info demo"),
        "{}",
        stdout(&out)
    );

    // install bez --yes: odmowa, narzędzie nieuruchomione
    let out = run(
        tmp.path(),
        &["rdza", "install", "demo"],
        &[("ZLOM_DEV_RDZA", &rdza_s)],
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(!stdout(&out).contains("FAKE"), "{}", stdout(&out));
    let out = run(
        tmp.path(),
        &["rdza", "install", "--yes", "demo"],
        &[("ZLOM_DEV_RDZA", &rdza_s)],
    );
    assert!(
        stdout(&out).contains("FAKE rdza install -y demo"),
        "{}",
        stdout(&out)
    );

    for (args, expect) in [
        (vec!["cola", "apk"], "FAKE cola apk build"),
        (vec!["cola", "apk", "check"], "FAKE cola apk check"),
        (
            vec!["cola", "img", "build", "dir", "-o", "x.img"],
            "FAKE cola img build dir -o x.img",
        ),
        (
            vec!["cola", "iso", "verify", "x.iso"],
            "FAKE cola iso verify x.iso",
        ),
        (vec!["cola", "test"], "FAKE cola test"),
    ] {
        let out = run(tmp.path(), &args, &[("ZLOM_DEV_COLA", &cola_s)]);
        assert!(out.status.success(), "{args:?} {}", stderr(&out));
        assert!(stdout(&out).contains(expect), "{args:?} {}", stdout(&out));
    }
    // cola jawnie, a jej brak: błąd, bez cichego cargo
    let out = run(tmp.path(), &["cola", "build"], &[("ZLOM_DEV_COLA", "")]);
    assert_eq!(out.status.code(), Some(1));
}

#[cfg(unix)]
#[test]
fn git_push_refusal_does_not_run_git() {
    let tmp = TempDir::new("push");
    make_project(tmp.path());
    let git = fake_tool(tmp.path(), "git");
    let git_s = git.to_string_lossy().into_owned();
    let out = run(tmp.path(), &["git", "push"], &[("ZLOM_DEV_GIT", &git_s)]);
    assert_eq!(out.status.code(), Some(2));
    assert!(!stdout(&out).contains("FAKE"), "{}", stdout(&out));
    assert!(stderr(&out).contains("--yes"), "{}", stderr(&out));
    let out = run(
        tmp.path(),
        &["git", "push", "--yes", "origin", "main"],
        &[("ZLOM_DEV_GIT", &git_s)],
    );
    assert!(
        stdout(&out).contains("FAKE git push origin main"),
        "{}",
        stdout(&out)
    );
    let out = run(
        tmp.path(),
        &["git", "reset", "--hard"],
        &[("ZLOM_DEV_GIT", &git_s)],
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(!stdout(&out).contains("FAKE"), "{}", stdout(&out));
}

#[test]
fn git_wrappers_on_temp_repo_if_git_available() {
    if Command::new("git").arg("--version").output().is_err() {
        return; // git niedostępny: test pominięty świadomie
    }
    let tmp = TempDir::new("gitrepo");
    make_project(tmp.path());
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(tmp.path())
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", stderr(&out));
    };
    git(&["init", "-b", "main"]);
    git(&["add", "."]);
    git(&["commit", "-m", "init"]);

    let out = run(tmp.path(), &["git", "status"], &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("main"), "{}", stdout(&out));
    let out = run(tmp.path(), &["git", "log", "-n", "5"], &[]);
    assert!(stdout(&out).contains("init"), "{}", stdout(&out));
    let out = run(tmp.path(), &["git", "branch"], &[]);
    assert!(stdout(&out).contains("main"), "{}", stdout(&out));
    let out = run(tmp.path(), &["--json", "git", "status"], &[]);
    assert!(
        stdout(&out).contains("\"tool\":\"git\""),
        "{}",
        stdout(&out)
    );

    // add/commit przez wrapper
    std::fs::write(tmp.path().join("nowy.txt"), "x\n").unwrap();
    let out = run(tmp.path(), &["git", "add", "nowy.txt"], &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let out = run(
        tmp.path(),
        &["git", "commit", "-m", "nowy"],
        &[
            ("GIT_AUTHOR_NAME", "Test"),
            ("GIT_AUTHOR_EMAIL", "test@example.invalid"),
            ("GIT_COMMITTER_NAME", "Test"),
            ("GIT_COMMITTER_EMAIL", "test@example.invalid"),
        ],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let out = run(tmp.path(), &["git", "log", "-n", "1"], &[]);
    assert!(stdout(&out).contains("nowy"), "{}", stdout(&out));
}

#[test]
fn mould_subcommand() {
    let tmp = TempDir::new("mould");
    make_project(tmp.path());
    let file = tmp.path().join("app.mould");
    std::fs::write(
        &file,
        "manifest {\n    name = \"app\"\n    permissions = fs_read\n}\n\
         mould Punkt {\n    x: int;\n    y: int;\n}\n\
         fn main[] {\n    let p = Punkt[20, 22];\n    print[p.x + p.y];\n}\n",
    )
    .unwrap();
    let file_s = file.to_string_lossy().into_owned();
    let out = run(tmp.path(), &["mould", "check", &file_s], &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("ok"), "{}", stdout(&out));
    let out = run(tmp.path(), &["mould", "info", &file_s, "--json"], &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let s = stdout(&out);
    assert!(s.contains("\"manifest\":\"app\""), "{s}");
    assert!(s.contains("\"Punkt\""), "{s}");
    let out = run(tmp.path(), &["mould", "emit", &file_s], &[]);
    assert!(stdout(&out).contains("struct Punkt"), "{}", stdout(&out));
}
