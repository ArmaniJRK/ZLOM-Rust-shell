//! Benchmarki ZLOM-a (bez crate'a criterion — zero zależności).
//!
//! Uruchomienie (z katalogu Programs/zlom):
//!   cargo run --release --example bench
//!   cargo run --release --example bench -- 200   (liczba powtórzeń startu)
//!
//! Binarkę zloma bierzemy z $ZLOM_BIN, a w braku z tego samego
//! katalogu target/<profil>/ co przykład (czyli zbudowaną obok).
//! Mierzymy: start procesu (`zlom -c true`), spawn `echo` w pętli
//! powłoki oraz parsowanie+wykonanie pętli echo w jednym procesie.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn zlom_binary() -> PathBuf {
    if let Ok(path) = std::env::var("ZLOM_BIN") {
        return PathBuf::from(path);
    }
    // target/<profil>/examples/bench -> target/<profil>/zlom
    if let Ok(exe) = std::env::current_exe() {
        if let Some(profile_dir) = exe.parent().and_then(|dir| dir.parent()) {
            let candidate = profile_dir.join("zlom");
            if candidate.exists() {
                return candidate;
            }
        }
    }
    PathBuf::from("zlom")
}

fn run_once(bin: &PathBuf, args: &[&str]) -> Duration {
    let started = Instant::now();
    let status = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("nie udało się uruchomić zloma (zbuduj najpierw: cargo build --release)");
    assert!(status.success(), "zlom {args:?} zakończył się błędem: {status}");
    started.elapsed()
}

fn report(name: &str, total: Duration, iterations: usize) {
    let per = total.as_secs_f64() * 1000.0 / iterations as f64;
    println!(
        "{name:<44} {iterations:>6} x  razem {:>8.1} ms  średnio {per:>7.3} ms",
        total.as_secs_f64() * 1000.0
    );
}

fn main() {
    let iterations: usize = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(50);
    let bin = zlom_binary();
    println!("binarka: {}", bin.display());

    // Rozgrzewka (cache systemu plików).
    let _ = run_once(&bin, &["-c", "true"]);

    // 1. Start procesu: spawn + inicjalizacja powłoki + true.
    let mut total = Duration::ZERO;
    for _ in 0..iterations {
        total += run_once(&bin, &["-c", "true"]);
    }
    report("start: zlom -c true", total, iterations);

    // 2. Spawn komendy zewnętrznej z powłoki, raz na proces.
    let mut total = Duration::ZERO;
    for _ in 0..iterations {
        total += run_once(&bin, &["-c", "/bin/echo hi"]);
    }
    report("spawn: zlom -c '/bin/echo hi'", total, iterations);

    // 3. Parsowanie + wykonanie w jednym procesie: pętla echo (builtin).
    let loop_iterations = 1000;
    let script = format!("for i in $(seq 1 {loop_iterations}); do echo linia $i; done");
    // seq to komenda zewnętrzna raz; pętla i echo są wbudowane.
    let elapsed = run_once(&bin, &["-c", &script]);
    report("pętla: for + echo (builtin)", elapsed, loop_iterations);

    // 4. Sama arytmetyka/ekspansja w pętli while.
    let script = "i=0; while test $i -lt 1000; do i=$((i + 1)); done; echo $i";
    let elapsed = run_once(&bin, &["-c", script]);
    report("pętla: while + $((...))", elapsed, 1000);

    // 5. Potok builtin -> komenda zewnętrzna, raz na proces.
    let mut total = Duration::ZERO;
    for _ in 0..iterations {
        total += run_once(&bin, &["-c", "echo abc | tr a-z A-Z"]);
    }
    report("potok: echo | tr", total, iterations);
}
