//! stdin pipe: `echo kod | py2rust`, jawne `-`, `--run` ze stdin
//! dla programów język2język i `translate`, `-o -` = stdout.

use std::io::Write;
use std::process::{Command, Stdio};

fn run_bin(bin: &str, args: &[&str], stdin: &str) -> (i32, String, String) {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

const PY: &str = "print(40 + 2)\n";

#[test]
fn pair_reads_stdin_without_file_and_with_dash() {
    for args in [&[][..], &["-"][..]] {
        let (code, stdout, stderr) = run_bin(env!("CARGO_BIN_EXE_py2rust"), args, PY);
        assert_eq!(code, 0, "{args:?}: {stderr}");
        assert!(stdout.contains("println!"), "{stdout}");
        assert!(stdout.contains("40 + 2"), "{stdout}");
    }
}

#[test]
fn translate_reads_stdin_without_file_with_dash_and_after_dashdash() {
    for args in [
        &["--from", "python", "--to", "rust"][..],
        &["--from", "python", "--to", "rust", "-"][..],
        &["--from", "python", "--to", "rust", "--", "-"][..],
    ] {
        let (code, stdout, stderr) = run_bin(env!("CARGO_BIN_EXE_translate"), args, PY);
        assert_eq!(code, 0, "{args:?}: {stderr}");
        assert!(stdout.contains("println!"), "{stdout}");
    }
}

#[test]
fn pair_run_from_stdin() {
    // --run do Rusta wymaga rustc w PATH; do Pythona python3.
    // Wybieramy kierunek, którego interpreter jest dostępny,
    // żeby test nie zależał od środowiska bardziej niż musi.
    let (code, stdout, stderr) = run_bin(env!("CARGO_BIN_EXE_py2rust"), &["--run"], PY);
    if code == 0 {
        assert_eq!(stdout.trim(), "42");
    } else {
        assert!(stderr.contains("rustc"), "{stderr}");
    }
    let (code, stdout, stderr) = run_bin(env!("CARGO_BIN_EXE_py2rust"), &["-", "--run"], PY);
    if code == 0 {
        assert_eq!(stdout.trim(), "42");
    } else {
        assert!(stderr.contains("rustc"), "{stderr}");
    }
}

#[test]
fn translate_run_from_stdin() {
    for args in [
        &["--from", "python", "--to", "rust", "--run"][..],
        &["--from", "python", "--to", "rust", "-", "--run"][..],
        &["--from", "python", "--to", "rust", "--run", "--"][..],
    ] {
        let (code, stdout, stderr) = run_bin(env!("CARGO_BIN_EXE_translate"), args, PY);
        if code == 0 {
            assert_eq!(stdout.trim(), "42", "{args:?}");
        } else {
            // Jedyny dopuszczalny powód: brak rustc w PATH.
            assert!(stderr.contains("rustc"), "{args:?}: {stderr}");
        }
    }
    // --run i -o wykluczają się (błąd użycia, nie cichy wybór).
    let (code, _, _) = run_bin(
        env!("CARGO_BIN_EXE_translate"),
        &["--from", "python", "--to", "rust", "--run", "-o", "x.rs"],
        PY,
    );
    assert_eq!(code, 2);
}

#[test]
fn output_dash_is_stdout_not_a_file_named_dash() {
    let dir = std::env::temp_dir().join(format!("translations-stdin-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (bin, args) in [
        (env!("CARGO_BIN_EXE_py2rust"), &["-o", "-"][..]),
        (
            env!("CARGO_BIN_EXE_translate"),
            &["--from", "python", "--to", "rust", "-o", "-"][..],
        ),
    ] {
        let mut child = Command::new(bin)
            .args(args)
            .current_dir(&dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(PY.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{bin}");
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("println!"),
            "{bin}"
        );
        assert!(!dir.join("-").exists(), "{bin} utworzył plik o nazwie -");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn malformed_stdin_is_error_not_panic() {
    for (bin, args, src) in [
        (env!("CARGO_BIN_EXE_py2rust"), &[][..], "def broken(:\n"),
        (env!("CARGO_BIN_EXE_py2rust"), &["-"][..], "x = (((\n"),
        (
            env!("CARGO_BIN_EXE_translate"),
            &["--from", "python", "--to", "rust"][..],
            "print(\n",
        ),
        (
            env!("CARGO_BIN_EXE_mould2rust"),
            &[][..],
            "fn main[ { print[; }",
        ),
    ] {
        let (code, _, stderr) = run_bin(bin, args, src);
        assert_eq!(code, 1, "{bin} {src:?}: {stderr}");
        assert!(!stderr.contains("panicked"), "{stderr}");
    }
    // Puste stdin to pusty program, nie błąd.
    let (code, _, _) = run_bin(env!("CARGO_BIN_EXE_py2rust"), &[], "");
    assert_eq!(code, 0);
}
