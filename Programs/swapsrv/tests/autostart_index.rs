//! Autostart + index SWAPSRV: /health, /index (JSON/.rdza,
//! filtry, bez sekretów), komendy autostart/ensure/stop/index.

use std::fs;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use swapsrv::{request, serve_on, Config};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "swapsrv-autostart-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn start(cfg: Config) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || serve_on(listener, cfg));
    format!("http://{addr}")
}

#[test]
fn health_and_index_endpoints_no_secrets() {
    let dir = temp_dir("index");
    let root = dir.join("modules");
    fs::create_dir_all(root.join("przyklad/0.1.0")).unwrap();
    fs::write(root.join("przyklad/0.1.0/przyklad.txt"), b"czesc").unwrap();
    let wrappers = dir.join("Programs/wrappers");
    fs::create_dir_all(&wrappers).unwrap();
    fs::write(
        wrappers.join("zlom-ai.rdza"),
        "wrapper {\n    name = \"zlom-ai\"\n    version = \"0.2.1\"\n    description = \"asystent audytujacy\"\n    command = [\"zlom-ai\"]\n    capabilities = [\"audit\", \"clamav\"]\n    publish = [\"zlom-ai.audit.results\"]\n    subscribe = [\"zlom-ai.audit.run\"]\n    autonomous = true\n}\n",
    )
    .unwrap();
    let server = start(Config {
        root: root.clone(),
        token: Some("sekretny-token-testowy-123".into()),
        wrappers: Some(wrappers),
        ..Config::default()
    });
    // /health bez tokenu z loopback.
    let r = request(&server, "GET", "/health", None, &[]).unwrap();
    assert_eq!(r.status, 200);
    let text = String::from_utf8_lossy(&r.body);
    assert!(text.contains("\"server\":\"swapsrv\""), "{text}");
    assert!(text.contains("\"index_programs\":18"), "{text}");
    assert!(!text.contains("sekretny"), "{text}");
    // /index JSON: programy, wrappery, moduły; bez tokenu i ścieżek.
    let r = request(&server, "GET", "/index", None, &[]).unwrap();
    assert_eq!(r.status, 200);
    let text = String::from_utf8_lossy(&r.body).into_owned();
    assert!(text.contains("\"swapsrv-index\""), "{text}");
    assert!(text.contains("\"name\":\"zlom-ai\""), "{text}");
    assert!(
        text.contains("\"capabilities\":[\"audit\",\"clamav\"]"),
        "{text}"
    );
    assert!(text.contains("\"name\":\"przyklad\""), "{text}");
    assert!(text.contains("\"sha256\""), "{text}");
    assert!(!text.contains("sekretny"), "{text}");
    assert!(!text.contains(&dir.to_string_lossy().to_string()), "{text}");
    // Filtr capability i search.
    let r = request(&server, "GET", "/index?capability=audit", None, &[]).unwrap();
    let text = String::from_utf8_lossy(&r.body);
    assert!(text.contains("zlom-ai"), "{text}");
    assert!(!text.contains("przyklad"), "{text}");
    let r = request(&server, "GET", "/index?search=clamav", None, &[]).unwrap();
    let text = String::from_utf8_lossy(&r.body);
    assert!(text.contains("\"name\":\"clamav\""), "{text}");
    // Format .rdza.
    let r = request(&server, "GET", "/index?format=rdza", None, &[]).unwrap();
    assert_eq!(r.status, 200);
    let text = String::from_utf8_lossy(&r.body);
    assert!(text.contains("program {"), "{text}");
    assert!(text.contains("wrapper {"), "{text}");
    assert!(text.contains("module {"), "{text}");
    // Lista modułów dalej wymaga tokenu.
    let r = request(&server, "GET", "/", None, &[]).unwrap();
    assert_eq!(r.status, 401);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_autostart_ensure_stop_index() {
    let dir = temp_dir("cli");
    let home = dir.join("swapsrv-home");
    fs::create_dir_all(&home).unwrap();
    // Wolny port dla daemona.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let url = format!("http://127.0.0.1:{port}");
    let bin = env!("CARGO_BIN_EXE_swapsrv");
    let run = |args: &[&str]| {
        let out = Command::new(bin)
            .args(args)
            .env("SWAPSRV_HOME", &home)
            .env("SWAPSRV_URL", &url)
            .env("SWAPSRV_BIN", bin)
            .env_remove("SWAPSRV_AUTOSTART")
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (code, out, err) = run(&["autostart", "status"]);
    assert_eq!(code, Some(0), "{out} {err}");
    assert!(out.contains("autostart: on"), "{out}");
    assert!(out.contains("nie działa"), "{out}");
    // ensure startuje daemon; drugi ensure idempotentny.
    let (code, out, err) = run(&["ensure"]);
    assert_eq!(code, Some(0), "{out} {err}");
    assert!(out.contains("wystartował"), "{out}");
    let (code, out, err) = run(&["ensure"]);
    assert_eq!(code, Some(0), "{out} {err}");
    assert!(out.contains("już działa"), "{out}");
    // index z serwera.
    let (code, out, err) = run(&["index", "--json"]);
    assert_eq!(code, Some(0), "{out} {err}");
    assert!(out.contains("swapsrv-index"), "{out}");
    assert!(out.contains("\"name\":\"zlom-ai\""), "{out}");
    let (code, out, _) = run(&["index", "--search", "wazuh"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("programów"), "{out}");
    // autostart off zapisuje config; ensure odmawia (kod 3),
    // działający daemon dalej działa do stop.
    let (code, out, _) = run(&["autostart", "off"]);
    assert_eq!(code, Some(0), "{out}");
    let config = fs::read_to_string(home.join("config.rdza")).unwrap();
    assert!(config.contains("autostart = false"), "{config}");
    let (code, out, _) = run(&["stop"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("zatrzymany"), "{out}");
    let (code, out, _) = run(&["ensure"]);
    assert_eq!(code, Some(3), "{out}");
    assert!(out.contains("wyłączony"), "{out}");
    // on z powrotem, bez duplikatu bloku server.
    let (code, _, _) = run(&["autostart", "on"]);
    assert_eq!(code, Some(0));
    let config = fs::read_to_string(home.join("config.rdza")).unwrap();
    assert_eq!(config.matches("server {").count(), 1, "{config}");
    assert!(config.contains("autostart = true"), "{config}");
    let _ = fs::remove_dir_all(&dir);
}
