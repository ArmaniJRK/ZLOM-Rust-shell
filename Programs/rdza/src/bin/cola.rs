//! COLA jako samodzielny program w terminalu, w miejscu cargo i make:
//! `cola build --release`, `cola test`, `cola run`, `cola <cel make>`,
//! `cola apk build`. Logika w bibliotece rdza (moduł cola); binarka
//! nie woła programu rdza. Komendy cargo deleguje do prawdziwego cargo.

use std::env;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if matches!(
        args.first().map(String::as_str),
        Some("--version" | "-V" | "version")
    ) {
        println!("cola {}", env!("CARGO_PKG_VERSION"));
        // Jak cargo --version: pokaż też wersję delegowanego cargo.
        let _ = std::process::Command::new(
            std::env::var("COLA_REAL_CARGO").unwrap_or_else(|_| "cargo".into()),
        )
        .arg("--version")
        .status();
        return;
    }
    rdza::swapsrv_autostart::ensure_for_args(&args, "cola");
    match rdza::cola::cola_command(&args) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("cola: {e}");
            std::process::exit(1);
        }
    }
}
