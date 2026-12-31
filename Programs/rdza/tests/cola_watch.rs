//! E2E `cola watch`: `--once` z komendą check na prawdziwym
//! projekcie Cargo, kod wyjścia przy błędzie komendy i pomoc.

use std::{fs, process::Command};

#[test]
fn watch_once_runs_check_and_propagates_failure() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("src")).unwrap();
    fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"watch-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(dir.path().join("src/main.rs"), "fn main() {}\n").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_cola"))
        .args([
            "-C",
            dir.path().to_str().unwrap(),
            "watch",
            "--once",
            "--command",
            "check",
        ])
        .env("CARGO_NET_OFFLINE", "true")
        .output()
        .expect("run cola watch");
    assert!(
        output.status.success(),
        "cola watch --once check failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    // Komenda shella, która pada: kod wyjścia ma przejść dalej.
    let output = Command::new(env!("CARGO_BIN_EXE_cola"))
        .args([
            "-C",
            dir.path().to_str().unwrap(),
            "watch",
            "--once",
            "--command",
            "exit 3",
        ])
        .output()
        .expect("run cola watch failing command");
    assert_eq!(output.status.code(), Some(3));

    // Pomoc watcha i nieznana opcja.
    let output = Command::new(env!("CARGO_BIN_EXE_cola"))
        .args(["watch", "--help"])
        .output()
        .expect("run cola watch --help");
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("--interval"));

    let output = Command::new(env!("CARGO_BIN_EXE_cola"))
        .args(["watch", "--bogus"])
        .output()
        .expect("run cola watch --bogus");
    assert!(!output.status.success());
}
