//! Testy integracyjne: uruchamiają zbudowaną binarkę `zlom -c ...`.

use std::process::{Command, Output};

fn zlom(command: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("-c")
        .arg(command)
        .output()
        .expect("nie udało się uruchomić zlom")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

#[test]
fn echo_and_quotes() {
    let out = zlom("echo witaj 'swiecie $HOME' \"x\"");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "witaj swiecie $HOME x\n");
}

#[test]
fn pipe_external_and_builtin() {
    let out = zlom("echo abc | tr a-z A-Z");
    assert_eq!(stdout(&out), "ABC\n");
    // Builtin na początku potoku.
    let out = zlom("echo abc | grep b");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "abc\n");
}

#[test]
fn and_or_and_status() {
    let out = zlom("true && echo tak || echo nie");
    assert_eq!(stdout(&out), "tak\n");
    let out = zlom("false && echo tak || echo nie");
    assert_eq!(stdout(&out), "nie\n");
    let out = zlom("false; echo status=$?");
    assert_eq!(stdout(&out), "status=1\n");
}

#[test]
fn assignments_and_export() {
    let out = zlom("X=zlom; echo $X ${X}!");
    assert_eq!(stdout(&out), "zlom zlom!\n");
    let out = zlom("export Y=42; sh -c 'echo $Y'");
    assert_eq!(stdout(&out), "42\n");
    // Przypisanie przed komendą nie zostaje w powłoce.
    let out = zlom("Z=1 env | grep ^Z=; echo \"[$Z]\"");
    assert_eq!(stdout(&out), "Z=1\n[]\n");
}

#[test]
fn redirect_and_append() {
    let dir = std::env::temp_dir().join(format!("zlom-it-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("out.txt");
    let f = file.display();
    let out = zlom(&format!("echo jeden > {f}; echo dwa >> {f}; cat < {f}"));
    assert_eq!(stdout(&out), "jeden\ndwa\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn command_not_found_127() {
    let out = zlom("nie-ma-takiej-komendy-zlom");
    assert_eq!(out.status.code(), Some(127));
}

#[test]
fn cd_and_pwd() {
    let out = zlom("cd /; pwd; cd - >/dev/null; pwd");
    let text = stdout(&out);
    assert!(text.starts_with("/\n"), "wynik: {text}");
}

#[test]
fn test_builtin() {
    assert_eq!(zlom("test -d / && echo katalog").status.code(), Some(0));
    assert_eq!(stdout(&zlom("[ 3 -gt 2 ] && echo wieksze")), "wieksze\n");
    assert_eq!(zlom("test -z ''").status.code(), Some(0));
    assert_eq!(zlom("test a = b").status.code(), Some(1));
}

#[test]
fn alias_and_exit_code() {
    // Jak w bashu: alias działa od następnej linii, nie w tej samej.
    let dir = std::env::temp_dir().join(format!("zlom-alias-it-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("alias.zlom");
    std::fs::write(&script, "alias ll='echo lista'\nll\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg(&script)
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "lista\n");
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(zlom("exit 3").status.code(), Some(3));
}

#[test]
fn glob_expansion() {
    let dir = std::env::temp_dir().join(format!("zlom-glob-it-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.zlom"), "").unwrap();
    std::fs::write(dir.join("b.zlom"), "").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("-c")
        .arg("echo *.zlom; echo *.brak")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "a.zlom b.zlom\n*.brak\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn script_file() {
    let dir = std::env::temp_dir().join(format!("zlom-script-it-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("skrypt.zlom");
    std::fs::write(&script, "# komentarz\nX=skrypt\necho $X dziala\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg(&script)
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "skrypt dziala\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn background_and_wait() {
    let out = zlom("sleep 0.1 & wait; echo po-czekaniu");
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("po-czekaniu"));
}
