//! E2E: `rdza install` z indeksu w formacie `repo/termux-index.json`
//! (pakiety `.deb`, zależności debiana: puste wymaganie, `= wersja`,
//! wersja z rewizją `1.2.3-1`). Fixture budowana w teście, serwer
//! HTTP na loopbacku — bez sieci zewnętrznej. RDZA_HOME izolowane.

use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use sha2::{Digest, Sha256};

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// tar.gz z plików (ścieżka, treść, tryb).
fn tar_gz(files: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    for (path, data, mode) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(*mode);
        header.set_cksum();
        builder
            .append_data(&mut header, path, *data)
            .expect("tar append");
    }
    builder
        .into_inner()
        .expect("tar finish")
        .finish()
        .expect("gzip finish")
}

fn ar_member(name: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
        name,
        0,
        0,
        0,
        "100644",
        data.len()
    )
    .into_bytes();
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(b'\n');
    }
    out
}

/// Minimalny .deb jak z Termuxa: debian-binary + control.tar.gz
/// (control z wersją debiana `1:1.2.3-1`) + data.tar.gz z plikami
/// pod `usr/`.
fn make_deb(package: &str, debian_version: &str, files: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let control = format!(
        "Package: {package}\nVersion: {debian_version}\nArchitecture: aarch64\nDescription: {package} fixture\n"
    );
    let control_tar = tar_gz(&[("./control", control.as_bytes(), 0o644)]);
    let data_tar = tar_gz(files);
    let mut deb = b"!<arch>\n".to_vec();
    deb.extend(ar_member("debian-binary", b"2.0\n"));
    deb.extend(ar_member("control.tar.gz", &control_tar));
    deb.extend(ar_member("data.tar.gz", &data_tar));
    deb
}

fn run_rdza(home: &Path, registry: &str, args: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_rdza"))
        .args(args)
        .env("RDZA_HOME", home)
        .env("HOME", home)
        .env("RDZA_REGISTRY", registry)
        .env_remove("RDZA_TOR")
        .env_remove("RDZA_REQUIRE_SIGNATURES")
        .stdin(Stdio::null())
        .output()
        .expect("run rdza");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), text)
}

#[test]
fn install_deb_from_termux_index_with_dependency() {
    let hello_script: &[u8] = b"#!/bin/sh\necho hello-termux-fixture\n";
    let hello_deb = make_deb(
        "hello-termux",
        "1:1.2.3-1",
        &[
            ("./usr/bin/hello-termux", hello_script, 0o755),
            ("./usr/share/doc/hello-termux/README", b"fixture\n", 0o644),
        ],
    );
    let lib_deb = make_deb(
        "libhello",
        "2.0.0-3",
        &[("./usr/lib/libhello.txt", b"libhello\n", 0o644)],
    );

    let (origin, set_index) = serve_indexed(BTreeMap::from([
        ("/hello-termux.deb".to_string(), hello_deb.clone()),
        ("/libhello.deb".to_string(), lib_deb.clone()),
    ]));

    // Format dokładnie jak repo/termux-index.json: depends z pustym
    // wymaganiem i z `= wersja`, wersja indeksu z rewizją debiana.
    let index = serde_json::json!({
        "packages": [
            {
                "name": "hello-termux",
                "version": "1.2.3-1",
                "url": format!("{origin}/hello-termux.deb"),
                "sha256": sha256_hex(&hello_deb),
                "description": "Hello fixture (Termux hello-termux 1:1.2.3-1)",
                "depends": { "libhello": "" },
                "conflicts": [],
                "provides": [],
                "recommends": [],
                "suggests": ["libhello"],
                "source": "https://example.invalid/hello"
            },
            {
                "name": "libhello",
                "version": "2.0.0-3",
                "url": format!("{origin}/libhello.deb"),
                "sha256": sha256_hex(&lib_deb),
                "description": "Library fixture (Termux libhello 2.0.0-3)",
                "depends": {},
                "conflicts": [],
                "provides": [],
                "recommends": [],
                "suggests": [],
                "source": "https://example.invalid/libhello"
            }
        ]
    });
    set_index(serde_json::to_vec(&index).unwrap());

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("rdza-home");
    let registry = format!("{origin}/termux-index.json");

    let (ok, output) = run_rdza(&home, &registry, &["install", "-y", "hello-termux"]);
    assert!(ok, "rdza install failed:\n{output}");

    // Binarka zainstalowana pod wersją z indeksu (nie debiana),
    // wykonywalna i działająca.
    let bin: PathBuf = home
        .join("packages")
        .join("hello-termux")
        .join("1.2.3-1")
        .join("usr/bin/hello-termux");
    assert!(bin.is_file(), "missing installed binary {}", bin.display());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&bin).unwrap().permissions().mode();
        assert!(
            mode & 0o111 != 0,
            "installed binary not executable: {mode:o}"
        );
        let run = Command::new(&bin).output().expect("run installed binary");
        assert!(run.status.success());
        assert_eq!(
            String::from_utf8_lossy(&run.stdout).trim(),
            "hello-termux-fixture"
        );
    }
    // Zależność z pustym wymaganiem też zainstalowana.
    let lib = home
        .join("packages")
        .join("libhello")
        .join("2.0.0-3")
        .join("usr/lib/libhello.txt");
    assert!(lib.is_file(), "missing dependency file {}", lib.display());
    // Syntetyczny manifest + status znają pakiety.
    let manifest = fs::read_to_string(
        home.join("packages")
            .join("hello-termux")
            .join("1.2.3-1")
            .join("rdza.rdza"),
    )
    .unwrap();
    assert!(manifest.contains("hello-termux"), "{manifest}");
    assert!(manifest.contains("libhello"), "{manifest}");
    let (ok, output) = run_rdza(&home, &registry, &["list"]);
    assert!(ok, "rdza list failed:\n{output}");
    assert!(output.contains("hello-termux 1.2.3-1"), "{output}");
    assert!(output.contains("libhello 2.0.0-3"), "{output}");
}

