//! Fuzzing deterministyczny + testy piaskownicy na poziomie binarki.
//!
//! Fuzz: własny xorshift64 ze stałymi ziarnami generuje losowe linie
//! z fragmentów składni powłoki (lexer/parser/expand przez `zlom -c`).
//! Asercja: proces nigdy nie panikuje (kod != 101, brak "panicked"
//! na stderr) i kończy się przed limitem czasu. Korpus jest celowo
//! ograniczony (kilkaset uruchomień), żeby `cargo test` był szybki.
//! Fragmenty nie zawierają konstrukcji mogących zawiesić powłokę
//! (while/until, rekurencja funkcji, sleep, read z terminala) ani
//! destrukcyjnych komend; stdin to /dev/null, cwd to katalog tymczasowy.
//!
//! Piaskownica: normalny skrypt działa, timeout zabija `sleep`,
//! `--clean-env` ukrywa zmienne spoza białej listy.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn zlom_bin() -> &'static str {
    env!("CARGO_BIN_EXE_zlom")
}

/// xorshift64* — deterministyczny generator do korpusu.
struct XorShift(u64);

impl XorShift {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
}

const FRAGMENTS: &[&str] = &[
    "echo", "true", "false", ":", "test", "-f", "x", "plik.txt", "a", "1", "42",
    "$HOME", "$x", "${x}", "${x:-domyslna}", "$?", "$#", "$@", "$((1 + 2))",
    "$((x * 3))", "$(echo hi)", "`echo hi`", "'", "\"", "'tekst'", "\"tekst $x\"",
    "|", "||", "&&", "&", ";", ";;", "<", ">", ">>", "2>", "/dev/null", "(", ")",
    "{", "}", "[", "]", "[[", "]]", "*", "?", "[a-z]", "~", "~/x", "\\", "#komentarz",
    "=", "x=1", "x=", "export", "local", "if", "then", "else", "elif", "fi",
    "for", "in", "do", "done", "case", "esac", "!", "!!", "-", "--", ".", "..",
    "/", "/tmp", "printf", "%s", "shift", "break", "continue", "return", "eval",
    "a b", "  ", "\t", "${#x}", "${x:1:2}", "${!x}", "$((1/0))", "$((999999999999999999))",
];

fn random_line(rng: &mut XorShift) -> String {
    let count = 1 + rng.below(14);
    let mut parts: Vec<&str> = Vec::new();
    for _ in 0..count {
        parts.push(FRAGMENTS[rng.below(FRAGMENTS.len())]);
    }
    // Czasem sklej bez spacji (dziwne tokeny na styku fragmentów).
    if rng.below(4) == 0 {
        parts.concat()
    } else {
        parts.join(" ")
    }
}

/// Mutacja znanego wejścia: zamiana/usunięcie/wstawienie znaku.
fn mutate(rng: &mut XorShift, seed: &str) -> String {
    let alphabet: Vec<char> = "$|&;(){}[]<>\"'`\\#=!?*~ \tabcxyz01-/.".chars().collect();
    let mut chars: Vec<char> = seed.chars().collect();
    for _ in 0..1 + rng.below(4) {
        if chars.is_empty() {
            break;
        }
        let index = rng.below(chars.len());
        match rng.below(3) {
            0 => chars[index] = alphabet[rng.below(alphabet.len())],
            1 => {
                chars.remove(index);
            }
            _ => chars.insert(index, alphabet[rng.below(alphabet.len())]),
        }
    }
    chars.into_iter().collect()
}

