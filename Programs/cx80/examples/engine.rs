//! Osadzanie silnika CX80 w innym programie Rust.
//!
//! Uruchom: cargo run --example engine
//!
//! Engine trzyma 11 rdzeni języków: parsuje składnię pomieszaną,
//! emituje czysty Python/MOULD/Go/Java/PHP, tłumaczy rdzeń -> IR -> rdzeń
//! i raportuje etapy pipeline'u hookami.

use cx80::{CoreLanguage, Engine};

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
        engine.emit(CoreLanguage::Python, &program).unwrap()
    );
    println!(
        "--- emit mould ---\n{}",
        engine.emit(CoreLanguage::Mould, &program).unwrap()
    );

    // tłumaczenie rdzeń -> IR -> rdzeń (też go/java/php)
    let rust = engine
        .translate(
            CoreLanguage::Python,
            CoreLanguage::Rust,
            "x = 20 + 22\nprint(x)\n",
        )
        .unwrap();
    println!("--- translate python -> rust ---\n{rust}");
    let go = engine
        .translate(
            CoreLanguage::Php,
            CoreLanguage::Go,
            "$x = 20 + 22;\necho $x . \"\\n\";\n",
        )
        .unwrap();
    println!("--- translate php -> go ---\n{go}");

    // pipeline z raportem etapów
    let report = engine.pipeline(mixed, Some(CoreLanguage::Ruby));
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
