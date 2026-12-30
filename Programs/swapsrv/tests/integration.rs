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
    let r = request(
        &server,
        "PUT",
        "/module/x/1.0.0/x.txt",
        Some("sekret"),
        b"d",
    )
    .unwrap();
    assert_eq!(r.status, 403);
    let _ = fs::remove_dir_all(root);
}

fn raw(server: &str, req: &[u8]) -> String {
    use std::io::{Read, Write};
    let addr = server.strip_prefix("http://").unwrap();
    let mut s = std::net::TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    s.write_all(req).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

#[test]
fn audit_traversal_encoded_and_reserved() {
    let root = temp_root("trav");
    let server = start(Config {
        root: root.clone(),
        token: Some("sekret-dlugi-token-123".into()),
        upload: true,
        ..Config::default()
    });
    for path in [
        "/module/%2e%2e/1.0.0/x.txt",
        "/module/..%2fetc/1.0.0/x.txt",
        "/module/.hidden/1.0.0/x.txt",
        "/module/ok/1.0.0/module.rdza",
    ] {
        let r = request_ext(
            &server,
            "PUT",
            path,
            Some("sekret-dlugi-token-123"),
            b"d",
            &[("X-Sha256", sha256::sha256_hex(b"d"))],
        )
        .unwrap();
        assert!(r.status == 400 || r.status == 404, "{path} -> {}", r.status);
    }
    // list requires token when configured
    assert_eq!(request(&server, "GET", "/", None, &[]).unwrap().status, 401);
    // missing checksum header rejected
    let r = request(
        &server,
        "PUT",
        "/module/ok/1.0.0/ok.txt",
        Some("sekret-dlugi-token-123"),
        b"d",
    )
    .unwrap();
    assert_eq!(r.status, 400);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn audit_malformed_protocol() {
    let root = temp_root("malformed");
    let server = start(Config {
        root: root.clone(),
        ..Config::default()
    });
    assert!(raw(&server, b"GARBAGE\r\n\r\n").contains("400"));
    assert!(raw(&server, b"GET / HTTP/9.9\r\n\r\n").contains("400"));
    assert!(raw(&server, b"DELETE / HTTP/1.1\r\n\r\n").contains("400"));
    assert!(raw(
        &server,
        b"PUT /module/a/1/a.txt HTTP/1.1\r\nContent-Length: 3\r\nContent-Length: 3\r\n\r\nabc"
    )
    .contains("400"));
    assert!(raw(
        &server,
        b"PUT /module/a/1/a.txt HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"
    )
    .contains("400"));
    assert!(raw(
        &server,
        b"PUT /module/a/1/a.txt HTTP/1.1\r\nContent-Length: 999999999\r\n\r\nx"
    )
    .contains("400"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn audit_signature_hmac_verified() {
    let root = temp_root("sig");
    let server = start(Config {
        root: root.clone(),
        token: Some("sekret-dlugi-token-123".into()),
        upload: true,
        signing_key: Some("klucz-podpisu".into()),
        require_signature: true,
        ..Config::default()
    });
    let data = b"podpisany modul";
    // no signature -> 403
    let r = request_ext(
        &server,
        "PUT",
        "/module/sig/1.0.0/sig.txt",
        Some("sekret-dlugi-token-123"),
        data,
        &[("X-Sha256", sha256::sha256_hex(data))],
    )
    .unwrap();
    assert_eq!(r.status, 403);
    // bad signature -> 403
    let r = request_ext(
        &server,
        "PUT",
        "/module/sig/1.0.0/sig.txt",
        Some("sekret-dlugi-token-123"),
        data,
        &[
            ("X-Sha256", sha256::sha256_hex(data)),
            ("X-Signature", "hmac-sha256:00".into()),
        ],
    )
    .unwrap();
    assert_eq!(r.status, 403);
    // good HMAC -> 201
    let sig = format!(
        "hmac-sha256:{}",
        swapsrv::hmac_sha256_hex("klucz-podpisu", data)
    );
    let r = request_ext(
        &server,
        "PUT",
        "/module/sig/1.0.0/sig.txt",
        Some("sekret-dlugi-token-123"),
        data,
        &[("X-Sha256", sha256::sha256_hex(data)), ("X-Signature", sig)],
    )
    .unwrap();
    assert_eq!(r.status, 201, "{}", String::from_utf8_lossy(&r.body));
    let _ = fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn audit_symlink_escape_refused() {
    let root = temp_root("symlink");
    let outside = std::env::temp_dir().join(format!("swapsrv-outside-{}", std::process::id()));
    let _ = fs::remove_dir_all(&outside);
    fs::create_dir_all(outside.join("1.0.0")).unwrap();
    fs::write(outside.join("1.0.0/secret.txt"), b"tajne").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("evil")).unwrap();
    let server = start(Config {
        root: root.clone(),
        ..Config::default()
    });
    let r = request(&server, "GET", "/module/evil/1.0.0", None, &[]).unwrap();
    assert_ne!(r.status, 200);
    assert!(!String::from_utf8_lossy(&r.body).contains("tajne"));
    let _ = fs::remove_dir_all(root);
    let _ = fs::remove_dir_all(outside);
}

#[test]
fn nikto_audit_own_server() {
    let root = temp_root("nikto");
    let server = start(Config {
        root: root.clone(),
        token: Some("sekret-testowy-123".into()),
        upload: true,
        ..Config::default()
    });
    let findings = swapsrv::audit::nikto_audit(&server, Some("sekret-testowy-123")).unwrap();
    assert!(
        !findings
            .iter()
            .any(|x| x.level == swapsrv::audit::Level::Fail),
        "{findings:?}"
    );
    assert!(findings
        .iter()
        .any(|x| x.check == "upload bez tokenu" && x.level == swapsrv::audit::Level::Ok));
    assert!(swapsrv::audit::check_target("http://example.com", false).is_err());
}

#[test]
fn burp_proxy_forwards_and_redacts() {
    let root = temp_root("burp");
    let upstream = start(Config {
        root: root.clone(),
        ..Config::default()
    });
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let log = root.join("burp.log");
    let (up, lg) = (upstream.clone(), log.clone());
    std::thread::spawn(move || {
        let _ = swapsrv::audit::burp_proxy(&addr.to_string(), &up, Some(lg));
    });
    std::thread::sleep(std::time::Duration::from_millis(200));
    let proxy = format!("http://{addr}");
    let r = request(&proxy, "GET", "/", Some("sekret-burp"), &[]).unwrap();
    assert_eq!(r.status, 200);
    std::thread::sleep(std::time::Duration::from_millis(200));
    let text = fs::read_to_string(&log).unwrap();
    assert!(text.contains("GET / -> 200"), "{text}");
    assert!(
        !text.contains("sekret-burp"),
        "token wyciekł do logu: {text}"
    );
    assert!(text.contains("[REDACTED]"));
}

#[test]
fn artifact_kinds_publish_get_filter() {
    let root = temp_root("kinds");
    let server = start(Config {
        root: root.clone(),
        token: Some("sekret-dlugi-token-123".into()),
        upload: true,
        ..Config::default()
    });
    let tok = Some("sekret-dlugi-token-123");
    let elf: &[u8] = b"\x7fELF\x02\x01\x01\x00fake-elf-body";
    let ar: &[u8] = b"!<arch>\nlib.o/          0           0     0     100644  4         `\ncode";
    let cases: &[(&str, &str, &[u8])] = &[
        ("libwitaj.rlib", "rlib", ar),
        ("libwitaj.so", "dylib", elf),
        ("libwitaj.a", "staticlib", ar),
        ("witaj.o", "object", elf),
        ("witaj", "binary", elf),
        (
            "witaj.rdza",
            "rdza-package",
            b"package {\n    name = \"witaj\"\n}\n",
        ),
        ("modul.rs", "source", b"pub fn witaj() {}\n"),
    ];
    for (file, kind, data) in cases {
        let headers = vec![
            ("X-Sha256", sha256::sha256_hex(data)),
            ("X-Artifact-Kind", kind.to_string()),
            ("X-Artifact-Platform", "linux-x86_64".to_string()),
            ("X-Artifact-Arch", "x86_64".to_string()),
            ("X-Artifact-Rustc", "rustc 1.85.0".to_string()),
            ("X-Artifact-Abi", "gnu".to_string()),
        ];
        let r = request_ext(
            &server,
            "PUT",
            &format!("/module/witaj/1.0.0/{file}"),
            tok,
            data,
            &headers,
        )
        .unwrap();
        assert_eq!(
            r.status,
            201,
            "{kind}: {}",
            String::from_utf8_lossy(&r.body)
        );
        // nazwa zachowana (nie .rdza) poza źródłem (modul.rs -> modul.rdza)
        let stored = if *kind == "source" {
            "modul.rdza"
        } else {
            file
        };
        assert!(String::from_utf8_lossy(&r.body).contains(stored), "{kind}");
        // pobranie po rodzaju
        let r = request(
            &server,
            "GET",
            &format!("/module/witaj/1.0.0?kind={kind}&platform=linux-x86_64"),
            tok,
            &[],
        )
        .unwrap();
        assert_eq!(r.status, 200, "{kind}");
        assert_eq!(&r.body, data, "{kind}");
        assert_eq!(r.header("X-Artifact-Kind"), Some(*kind));
        assert_eq!(r.header("X-Sha256").unwrap(), sha256::sha256_hex(data));
    }
    // lista filtrowana po rodzaju i platformie
    let r = request(
        &server,
        "GET",
        "/?kind=rlib&platform=linux-x86_64",
        tok,
        &[],
    )
    .unwrap();
    let text = String::from_utf8_lossy(&r.body).into_owned();
    assert!(
        text.contains("\"kind\":\"rlib\"") && text.contains("rustc 1.85.0"),
        "{text}"
    );
    assert!(!text.contains("\"kind\":\"dylib\""), "{text}");
    let r = request(
        &server,
        "GET",
        "/?kind=rlib&platform=termux-aarch64",
        tok,
        &[],
    )
    .unwrap();
    assert!(!String::from_utf8_lossy(&r.body).contains("witaj"));
    // zły magic dla .rlib odrzucony
    let r = request_ext(
        &server,
        "PUT",
        "/module/zly/1.0.0/libzly.rlib",
        tok,
        b"nie-archiwum",
        &[("X-Sha256", sha256::sha256_hex(b"nie-archiwum"))],
    )
    .unwrap();
    assert_eq!(r.status, 400);
    // serwer trzyma binarkę bez bitu wykonywalności
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(root.join("witaj/1.0.0/witaj"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0, "mode {mode:o}");
    }
    let _ = fs::remove_dir_all(root);
}
