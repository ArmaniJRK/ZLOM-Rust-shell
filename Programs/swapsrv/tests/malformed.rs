//! Malformed wejścia: głębokie zagnieżdżenie .rdza (dawniej stack
//! overflow/abort), duplikaty, złe typy w configu/manifeście oraz
//! header injection przez metadata.

use std::fs;
use std::net::TcpListener;
use swapsrv::{format, replication, request, serve_on, Config};

#[test]
fn deeply_nested_rdza_errors_instead_of_stack_overflow() {
    let blocks = "a { ".repeat(100_000);
    assert!(format::parse(&blocks).is_err());
    let lists = format!(
        "a {{ x = {}1{} }}",
        "[".repeat(100_000),
        "]".repeat(100_000)
    );
    assert!(format::parse(&lists).is_err());
    // Rozsądne zagnieżdżenie nadal działa.
    let ok = format!("{} x = 1 {}", "a { ".repeat(10), "} ".repeat(10));
    assert!(format::parse(&ok).is_ok());
    // Config i manifest idą przez ten sam parser.
    assert!(Config::from_rdza(&blocks).is_err());
    assert!(replication::parse_manifest(&blocks).is_err());
}

#[test]
fn duplicate_key_and_duplicate_config_block_are_errors() {
    // Drugi token był po cichu ignorowany (get brał pierwszy).
    assert!(format::parse("server {\n token = \"a\"\n token = \"b\"\n}\n").is_err());
    assert!(Config::from_rdza(
        "server { bind = \"127.0.0.1:1\" }\nserver { bind = \"127.0.0.1:2\" }\n"
    )
    .is_err());
    assert!(Config::from_rdza("limits { quota_bytes = 1 }\nlimits { quota_bytes = 2 }\n").is_err());
    // Powtarzalne bloki user/artifact są zamierzone.
    assert!(Config::from_rdza(
        "user {\n name = \"a\"\n token = \"0123456789abcdef\"\n}\nuser {\n name = \"b\"\n token = \"fedcba9876543210\"\n}\n"
    )
    .is_ok());
}

#[test]
fn wrong_typed_config_values_are_errors_not_silent_defaults() {
    for src in [
        "server { bind = 123 }\n",
        "server { upload = \"yes\" }\n",
        "server { replication = 1 }\n",
        "user { name = \"a\" token = \"0123456789abcdef\" upload = \"true\" }\n",
        "limits { quota_bytes = \"duzo\" }\n",
    ] {
        assert!(Config::from_rdza(src).is_err(), "{src}");
    }
    assert!(Config::from_rdza("server { upload = true }\n").is_ok());
}

#[test]
fn manifest_size_wrong_type_is_error() {
    let sha = "a".repeat(64);
    let bad = format!(
        "artifact {{\n name = \"m\"\n version = \"1\"\n file = \"m.txt\"\n size = \"duzo\"\n sha256 = \"{sha}\"\n}}\n"
    );
    assert!(replication::parse_manifest(&bad).is_err());
    let good = format!(
        "artifact {{\n name = \"m\"\n version = \"1\"\n file = \"m.txt\"\n size = 3\n sha256 = \"{sha}\"\n}}\n"
    );
    assert_eq!(replication::parse_manifest(&good).unwrap()[0].size, 3);
}

#[test]
fn nested_block_brace_on_next_line() {
    let doc = format::parse("outer {\n inner\n {\n  x = 1\n }\n}\n").unwrap();
    assert!(doc.block("outer").unwrap().child("inner").is_some());
}

#[test]
fn serialize_deep_document_does_not_overflow() {
    // Dokument zbudowany programowo, głębszy niż limit parsera:
    // zapis jest iteracyjny. forget: Drop głębokiej struktury
    // rekuruje (parser nie dopuszcza takiej z wejścia).
    let mut block = format::Block {
        name: "a".into(),
        assignments: vec![],
        children: vec![],
        line: 0,
    };
    for _ in 0..5000 {
        block = format::Block {
            name: "a".into(),
            assignments: vec![],
            children: vec![block],
            line: 0,
        };
    }
    let doc = format::Document {
        blocks: vec![block],
    };
    let text = format::serialize(&doc);
    assert!(text.contains("a {"));
    std::mem::forget(doc);
}

#[test]
fn metadata_crlf_cannot_inject_response_headers() {
    let root = std::env::temp_dir().join(format!("swapsrv-test-{}-hdr", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("mod/1.0.0")).unwrap();
    fs::write(root.join("mod/1.0.0/mod.txt"), b"dane").unwrap();
    // signature z CRLF przez escape \r\n w .rdza.
    fs::write(
        root.join("mod/1.0.0/module.rdza"),
        "module {\n    signature = \"x\\r\\nInjected-Header: pwned\"\n}\n",
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let cfg = Config {
        root: root.clone(),
        ..Config::default()
    };
    std::thread::spawn(move || serve_on(listener, cfg));
    let server = format!("http://{addr}");
    let r = request(&server, "GET", "/module/mod/1.0.0", None, &[]).unwrap();
    assert_eq!(r.status, 200);
    assert!(
        r.header("Injected-Header").is_none(),
        "wstrzyknięty nagłówek przeszedł"
    );
    let sig = r.header("X-Signature").unwrap_or("");
    assert!(!sig.contains('\r') && !sig.contains('\n'), "{sig:?}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn client_request_rejects_crlf_in_path() {
    // Bez serwera: walidacja następuje przed połączeniem.
    assert!(request("http://127.0.0.1:1", "GET", "/x\r\nInjected: y", None, &[]).is_err());
    assert!(request("http://127.0.0.1:1", "GET /evil", "/", None, &[]).is_err());
}
