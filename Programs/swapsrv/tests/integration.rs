use std::fs;
use std::net::TcpListener;
use std::path::PathBuf;
use swapsrv::{request, request_ext, serve_on, sha256, Config};

fn start(cfg: Config) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || serve_on(listener, cfg));
    format!("http://{addr}")
}

fn temp_root(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("swapsrv-test-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("przyklad/0.1.0")).unwrap();
    fs::write(dir.join("przyklad/0.1.0/przyklad.txt"), b"czesc modulu").unwrap();
    fs::write(
        dir.join("przyklad/0.1.0/module.rdza"),
        "module {\n    description = \"przyklad\"\n    signature = \"podpis-test\"\n}\n",
    )
    .unwrap();
    dir
}

#[test]
fn list_info_download_checksum() {
    let root = temp_root("list");
    let server = start(Config {
        root: root.clone(),
        ..Config::default()
    });
    let r = request(&server, "GET", "/", None, &[]).unwrap();
    assert_eq!(r.status, 200);
    let text = String::from_utf8_lossy(&r.body);
    assert!(text.contains("przyklad"), "{text}");

    let r = request(&server, "GET", "/module/przyklad", None, &[]).unwrap();
    assert_eq!(r.status, 200);
    assert!(String::from_utf8_lossy(&r.body).contains("podpis-test"));

    let r = request(&server, "GET", "/module/przyklad/0.1.0", None, &[]).unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(r.body, b"czesc modulu");
    assert_eq!(r.header("X-Sha256").unwrap(), sha256::sha256_hex(&r.body));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn auth_rejection_and_publish_bidirectional() {
    let root = temp_root("auth");
    let audit = root.join("audit.log");
    let server = start(Config {
        root: root.clone(),
        token: Some("sekret".into()),
        upload: true,
        audit_log: Some(audit.clone()),
        ..Config::default()
    });
    // bez tokenu: odrzucenie
    let r = request(&server, "GET", "/module/przyklad", None, &[]).unwrap();
    assert_eq!(r.status, 401);
    let r = request(&server, "PUT", "/module/nowy/1.0.0/nowy.txt", None, b"dane").unwrap();
    assert_eq!(r.status, 401);

    // publikacja z tokenem i checksumem
    let data = b"modul od drugiego programu";
    let headers = vec![
        ("X-Sha256", sha256::sha256_hex(data)),
        ("X-Signature", "podpis-nowy".to_string()),
    ];
    let r = request_ext(
        &server,
        "PUT",
        "/module/nowy/1.0.0/nowy.txt",
        Some("sekret"),
        data,
        &headers,
    )
    .unwrap();
    assert_eq!(r.status, 201, "{}", String::from_utf8_lossy(&r.body));

    // brak cichego nadpisywania
    let r = request_ext(
        &server,
        "PUT",
        "/module/nowy/1.0.0/nowy.txt",
        Some("sekret"),
        b"inne",
        &[("X-Sha256", sha256::sha256_hex(b"inne"))],
    )
    .unwrap();
    assert_eq!(r.status, 409);

    // --force nadpisuje
    let r = request_ext(
        &server,
        "PUT",
        "/module/nowy/1.0.0/nowy.txt",
        Some("sekret"),
        b"inne",
        &[
            ("X-Sha256", sha256::sha256_hex(b"inne")),
            ("X-Force", "1".to_string()),
        ],
    )
    .unwrap();
    assert_eq!(r.status, 201);

    // zły checksum odrzucony
    let r = request_ext(
        &server,
        "PUT",
        "/module/nowy/2.0.0/nowy.txt",
        Some("sekret"),
        b"dane",
        &[("X-Sha256", "00".repeat(32))],
    )
    .unwrap();
    assert_eq!(r.status, 400);

    // pobranie opublikowanego z podpisem w metadata
    let r = request(&server, "GET", "/module/nowy", Some("sekret"), &[]).unwrap();
    assert!(String::from_utf8_lossy(&r.body).contains("podpis-nowy"));
    let r = request(&server, "GET", "/module/nowy/1.0.0", Some("sekret"), &[]).unwrap();
    assert_eq!(r.body, b"inne");

    let log = fs::read_to_string(&audit).unwrap();
    assert!(log.contains("publish nowy/1.0.0/nowy.rdza"), "{log}");
    assert!(log.contains("auth-fail"), "{log}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn upload_disabled_without_consent() {
    let root = temp_root("ro");
    let server = start(Config {
        root: root.clone(),
        token: Some("sekret".into()),
        upload: false,
        ..Config::default()
    });
    let r = request(&server, "PUT", "/module/x/1.0.0/x.txt", Some("sekret"), b"d").unwrap();
    assert_eq!(r.status, 403);
    let _ = fs::remove_dir_all(root);
}