/// Uruchamia `zlom -c linia` z limitem czasu; zwraca (kod, stderr).
/// Timeout = panika testu z treścią wejścia (zawieszenie to też błąd).
fn run_c_bounded(line: &str, dir: &std::path::Path) -> (Option<i32>, String) {
    let mut child: Child = Command::new(zlom_bin())
        .arg("-c")
        .arg(line)
        .current_dir(dir)
        .env("HOME", dir)
        .env_remove("ZLOM_AUDIT")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("nie udało się uruchomić zlom");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait().expect("try_wait") {
            Some(status) => {
                let mut stderr = String::new();
                if let Some(mut pipe) = child.stderr.take() {
                    let _ = pipe.read_to_string(&mut stderr);
                }
                return (status.code(), stderr);
            }
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("zlom -c zawiesił się (>5 s) na wejściu: {line:?}");
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

#[test]
fn fuzz_random_lines_never_panic() {
    let dir = std::env::temp_dir().join(format!("zlom-fuzz-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let seeds = [
        "echo witaj $HOME | tr a-z A-Z",
        "for i in 1 2 3; do echo $i; done",
        "if test -f plik; then echo tak; else echo nie; fi",
        "x=$((2 + 3)); echo ${x} ${#x} ${x:-brak}",
        "case $x in a) echo a;; *) echo inne;; esac",
        "echo 'a b' \"c $x d\" > plik.txt && cat < plik.txt",
        "f() { echo funkcja; }; f",
        "echo $(echo $(echo gleboko)) `echo bt`",
        "[[ $x == a* ]] && echo dopasowano || echo nie",
        "echo {a,b}{1,2} ~/*.zlom [[:alpha:]]",
    ];

    let mut cases: Vec<String> = seeds.iter().map(|s| s.to_string()).collect();
    // Stałe ziarna: korpus identyczny przy każdym uruchomieniu.
    for seed in [1u64, 42, 0x5EED, 0xC0FFEE, 123_456_789] {
        let mut rng = XorShift(seed | 1);
        for _ in 0..40 {
            cases.push(random_line(&mut rng));
        }
        for _ in 0..20 {
            let base = seeds[rng.below(seeds.len())];
            cases.push(mutate(&mut rng, base));
        }
    }

    for line in &cases {
        let (code, stderr) = run_c_bounded(line, &dir);
        assert_ne!(
            code,
            Some(101),
            "panika (kod 101) na wejściu: {line:?}\nstderr: {stderr}"
        );
        assert!(
            !stderr.contains("panicked"),
            "panika na wejściu: {line:?}\nstderr: {stderr}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// Piaskownica (binarka): normalny skrypt / timeout / czyste środowisko
// ---------------------------------------------------------------------------

fn write_script(dir: &std::path::Path, name: &str, content: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, content).unwrap();
    path
}

#[test]
fn sandbox_normal_script_runs() {
    let dir = std::env::temp_dir().join(format!("zlom-sandbox-ok-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = write_script(&dir, "ok.zlom", "echo z-piaskownicy $1\n");
    let output = Command::new(zlom_bin())
        .arg("--sandbox")
        .arg("--timeout")
        .arg("10")
        .arg(&script)
        .arg("argument")
        .output()
        .expect("sandbox");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "z-piaskownicy argument\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sandbox_timeout_kills_sleep() {
    let dir = std::env::temp_dir().join(format!("zlom-sandbox-to-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = write_script(&dir, "spi.zlom", "echo start\nsleep 30\necho koniec\n");
    let started = Instant::now();
    let output = Command::new(zlom_bin())
        .arg("--sandbox")
        .arg("--timeout")
        .arg("1")
        .arg(&script)
        .output()
        .expect("sandbox");
    let elapsed = started.elapsed();
    assert_eq!(output.status.code(), Some(124), "kod timeoutu jak timeout(1)");
    assert!(
        elapsed < Duration::from_secs(10),
        "timeout trwał za długo: {elapsed:?}"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("start"), "{stdout}");
    assert!(!stdout.contains("koniec"), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sandbox_clean_env_hides_variables() {
    let dir = std::env::temp_dir().join(format!("zlom-sandbox-env-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = write_script(
        &dir,
        "env.zlom",
        "echo \"sekret=[$ZLOM_TEST_SEKRET] home=[$HOME]\"\n",
    );
    // Bez --clean-env sekret jest widoczny.
    let output = Command::new(zlom_bin())
        .arg("--sandbox")
        .arg(&script)
        .env("ZLOM_TEST_SEKRET", "widoczny")
        .output()
        .expect("sandbox");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("sekret=[widoczny]"),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    // Z --clean-env sekret znika, HOME (biała lista) zostaje.
    let output = Command::new(zlom_bin())
        .arg("--sandbox")
        .arg("--clean-env")
        .arg(&script)
        .env("ZLOM_TEST_SEKRET", "widoczny")
        .output()
        .expect("sandbox");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("sekret=[]"), "{stdout}");
    assert!(!stdout.contains("home=[]"), "HOME ma zostać: {stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}
