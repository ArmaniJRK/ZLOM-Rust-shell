//! Regresje audytu hardening: własność modułu, podpis wiązany
//! z kontekstem, ścisłe parsowanie HTTP, config, manifest.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use swapsrv::{request, request_ext, serve_on, sha256, Config, Limits, UserAccount};

fn start(cfg: Config) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || serve_on(listener, cfg));
    format!("http://{addr}")
}

fn temp_root(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("swapsrv-hard-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn user(name: &str, token: &str) -> UserAccount {
    UserAccount {
        name: name.into(),
        token: token.into(),
        upload: true,
        limits: Limits::default(),
    }
}

fn put(server: &str, path: &str, token: &str, data: &[u8], force: bool) -> u16 {
    let mut headers = vec![
        ("X-Sha256", sha256::sha256_hex(data)),
        ("X-Keep-Extension", "1".to_string()),
    ];
    if force {
        headers.push(("X-Force", "1".to_string()));
    }
    request_ext(server, "PUT", path, Some(token), data, &headers)
        .unwrap()
        .status
}

#[test]
fn other_user_cannot_overwrite_or_extend_owned_module() {
    let root = temp_root("owner");
    let server = start(Config {
        root: root.clone(),
        upload: true,
        users: vec![
            user("alice", "token-alice-123456"),
            user("bob", "token-bob-1234567"),
        ],
        ..Config::default()
    });
    assert_eq!(
        put(
            &server,
            "/module/modul/1.0.0/modul.txt",
            "token-alice-123456",
            b"alice",
            false
        ),
        201
    );
    // Bob z --force nie nadpisze artefaktu Alice...
    assert_eq!(
        put(
            &server,
            "/module/modul/1.0.0/modul.txt",
            "token-bob-1234567",
            b"bob!!",
            true
        ),
        403
    );
    // ...ani nie dopisze własnego artefaktu do jej modułu/wersji.
    assert_eq!(
        put(
            &server,
            "/module/modul/1.0.0/extra.txt",
            "token-bob-1234567",
            b"bob",
            false
        ),
        403
    );
    // Alice dalej może publikować do własnego modułu.
    assert_eq!(
        put(
            &server,
            "/module/modul/2.0.0/modul.txt",
            "token-alice-123456",
            b"alice2",
            false
        ),
        201
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn require_signature_without_key_rejects_any_signature() {
    let root = temp_root("sig-nokey");
    let server = start(Config {
        root: root.clone(),
        upload: true,
        token: Some("token-wspolny-123456".into()),
        require_signature: true,
        signing_key: None,
        ..Config::default()
    });
    let data = b"dane";
    let r = request_ext(
        &server,
        "PUT",
        "/module/m/1.0.0/m.txt",
        Some("token-wspolny-123456"),
        data,
        &[
            ("X-Sha256", sha256::sha256_hex(data)),
            ("X-Signature", "hmac-sha256:cokolwiek".into()),
            ("X-Keep-Extension", "1".into()),
        ],
    )
    .unwrap();
    assert_eq!(r.status, 403);
    assert!(Config::from_rdza("server { require_signature = true }\n").is_err());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn signature_is_bound_to_module_and_version() {
    let root = temp_root("sig-replay");
    let server = start(Config {
        root: root.clone(),
        upload: true,
        token: Some("token-wspolny-123456".into()),
        require_signature: true,
        signing_key: Some("klucz-podpisu-123".into()),
        ..Config::default()
    });
    let data = b"ta sama tresc";
    let sig = swapsrv::artifact_signature("klucz-podpisu-123", "modul-a", "1.0.0", data);
    let headers = [
        ("X-Sha256", sha256::sha256_hex(data)),
        ("X-Signature", sig),
        ("X-Keep-Extension", "1".into()),
    ];
    // Replay tego samego podpisu dla innego modułu: odrzucony.
    let r = request_ext(
        &server,
        "PUT",
        "/module/modul-b/1.0.0/m.txt",
        Some("token-wspolny-123456"),
        data,
        &headers,
    )
    .unwrap();
    assert_eq!(r.status, 403);
    let r = request_ext(
        &server,
        "PUT",
        "/module/modul-a/1.0.0/m.txt",
        Some("token-wspolny-123456"),
        data,
        &headers,
    )
    .unwrap();
    assert_eq!(r.status, 201);
    let _ = fs::remove_dir_all(root);
}

fn raw(server: &str, bytes: &[u8]) -> String {
    let addr = server.strip_prefix("http://").unwrap();
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.write_all(bytes).unwrap();
    let mut out = String::new();
    let _ = stream.read_to_string(&mut out);
    out
}

#[test]
fn strict_http_parsing_rejects_smuggling_shapes() {
    let root = temp_root("http");
    let server = start(Config {
        root: root.clone(),
        token: Some("token-wspolny-123456".into()),
        ..Config::default()
    });
    // Gołe LF w nagłówku.
    let r = raw(
        &server,
        b"GET / HTTP/1.1\nAuthorization: Bearer token-wspolny-123456\r\n\r\n",
    );
    assert!(r.contains("400"), "{r}");
    // Duplikat Authorization.
    let r = raw(
        &server,
        b"GET / HTTP/1.1\r\nAuthorization: Bearer zly\r\nAuthorization: Bearer token-wspolny-123456\r\n\r\n",
    );
    assert!(r.contains("400"), "{r}");
    // Linia nagłówka bez dwukropka.
    let r = raw(
        &server,
        b"GET / HTTP/1.1\r\nAuthorization Bearer token-wspolny-123456\r\n\r\n",
    );
    assert!(r.contains("400"), "{r}");
    // GET z treścią.
    let r = raw(
        &server,
        b"GET / HTTP/1.1\r\nAuthorization: Bearer token-wspolny-123456\r\nContent-Length: 4\r\n\r\ndane",
    );
    assert!(r.contains("400"), "{r}");
    // Poprawne zapytanie nadal działa (schemat bearer małymi literami).
    let r = raw(
        &server,
        b"GET / HTTP/1.1\r\nauthorization: bearer token-wspolny-123456\r\n\r\n",
    );
    assert!(r.contains("200"), "{r}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn config_rejects_typos_and_reserved_names() {
    assert!(Config::from_rdza("server { uplod = true }\n").is_err());
    assert!(Config::from_rdza("serwer { bind = \"127.0.0.1:1\" }\n").is_err());
    assert!(
        Config::from_rdza("user { name = \"token\" token = \"token-uzytkownika-1\" }\n").is_err()
    );
    assert!(Config::from_rdza(
        "server { token = \"wspolny-token-123\" }\n\
         user { name = \"alice\" token = \"wspolny-token-123\" }\n"
    )
    .is_err());
}

#[test]
fn manifest_rejects_duplicates_and_foreign_owner() {
    let sha = "ab".repeat(32);
    let entry = format!(
        "artifact {{\n name = \"m\"\n version = \"1\"\n file = \"m.txt\"\n size = 1\n sha256 = \"{sha}\"\n}}\n"
    );
    assert!(swapsrv::replication::parse_manifest(&format!("{entry}{entry}")).is_err());
    let bad_owner = format!(
        "artifact {{\n name = \"m\"\n version = \"1\"\n file = \"m.txt\"\n size = 1\n sha256 = \"{sha}\"\n owner = \"../alice\"\n}}\n"
    );
    assert!(swapsrv::replication::parse_manifest(&bad_owner).is_err());
    let bad_kind = format!(
        "artifact {{\n name = \"m\"\n version = \"1\"\n file = \"m.txt\"\n size = 1\n sha256 = \"{sha}\"\n kind = \"evil\"\n}}\n"
    );
    assert!(swapsrv::replication::parse_manifest(&bad_kind).is_err());
}

#[test]
fn client_rejects_https_and_userinfo_urls() {
    assert!(request("https://127.0.0.1:7421", "GET", "/", None, &[]).is_err());
    assert!(request("http://127.0.0.1@evil.example:7421", "GET", "/", None, &[]).is_err());
    assert!(swapsrv::bind_is_loopback("127.0.0.1:7421"));
    assert!(swapsrv::bind_is_loopback("[::1]:7421"));
    assert!(!swapsrv::bind_is_loopback("0.0.0.0:7421"));
}

#[cfg(unix)]
#[test]
fn metadata_symlink_does_not_escape_root() {
    let root = temp_root("meta-symlink");
    let outside = temp_root("meta-outside");
    let dir = root.join("modul").join("1.0.0");
    fs::create_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("meta")).unwrap();
    std::os::unix::fs::symlink(outside.join("victim"), dir.join("module.rdza")).unwrap();
    fs::write(outside.join("victim"), "ORIGINAL").unwrap();
    let server = start(Config {
        root: root.clone(),
        upload: true,
        token: Some("token-wspolny-123456".into()),
        ..Config::default()
    });
    assert_eq!(
        put(
            &server,
            "/module/modul/1.0.0/modul.txt",
            "token-wspolny-123456",
            b"dane",
            false
        ),
        201
    );
    assert_eq!(
        fs::read_to_string(outside.join("victim")).unwrap(),
        "ORIGINAL"
    );
    assert!(
        fs::read_dir(&outside)
            .unwrap()
            .filter_map(|e| e.ok())
            .all(|e| e.file_name() == "victim"),
        "metadata nie może zapisać poza root"
    );
    let _ = fs::remove_dir_all(root);
    let _ = fs::remove_dir_all(outside);
}
