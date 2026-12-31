//! `mouldc repl` z rurą stdin: wyrażenia, akumulacja definicji
//! i zmiennych, :help/:clear/:quit, odzyskiwanie po błędzie.

use std::io::Write;
use std::process::{Command, Stdio};

fn repl(stdin: &str) -> (bool, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mouldc"))
        .arg("repl")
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
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

#[test]
fn repl_evaluates_expressions_and_accumulates() {
    let (ok, stdout, stderr) = repl(
        "40 + 2\n\
         let x = 20;\n\
         x + 22\n\
         fn podwaj[a: int] -> int {\n\
         return a * 2;\n\
         }\n\
         podwaj[21]\n",
    );
    assert!(ok, "{stderr}");
    // Bez promptu przy rurze: tylko wyniki, każdy raz.
    assert_eq!(stdout, "42\n42\n42\n", "{stdout:?} {stderr}");
}

#[test]
fn repl_prints_are_not_repeated_and_errors_do_not_poison() {
    let (ok, stdout, stderr) = repl(
        "print[\"witaj\"];\n\
         let x = 41;\n\
         nie_ma_takiej_funkcji[]\n\
         x + 1\n",
    );
    assert!(ok, "{stderr}");
    assert_eq!(stdout, "witaj\n42\n", "{stdout:?}");
    assert!(stderr.contains("nie_ma_takiej_funkcji"), "{stderr}");
}

#[test]
fn repl_help_clear_quit() {
    let (ok, stdout, stderr) = repl("let x = 1;\n:help\n:clear\nx\n:quit\n999\n");
    assert!(ok, "{stderr}");
    assert!(stdout.contains(":help"), "{stdout}");
    assert!(stdout.contains(":clear"), "{stdout}");
    assert!(stdout.contains(":quit"), "{stdout}");
    // Po :clear x nie istnieje (błąd na stderr), a 999 po :quit
    // nie jest ewaluowane.
    assert!(!stdout.contains("999"), "{stdout}");
    assert!(stderr.contains('x'), "{stderr}");
}

#[test]
fn repl_shape_and_assignment() {
    let (ok, stdout, stderr) = repl(
        "mould Punkt { x: int; y: int; }\n\
         let p = Punkt[20, 22];\n\
         p.x + p.y\n",
    );
    assert!(ok, "{stderr}");
    assert_eq!(stdout, "42\n", "{stdout:?} {stderr}");
}
