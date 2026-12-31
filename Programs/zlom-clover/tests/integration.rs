//! Testy integracyjne CLI zlom-clover (stan w katalogu tymczasowym).

use std::process::Command;

fn run(args: &[&str], state: &std::path::Path) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_zlom-clover"))
        .args(args)
        .env("SWAPSRV_AUTOSTART", "0")
        .env("ZLOM_CLOVER_STATE", state)
        .output()
        .expect("uruchomienie zlom-clover");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn cli_spin_json_sim_and_reset() {
    let dir = std::env::temp_dir().join(format!("zlom-clover-it-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("state.rdza");

    let (ok, out) = run(&["spin", "--seed", "42", "--json"], &state);
    assert!(ok, "{out}");
    assert!(out.contains("\"demo\":true"), "{out}");
    assert!(out.contains("\"balance\":"), "{out}");

    let (ok, out) = run(&["sim", "--spins", "2000", "--seed", "7"], &state);
    assert!(ok, "{out}");
    assert!(out.contains("RTP"), "{out}");

    let (ok, out) = run(&["paytable"], &state);
    assert!(ok && out.contains("podkowa"), "{out}");

    let (ok, out) = run(&["reset"], &state);
    assert!(ok && out.contains("10000"), "{out}");

    let (ok, out) = run(&["-h"], &state);
    assert!(ok && out.contains("TRYB DEMO"), "{out}");

    let _ = std::fs::remove_dir_all(&dir);
}
