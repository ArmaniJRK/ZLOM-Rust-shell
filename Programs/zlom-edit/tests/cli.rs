//! Testy CLI zlom-edit: tryby nieinteraktywne, bezpieczny zapis,
//! rdzeń MOULD. TUI wymaga TTY, więc tu testujemy jego logikę
//! jednostkowo w src/tui.rs, a nie przez proces.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_zlom-edit")
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "zlom-edit-test-{}-{tag}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(args: &[&str], stdin: Option<&str>) -> (i32, String, String) {
    let mut cmd = Command::new(bin());
    cmd.args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    if let Some(text) = stdin {
        child.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn help_and_version() {
    let (code, out, _) = run(&["--help"], None);
    assert_eq!(code, 0);
    assert!(out.contains("zlom-edit mould check|info|emit|run"));
    assert!(out.contains("Ctrl-S"));
    let (code, out, _) = run(&["-h"], None);
    assert_eq!(code, 0);
    assert!(out.contains("Użycie:"));
    let (code, out, _) = run(&["--version"], None);
    assert_eq!(code, 0);
    assert_eq!(out.trim(), format!("zlom-edit {}", env!("CARGO_PKG_VERSION")));
    let (code, _, err) = run(&["--nie-ma-takiej"], None);
    assert_eq!(code, 1);
    assert!(err.contains("nieznana opcja"));
    let (code, _, err) = run(&["cat"], None);
    assert_eq!(code, 2, "usage = 2: {err}");
}

#[test]
fn cat_numbers_highlight_and_info() {
    let dir = temp_dir("cat");
    let file = dir.join("main.rs");
    fs::write(&file, "fn main() {\n    println!(\"cześć\");\n}\n").unwrap();
    let path = file.to_str().unwrap();

    let (code, out, _) = run(&["cat", "--color=never", path], None);
    assert_eq!(code, 0);
    assert!(out.contains("1 fn main() {"), "{out}");
    assert!(out.contains("2     println!"));

    let (code, out, _) = run(&["cat", "--no-number", "--color=never", path], None);
    assert_eq!(code, 0);
    assert!(out.starts_with("fn main()"));

    let (code, out, _) = run(&["highlight", path], None);
    assert_eq!(code, 0);
    assert!(out.contains("\x1b["), "highlight ma dawać ANSI");
    assert_eq!(
        zlom_edit::strip_ansi(&out),
        "fn main() {\n    println!(\"cześć\");\n}\n"
    );

    let (code, out, _) = run(&["info", path], None);
    assert_eq!(code, 0);
    assert!(out.contains("język Rust"), "{out}");
    assert!(out.contains("3 linii"));

    // MOULD: nawiasy [] podświetlone osobno.
    let mould = dir.join("witaj.mould");
    fs::write(&mould, "fn main[] {\n    print[42];\n}\n").unwrap();
    let (code, out, _) = run(&["highlight", mould.to_str().unwrap()], None);
    assert_eq!(code, 0);
    assert_eq!(zlom_edit::strip_ansi(&out), "fn main[] {\n    print[42];\n}\n");
    assert!(out.contains("\x1b[1;33m[\x1b[0m"), "{out:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn insert_replace_delete_find_replace_in_place() {
    let dir = temp_dir("edit");
    let file = dir.join("notatka.txt");
    fs::write(&file, "jeden\ndwa\ntrzy\n").unwrap();
    let path = file.to_str().unwrap();

    let (code, _, _) = run(&["insert", path, "2", "półtora"], None);
    assert_eq!(code, 0);
    assert_eq!(fs::read_to_string(&file).unwrap(), "jeden\npółtora\ndwa\ntrzy\n");

    let (code, _, _) = run(&["replace-line", path, "1", "JEDEN"], None);
    assert_eq!(code, 0);
    let (code, out, _) = run(&["delete-line", path, "4"], None);
    assert_eq!(code, 0);
    assert!(out.contains("trzy"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "JEDEN\npółtora\ndwa\n");

    let (code, out, _) = run(&["append", path, "cztery"], None);
    assert_eq!(code, 0);
    assert!(out.contains("linię 4"));

    let (code, out, _) = run(&["find", path, "pół"], None);
    assert_eq!(code, 0);
    assert!(out.starts_with("2:1: półtora"), "{out}");
    let (code, _, _) = run(&["find", path, "nie-ma"], None);
    assert_eq!(code, 1, "brak trafień = 1 jak grep");
    let (code, out, _) = run(&["find", "-i", path, "jeden"], None);
    assert_eq!(code, 0);
    assert!(out.starts_with("1:1: JEDEN"));

    let (code, out, _) = run(&["replace", path, "dwa", "2"], None);
    assert_eq!(code, 0);
    assert!(out.contains("zamieniono 1"));
    assert!(fs::read_to_string(&file).unwrap().contains("\n2\n"));
    let (code, _, _) = run(&["replace", path, "nie-ma", "x"], None);
    assert_eq!(code, 1);

    // Poza zakresem: błąd, plik bez zmian.
    let before = fs::read_to_string(&file).unwrap();
    let (code, _, _) = run(&["insert", path, "99", "x"], None);
    assert_eq!(code, 1);
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    // Żadnych plików tymczasowych po zapisach atomowych.
    let leftovers: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn line_mode_undo_redo_save() {
    let dir = temp_dir("line");
    let file = dir.join("skrypt.py");
    fs::write(&file, "x = 1\nprint(x)\n").unwrap();
    let script = "\
replace 1 x = 42
print
undo
print
redo
append print('koniec')
find print
save
quit
";
    let (code, out, err) = run(&["line", file.to_str().unwrap()], Some(script));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("cofnięto"), "{out}");
    assert!(out.contains("ponowiono"), "{out}");
    assert!(out.contains("2 trafień"), "{out}");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "x = 42\nprint(x)\nprint('koniec')\n"
    );
    // EOF bez save porzuca zmiany.
    let (code, out, _) = run(
        &["line", file.to_str().unwrap()],
        Some("append nie-zapisane\n"),
    );
    assert_eq!(code, 0);
    assert!(out.contains("porzucone"), "{out}");
    assert!(!fs::read_to_string(&file).unwrap().contains("nie-zapisane"));
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn safe_write_perms_symlink_binary() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("safe");

    // Nowy plik: 0600.
    let new = dir.join("nowy.txt");
    let (code, _, _) = run(&["append", new.to_str().unwrap(), "cześć"], None);
    assert_eq!(code, 0);
    assert_eq!(
        fs::metadata(&new).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read_to_string(&new).unwrap(), "cześć\n");

    // Istniejący plik: prawa zachowane.
    fs::set_permissions(&new, fs::Permissions::from_mode(0o640)).unwrap();
    let (code, _, _) = run(&["append", new.to_str().unwrap(), "druga"], None);
    assert_eq!(code, 0);
    assert_eq!(
        fs::metadata(&new).unwrap().permissions().mode() & 0o777,
        0o640
    );

    // Symlink: zapis odrzucony, cel nietknięty; --follow-symlinks pisze w cel.
    let target = dir.join("cel.txt");
    fs::write(&target, "oryginał\n").unwrap();
    let link = dir.join("link.txt");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let (code, _, err) = run(&["append", link.to_str().unwrap(), "przez link"], None);
    assert_eq!(code, 1);
    assert!(err.contains("symlink"), "{err}");
    assert_eq!(fs::read_to_string(&target).unwrap(), "oryginał\n");
    assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
    let (code, _, _) = run(
        &["append", "--follow-symlinks", link.to_str().unwrap(), "przez link"],
        None,
    );
    assert_eq!(code, 0);
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        "oryginał\nprzez link\n"
    );
    assert!(link.symlink_metadata().unwrap().file_type().is_symlink());

    // Binarka: odmowa otwarcia.
    let bin_file = dir.join("bin.dat");
    fs::write(&bin_file, [0x7f, b'E', b'L', b'F', 0, 1, 2]).unwrap();
    let (code, _, err) = run(&["cat", bin_file.to_str().unwrap()], None);
    assert_eq!(code, 1);
    assert!(err.contains("binarny"), "{err}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mould_core_check_info_emit_run() {
    let dir = temp_dir("mould");
    let file = dir.join("app.mould");
    fs::write(
        &file,
        "manifest {\n    name = \"app\"\n    permissions = fs_read\n}\n\
         mould Punkt {\n    x: int;\n    y: int;\n}\n\
         fn main[] {\n    let p = Punkt[20, 22];\n    print[p.x + p.y];\n}\n",
    )
    .unwrap();
    let path = file.to_str().unwrap();

    let (code, out, err) = run(&["mould", "check", path], None);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("ok"), "{out}");

    let (code, out, _) = run(&["mould", "info", path], None);
    assert_eq!(code, 0);
    assert!(out.contains("manifest: app"), "{out}");
    assert!(out.contains("fs_read"), "{out}");
    assert!(out.contains("Punkt"), "{out}");

    let (code, out, _) = run(&["mould", "emit", path], None);
    assert_eq!(code, 0);
    assert!(out.contains("struct Punkt"), "{out}");

    let (code, out, err) = run(&["mould", "run", path], None);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "42");

    // Błędny MOULD: check odrzuca.
    let bad = dir.join("bad.mould");
    fs::write(&bad, "fn main[] { print[; }\n").unwrap();
    let (code, _, _) = run(&["mould", "check", bad.to_str().unwrap()], None);
    assert_eq!(code, 1);
    let _ = fs::remove_dir_all(&dir);
}