#[test]
fn install_tar_gz_without_manifest_from_index() {
    let script: &[u8] = b"#!/bin/sh\necho tar-fixture\n";
    let archive = tar_gz(&[
        ("tar-tool-0.3.0/bin/tar-tool", script, 0o755),
        ("tar-tool-0.3.0/share/note.txt", b"note\n", 0o644),
    ]);
    let (origin, set_index) = serve_indexed(BTreeMap::from([(
        "/tar-tool.tar.gz".to_string(),
        archive.clone(),
    )]));
    let index = serde_json::json!({
        "packages": [{
            "name": "tar-tool",
            "version": "0.3.0",
            "url": format!("{origin}/tar-tool.tar.gz"),
            "sha256": sha256_hex(&archive),
            "description": "Tar fixture without rdza.rdza",
            "depends": {},
            "conflicts": [],
            "provides": [],
            "recommends": [],
            "suggests": [],
            "source": ""
        }]
    });
    set_index(serde_json::to_vec(&index).unwrap());

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("rdza-home");
    let registry = format!("{origin}/termux-index.json");
    let (ok, output) = run_rdza(&home, &registry, &["install", "-y", "tar-tool"]);
    assert!(ok, "rdza install tar-tool failed:\n{output}");
    let bin = home.join("packages/tar-tool/0.3.0/bin/tar-tool");
    assert!(bin.is_file(), "missing {}", bin.display());
}

/// Jak `serve`, ale indeks można dosłać po poznaniu portu
/// (URL-e pakietów w indeksie wskazują na ten sam serwer).
fn serve_indexed(routes: BTreeMap<String, Vec<u8>>) -> (String, impl Fn(Vec<u8>)) {
    use std::sync::{Arc, Mutex};
    let shared = Arc::new(Mutex::new(routes));
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().unwrap().port();
    let server_routes = Arc::clone(&shared);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let routes = Arc::clone(&server_routes);
            std::thread::spawn(move || {
                let mut request = [0u8; 4096];
                let read = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]).into_owned();
                let path = request
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .split('?')
                    .next()
                    .unwrap_or("/")
                    .to_string();
                let body = routes.lock().unwrap().get(&path).cloned();
                match body {
                    Some(body) => {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&body);
                    }
                    None => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                }
            });
        }
    });
    let set_index = move |index: Vec<u8>| {
        shared
            .lock()
            .unwrap()
            .insert("/termux-index.json".to_string(), index);
    };
    (format!("http://127.0.0.1:{port}"), set_index)
}
