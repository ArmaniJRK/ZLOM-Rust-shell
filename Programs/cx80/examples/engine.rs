//! Osadzanie silnika CX80 w innym programie Rust.
//!
//! Uruchom: cargo run --example engine
//!
//! Engine trzyma 8 rdzeni języków: parsuje składnię pomieszaną,
//! emituje czysty Python/MOULD, tłumaczy rdzeń -> IR -> rdzeń
//! i raportuje etapy pipeline'u hookami.

use cx80::{Engine, Language};

fn main() {
    let mut engine = Engine::new();
    engine.on_event(|event| {
        eprintln!(
            "[silnik] etap {} ok={} {}",
            event.stage.label(),
            event.ok,
            event.detail
        );
    });

    println!("rdzenie silnika CX80:");
    for core in engine.cores() {
        println!("  {} (.{})", core.label(), core.rules().extensions[0]);
    }

    // składnia pomieszana -> wspólne AST -> czysty Python i MOULD
    let mixed = "def dodaj(a, b):\n    return a + b\nx = 20\nlet y = dodaj[x, 22];\nprint[y]\n";
    let program = engine.parse_mixed(mixed, "przyklad.cx80").unwrap();
    println!(
        "\n--- emit python ---\n{}",
        engine.emit(Language::Python, &program).unwrap()
    );
    println!(
        "--- emit mould ---\n{}",
        engine.emit(Language::Mould, &program).unwrap()
    );

    // tłumaczenie rdzeń -> IR -> rdzeń
    let rust = engine
        .translate(Language::Python, Language::Rust, "x = 20 + 22\nprint(x)\n")
        .unwrap();
    println!("--- translate python -> rust ---\n{rust}");

    // pipeline z raportem etapów
    let report = engine.pipeline(mixed, Some(Language::Ruby));
    for stage in &report.stages {
        println!(
            "etap {}: {} ({})",
            stage.stage.label(),
            stage.ok,
            stage.detail
        );
    }
    println!("--- pipeline emit ruby ---\n{}", report.output.unwrap());
}
