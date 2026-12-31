//! swapsrv — serwer modułów/bibliotek i klient w jednym programie.

use std::fs;
use std::path::PathBuf;
use swapsrv::{request, request_ext, serve, Config};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() {
    println!(
        "swapsrv {VERSION} — serwer modułów/bibliotek (rdzeń Rust, zero zależności)

SERWER:
  swapsrv serve [--config swapsrv.rdza] [--bind 127.0.0.1:7421]
                [--root modules] [--token TOKEN] [--allow-upload]
                [--wrappers Programs/wrappers]
  Domyślnie read-only, tylko localhost. Upload wymaga tokenu
  i flagi --allow-upload.

AUTOSTART I INDEX:
  Programy ekosystemu (zlom, cx80, rdza, cola, mouldc, translate,
  zlom-ai, zlom-edit/proc/db/dev/usb) przy starcie zapewniają
  działający lokalny SWAPSRV (health 127.0.0.1:7421, daemon w tle
  pod lockiem, pid/log w ~/.swapsrv/). Porażka = ostrzeżenie,
  program działa dalej. Wyłączenie: SWAPSRV_AUTOSTART=0 albo
  swapsrv autostart off. SWAPSRV sam siebie nie autostartuje.
  swapsrv autostart status|on|off
  swapsrv ensure               idempotentnie zapewnij serwer
  swapsrv stop                 zatrzymaj własny daemon (pidfile)
  swapsrv index [--json] [--capability X] [--search TEKST]
                [--format rdza] [--server ADRES]
  Index programów/modułów do współdzielenia: programy ekosystemu
  z wersjami, wrappery z Programs/wrappers/*.rdza (capabilities,
  publish/subscribe) i opublikowane moduły (kind/platforma/
  SHA-256/rozmiar). HTTP: GET /index (JSON, ?format=rdza,
  ?capability=X&search=Y), GET /health. Odczyt lokalny bez
  tokenu tylko z localhost; publikacja dalej token + zgoda.
  Index nie zawiera sekretów ani ścieżek domowych.

KLIENT:
  swapsrv list [--kind RODZAJ] [--platform PLATFORMA] [--server ADRES]
  swapsrv info <nazwa> [--kind RODZAJ] [--platform PLATFORMA]
  swapsrv get <nazwa> [wersja] [-o PLIK] [--kind RODZAJ]
              [--platform PLATFORMA] [--executable] [--translate]
  Rodzaje artefaktów: source, rlib, dylib (.so), staticlib (.a),
  object (.o), binary, rdza-package. Gotowe biblioteki i binarki
  zachowują nazwę; --executable ustawia bit wykonywalności po
  pobraniu (serwer trzyma 0644).
  --translate: obcy moduł (py/rb/js/kt/c/cpp) tłumaczy na Rust (Translations).
  Adres: SWAPSRV_URL, ~/.swapsrv/config.rdza, domyślnie http://127.0.0.1:7421.
  Token: SWAPSRV_TOKEN.
  swapsrv put <plik> --name NAZWA --version WERSJA [--force]
              [--kind RODZAJ] [--platform PLATFORMA] [--arch ARCH]
              [--rustc WERSJA] [--abi ABI] [--executable] [--keep-extension]
  Pliki po wyjściu z rdza/cola domyślnie dostają rozszerzenie .rdza
  (oryginalna nazwa w metadata); opt-out --keep-extension albo
  RDZA_KEEP_EXTENSION=1. Plików wykonywalnych/źródłowych nie ruszamy.
  swapsrv put <nazwa> <wersja> <plik> [--force]
  Publikowanie jest dwukierunkowe: drugi program wysyła swój moduł/
  bibliotekę do SWAPSRV. Serwer weryfikuje SHA-256, nie nadpisuje
  po cichu (409, --force wymusza), zapisuje audit log.
  Token klienta: zmienna SWAPSRV_TOKEN.

REPLIKACJA MIĘDZY SERWERAMI:
  swapsrv replicate pull [--server ADRES] [--root modules]
                        [--name MODUŁ] [--force] [--dry-run]
  swapsrv replicate push [--server ADRES] [--root modules]
                        [--name MODUŁ] [--force] [--dry-run]
  swapsrv replicate sync [--server ADRES] [--root modules] [--force]
  Pull pobiera brakujące artefakty ze zdalnego serwera do --root,
  push wysyła lokalne na zdalny (tam upload=true i token użytkownika
  z prawem publikacji), sync robi pull+push. Manifest
  GET /replication/manifest, SHA-256 weryfikowany przed zapisem,
  identyczne pomijane, inna zawartość = konflikt (nadpisuje --force),
  --dry-run tylko liczy. Token: SWAPSRV_TOKEN albo --token.
  Kod wyjścia 2 przy konfliktach/błędach pojedynczych artefaktów.
  Limity per użytkownik w configu serwera: bloki limits {{ }} i
  user {{ name, token, upload, rate_per_minute,
  transfer_bytes_per_minute, max_artifact_bytes, quota_bytes }}.

AUDYT WŁASNEGO SERWERA:
  swapsrv nikto [URL] [--i-own-this-server]
  Defensywny audyt własnego SWAPSRV: nagłówki, metody, ścieżki,
  upload bez tokenu, TLS. Domyślnie localhost; poza localhost
  wymaga --i-own-this-server i audit {{ own_server = true }}
  w ~/.swapsrv/config.rdza.
  swapsrv burp [--bind 127.0.0.1:8080] [--server ADRES] [--log PLIK]
  Proxy-audyt własnego ruchu: loguje metodę, ścieżkę, status i czas,
  tokeny redaguje. Klienta ustaw na adres proxy.

Katalog modułów: modules/<nazwa>/<wersja>/<plik>
  opcjonalnie module.rdza z blokiem module {{ description, signature }}.
Integracja RDZA: rdza repo add http://127.0.0.1:7421
Tor: serwer słucha na localhost; onion wystawiasz zewnętrznym torem
  (HiddenServicePort 80 127.0.0.1:7421), klient RDZA przez --tor."
    );
}

struct Args {
    pos: Vec<String>,
    config: Option<String>,
    bind: Option<String>,
    root: Option<String>,
    token: Option<String>,
    server: String,
    output: Option<String>,
    allow_upload: bool,
    force: bool,
    name: Option<String>,
    version: Option<String>,
    signature: Option<String>,
    translate: bool,
    keep_extension: bool,
    own_server: bool,
    log: Option<String>,
    kind: Option<String>,
    platform: Option<String>,
    arch: Option<String>,
    rustc: Option<String>,
    abi: Option<String>,
    executable: bool,
    dry_run: bool,
    wrappers: Option<String>,
    json: bool,
    capability: Option<String>,
    search: Option<String>,
    format: Option<String>,
}

fn parse_args(argv: &[String]) -> Args {
    let mut a = Args {
        pos: Vec::new(),
        config: None,
        bind: None,
        root: None,
        token: std::env::var("SWAPSRV_TOKEN")
            .ok()
            .filter(|s| !s.is_empty()),
        server: std::env::var("SWAPSRV_URL")
            .or_else(|_| std::env::var("SWAPSRV_SERVER"))
            .unwrap_or_else(|_| {
                user_config_url().unwrap_or_else(|| "http://127.0.0.1:7421".into())
            }),
        output: None,
        allow_upload: false,
        force: false,
        name: None,
        version: None,
        signature: None,
        translate: false,
        keep_extension: std::env::var("RDZA_KEEP_EXTENSION")
            .map(|v| v == "1")
            .unwrap_or(false),
        own_server: false,
        log: None,
        kind: None,
        platform: None,
        arch: None,
        rustc: None,
        abi: None,
        executable: false,
        dry_run: false,
        wrappers: None,
        json: false,
        capability: None,
        search: None,
        format: None,
    };
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--config" => {
                i += 1;
                a.config = argv.get(i).cloned();
            }
            "--bind" => {
                i += 1;
                a.bind = argv.get(i).cloned();
            }
            "--root" => {
                i += 1;
                a.root = argv.get(i).cloned();
            }
            "--token" => {
                i += 1;
                a.token = argv.get(i).cloned();
            }
            "--server" => {
                i += 1;
                if let Some(v) = argv.get(i) {
                    a.server = v.clone();
                }
            }
            "-o" | "--output" => {
                i += 1;
                a.output = argv.get(i).cloned();
            }
            "--allow-upload" => a.allow_upload = true,
            "--translate" => a.translate = true,
            "--keep-extension" => a.keep_extension = true,
            "--i-own-this-server" => a.own_server = true,
            "--log" => {
                i += 1;
                a.log = argv.get(i).cloned();
            }
            "--force" => a.force = true,
            "--kind" => {
                i += 1;
                a.kind = argv.get(i).cloned();
            }
            "--platform" => {
                i += 1;
                a.platform = argv.get(i).cloned();
            }
            "--arch" => {
                i += 1;
                a.arch = argv.get(i).cloned();
            }
            "--rustc" => {
                i += 1;
                a.rustc = argv.get(i).cloned();
            }
            "--abi" => {
                i += 1;
                a.abi = argv.get(i).cloned();
            }
            "--executable" => a.executable = true,
            "--dry-run" => a.dry_run = true,
            "--wrappers" => {
                i += 1;
                a.wrappers = argv.get(i).cloned();
            }
            "--json" => a.json = true,
            "--capability" => {
                i += 1;
                a.capability = argv.get(i).cloned();
            }
            "--search" => {
                i += 1;
                a.search = argv.get(i).cloned();
            }
            "--format" => {
                i += 1;
                a.format = argv.get(i).cloned();
            }
            "--name" => {
                i += 1;
                a.name = argv.get(i).cloned();
            }
            "--version" => {
                i += 1;
                a.version = argv.get(i).cloned();
            }
            "--signature" => {
                i += 1;
                a.signature = argv.get(i).cloned();
            }
            other => a.pos.push(other.to_string()),
        }
        i += 1;
    }
    a
}

/// ~/.swapsrv/config.rdza: client { url = "..." } albo server { bind }
fn user_config_url() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let text = fs::read_to_string(format!("{home}/.swapsrv/config.rdza")).ok()?;
    let doc = swapsrv::format::parse(&text).ok()?;
    if let Some(c) = doc.block("client") {
        if let Some(u) = c.get_str("url") {
            return Some(u.to_string());
        }
    }
    doc.block("server")
        .and_then(|s| s.get_str("bind"))
        .map(|b| format!("http://{b}"))
}

/// Auto-tłumaczenie obcego modułu na Rust (Translations) po pobraniu.
fn translate_downloaded(out: &str, body: &[u8]) {
    use translations::Language;
    let lang = match PathBuf::from(out).extension().and_then(|e| e.to_str()) {
        Some("py") => Some(Language::Python),
        Some("rb") => Some(Language::Ruby),
        Some("js") | Some("mjs") => Some(Language::JavaScript),
        Some("kt") | Some("kts") => Some(Language::Kotlin),
        Some("c") | Some("h") => Some(Language::C),
        Some("cpp") | Some("cc") | Some("cxx") => Some(Language::Cpp),
        _ => None,
    };
    let Some(lang) = lang else {
        println!("translate: {out} już Rust albo nieznany język, pomijam");
        return;
    };
    let source = String::from_utf8_lossy(body);
    match translations::to_rust(&source, lang) {
        Ok(rust) => {
            let rs = format!("{}.rs", out.rsplit_once('.').map(|(a, _)| a).unwrap_or(out));
            write_download(&rs, rust.as_bytes()).unwrap_or_else(|e| fail(e));
            println!("translate: {out} -> {rs} (auto-tłumaczenie na Rust)");
        }
        Err(e) => fail(format!("translate: {e}")),
    }
}

/// Zapis pobranego artefaktu bez podążania za symlinkiem:
/// podstawiony link w katalogu roboczym nie przekieruje zapisu.
fn write_download(path: &str, data: &[u8]) -> Result<(), String> {
    let path = PathBuf::from(path);
    if path
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink() || !m.is_file())
        .unwrap_or(false)
    {
        return Err(format!(
            "{}: symlink/nie-zwykły plik odrzucony",
            path.display()
        ));
    }
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o644);
        #[cfg(any(target_os = "linux", target_os = "android"))]
        opts.custom_flags(0o400_000 | 0o4000);
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        opts.custom_flags(0x0100 | 0o4000);
    }
    use std::io::Write as _;
    let mut file = opts.open(&path).map_err(|e| e.to_string())?;
    file.write_all(data).map_err(|e| e.to_string())
}

fn fail(msg: String) -> ! {
    eprintln!("swapsrv: {msg}");
    std::process::exit(1);
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.is_empty() || argv[0] == "--help" || argv[0] == "-h" || argv[0] == "help" {
        usage();
        return;
    }
    if argv[0] == "--version" || argv[0] == "-V" {
        println!("swapsrv {VERSION}");
        return;
    }
    let cmd = argv[0].clone();
    let args = parse_args(&argv[1..]);
    match cmd.as_str() {
        "serve" => {
            let mut cfg = Config::default();
            let config_path = args.config.clone().unwrap_or_else(|| "swapsrv.rdza".into());
            if let Ok(text) = fs::read_to_string(&config_path) {
                cfg = Config::from_rdza(&text)
                    .unwrap_or_else(|e| fail(format!("{config_path}: {e}")));
            } else if args.config.is_some() {
                fail(format!("nie mogę czytać {config_path}"));
            }
            if let Some(b) = args.bind {
                cfg.bind = b;
            }
            if let Some(r) = args.root {
                cfg.root = PathBuf::from(r);
            }
            if args.token.is_some() {
                cfg.token = args.token.clone();
            }
            if args.allow_upload {
                cfg.upload = true;
            }
            if let Some(w) = &args.wrappers {
                cfg.wrappers = Some(PathBuf::from(w));
            }
            if cfg.audit_log.is_none() {
                cfg.audit_log = Some(PathBuf::from("swapsrv-audit.log"));
            }
            if cfg.token.as_deref().map(|t| t.len() < 16).unwrap_or(false) {
                eprintln!("swapsrv: UWAGA token krótszy niż 16 znaków");
            }
            if !swapsrv::bind_is_loopback(&cfg.bind) && cfg.token.is_none() && cfg.users.is_empty()
            {
                fail("bind poza localhost wymaga tokenu albo użytkowników w configu".into());
            }
            if cfg.upload && cfg.token.is_none() && cfg.users.is_empty() {
                fail("upload wymaga tokenu (--token, token albo user w configu)".into());
            }
            for u in &cfg.users {
                if u.token.len() < 16 {
                    eprintln!(
                        "swapsrv: UWAGA token użytkownika {} krótszy niż 16 znaków",
                        u.name
                    );
                }
            }
            if let Err(e) = serve(cfg) {
                fail(e);
            }
        }
        "list" => {
            let mut q = String::new();
            if let Some(k) = &args.kind {
                q.push_str(&format!("{}kind={k}", if q.is_empty() { "?" } else { "&" }));
            }
            if let Some(p) = &args.platform {
                q.push_str(&format!(
                    "{}platform={p}",
                    if q.is_empty() { "?" } else { "&" }
                ));
            }
            match request(
                &args.server,
                "GET",
                &format!("/{q}"),
                args.token.as_deref(),
                &[],
            ) {
                Ok(r) if r.status == 200 => println!("{}", String::from_utf8_lossy(&r.body)),
                Ok(r) => fail(format!(
                    "HTTP {}: {}",
                    r.status,
                    String::from_utf8_lossy(&r.body)
                )),
                Err(e) => fail(e),
            }
        }
        "info" => {
            let Some(name) = args.pos.first() else {
                fail("usage: swapsrv info <nazwa>".into())
            };
            match request(
                &args.server,
                "GET",
                &format!("/module/{name}"),
                args.token.as_deref(),
                &[],
            ) {
                Ok(r) if r.status == 200 => println!("{}", String::from_utf8_lossy(&r.body)),
                Ok(r) => fail(format!(
                    "HTTP {}: {}",
                    r.status,
                    String::from_utf8_lossy(&r.body)
                )),
                Err(e) => fail(e),
            }
        }
        "get" => {
            let Some(name) = args.pos.first() else {
                fail("usage: swapsrv get <nazwa> [wersja] [-o PLIK]".into())
            };
            // bez wersji: najnowsza z metadata (ostatnia posortowana)
            let version = match args.pos.get(1) {
                Some(v) => v.clone(),
                None => {
                    let r = request(
                        &args.server,
                        "GET",
                        &format!("/module/{name}"),
                        args.token.as_deref(),
                        &[],
                    )
                    .unwrap_or_else(|e| fail(e));
                    if r.status != 200 {
                        fail(format!("HTTP {}", r.status));
                    }
                    let text = String::from_utf8_lossy(&r.body).into_owned();
                    text.rsplit("\"version\":\"")
                        .next()
                        .and_then(|s| s.split('"').next())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| fail("brak wersji w metadata".into()))
                }
            };
            let mut q = String::new();
            if let Some(k) = &args.kind {
                q.push_str(&format!("{}kind={k}", if q.is_empty() { "?" } else { "&" }));
            }
            if let Some(p) = &args.platform {
                q.push_str(&format!(
                    "{}platform={p}",
                    if q.is_empty() { "?" } else { "&" }
                ));
            }
            match request(
                &args.server,
                "GET",
                &format!("/module/{name}/{version}{q}"),
                args.token.as_deref(),
                &[],
            ) {
                Ok(r) if r.status == 200 => {
                    let sha = swapsrv::sha256::sha256_hex(&r.body);
                    // Brak nagłówka = brak weryfikacji integralności:
                    // prawdziwy SWAPSRV zawsze go wysyła.
                    match r.header("X-Sha256") {
                        Some(expected) if expected == sha => {}
                        Some(expected) => fail(format!(
                            "SHA-256 niezgodne: serwer {expected}, pobrane {sha}"
                        )),
                        None => fail("serwer nie wysłał X-Sha256, odmawiam pobrania".into()),
                    }
                    let out = args.output.clone().unwrap_or_else(|| {
                        r.header("Content-Disposition")
                            .and_then(|h| h.split("filename=\"").nth(1))
                            .and_then(|s| s.split('"').next())
                            .map(|f| f.rsplit(['/', '\\']).next().unwrap_or("module.bin"))
                            // Nazwa z serwera: tylko bezpieczna nazwa
                            // pliku (nie ".bashrc"/"swapsrv.rdza" z kropką
                            // na początku ani znaki specjalne).
                            .filter(|f| {
                                !f.starts_with('.')
                                    && f.len() <= 128
                                    && !f.contains("..")
                                    && f.chars().all(|c| {
                                        c.is_ascii_alphanumeric()
                                            || matches!(c, '.' | '-' | '_' | '+')
                                    })
                            })
                            .unwrap_or("module.bin")
                            .to_string()
                    });
                    write_download(&out, &r.body).unwrap_or_else(|e| fail(e));
                    // Bit wykonywalności tylko na jawne życzenie użytkownika.
                    #[cfg(unix)]
                    if args.executable {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(&out, fs::Permissions::from_mode(0o755));
                    }
                    println!(
                        "{name} {version} -> {out} ({} B, sha256 {sha})",
                        r.body.len()
                    );
                    if args.translate {
                        translate_downloaded(&out, &r.body);
                    }
                }
                Ok(r) => fail(format!(
                    "HTTP {}: {}",
                    r.status,
                    String::from_utf8_lossy(&r.body)
                )),
                Err(e) => fail(e),
            }
        }
        "put" => {
            // swapsrv put <plik> --name N --version V  albo  put <nazwa> <wersja> <plik>
            let (name, version, file) = if args.pos.len() >= 3 {
                (
                    args.pos[0].clone(),
                    args.pos[1].clone(),
                    args.pos[2].clone(),
                )
            } else if args.pos.len() == 1 {
                let file = args.pos[0].clone();
                let name = args.name.clone().unwrap_or_else(|| {
                    PathBuf::from(&file)
                        .file_stem()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "module".into())
                });
                let version = args.version.clone().unwrap_or_else(|| "0.1.0".into());
                (name, version, file)
            } else {
                fail("usage: swapsrv put <plik> --name NAZWA --version WERSJA [--force]".into());
            };
            let data = {
                let meta = fs::metadata(&file).unwrap_or_else(|e| fail(e.to_string()));
                if !meta.is_file() {
                    fail(format!("{file}: nie jest zwykłym plikiem"));
                }
                if meta.len() > 64 * 1024 * 1024 {
                    fail(format!(
                        "{file}: {} B przekracza limit serwera 64 MiB",
                        meta.len()
                    ));
                }
                fs::read(&file).unwrap_or_else(|e| fail(e.to_string()))
            };
            let base = PathBuf::from(&file)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "module.bin".into());
            let mut headers = vec![("X-Sha256", swapsrv::sha256::sha256_hex(&data))];
            if args.force {
                headers.push(("X-Force", "1".to_string()));
            }
            if args.keep_extension {
                headers.push(("X-Keep-Extension", "1".to_string()));
            }
            if let Some(k) = &args.kind {
                headers.push(("X-Artifact-Kind", k.clone()));
            }
            if let Some(p) = &args.platform {
                headers.push(("X-Artifact-Platform", p.clone()));
            }
            if let Some(v) = &args.arch {
                headers.push(("X-Artifact-Arch", v.clone()));
            }
            // Dla .rlib wersja rustc jest krytyczna (ABI niestabilne).
            let rustc_v = args.rustc.clone().or_else(|| {
                if base.ends_with(".rlib") {
                    std::process::Command::new("rustc")
                        .arg("--version")
                        .output()
                        .ok()
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                } else {
                    None
                }
            });
            if let Some(v) = rustc_v {
                headers.push(("X-Artifact-Rustc", v));
            }
            if let Some(v) = &args.abi {
                headers.push(("X-Artifact-Abi", v.clone()));
            }
            if args.executable {
                headers.push(("X-Executable", "1".to_string()));
            }
            if let Ok(key) = std::env::var("SWAPSRV_SIGN_KEY") {
                if !key.is_empty() {
                    headers.push((
                        "X-Signature",
                        swapsrv::artifact_signature(&key, &name, &version, &data),
                    ));
                }
            } else if let Some(sig) = &args.signature {
                headers.push(("X-Signature", sig.clone()));
            }
            match request_ext(
                &args.server,
                "PUT",
                &format!("/module/{name}/{version}/{base}"),
                args.token.as_deref(),
                &data,
                &headers,
            ) {
                Ok(r) if r.status == 201 => println!("{}", String::from_utf8_lossy(&r.body)),
                Ok(r) => fail(format!(
                    "HTTP {}: {}",
                    r.status,
                    String::from_utf8_lossy(&r.body)
                )),
                Err(e) => fail(e),
            }
        }
        "replicate" | "sync" => {
            // swapsrv replicate pull|push|sync; samo sync = dwukierunkowo
            let mode = if cmd == "sync" {
                "sync"
            } else {
                match args.pos.first().map(|s| s.as_str()) {
                    Some(m @ ("pull" | "push" | "sync")) => m,
                    _ => fail("usage: swapsrv replicate pull|push|sync [--server ADRES] [--root modules] [--force] [--dry-run]".into()),
                }
            };
            let root = PathBuf::from(args.root.clone().unwrap_or_else(|| "modules".into()));
            let opts = swapsrv::replication::SyncOptions {
                force: args.force,
                dry_run: args.dry_run,
                only_name: args.name.clone(),
            };
            let result = match mode {
                "pull" => swapsrv::replication::replicate_pull(
                    &root,
                    &args.server,
                    args.token.as_deref(),
                    &opts,
                ),
                "push" => swapsrv::replication::replicate_push(
                    &root,
                    &args.server,
                    args.token.as_deref(),
                    &opts,
                ),
                _ => swapsrv::replication::replicate_sync(
                    &root,
                    &args.server,
                    args.token.as_deref(),
                    &opts,
                ),
            };
            match result {
                Ok(report) => {
                    println!(
                        "replicate {mode} {} <-> {}: {}",
                        args.server,
                        root.display(),
                        report.summary()
                    );
                    if !report.is_clean() {
                        std::process::exit(2);
                    }
                }
                Err(e) => fail(format!("replicate {mode}: {e}")),
            }
        }
        "autostart" => {
            match args.pos.first().map(|s| s.as_str()) {
                Some("status") | None => {
                    println!("{}", swapsrv::swapsrv_autostart::status_text());
                }
                Some("on") => {
                    match swapsrv::swapsrv_autostart::set_autostart_config(true) {
                        Ok(path) => println!(
                            "autostart SWAPSRV: on (zapisane w {}; wyłącz: swapsrv autostart off albo SWAPSRV_AUTOSTART=0)",
                            path.display()
                        ),
                        Err(e) => fail(e),
                    }
                }
                Some("off") => {
                    match swapsrv::swapsrv_autostart::set_autostart_config(false) {
                        Ok(path) => println!(
                            "autostart SWAPSRV: off (zapisane w {}; działający daemon zatrzymaj: swapsrv stop)",
                            path.display()
                        ),
                        Err(e) => fail(e),
                    }
                }
                Some(other) => fail(format!(
                    "autostart: nieznana akcja {other:?} (status|on|off)"
                )),
            }
        }
        "ensure" => {
            use swapsrv::swapsrv_autostart::EnsureOutcome;
            match swapsrv::swapsrv_autostart::ensure_server() {
                EnsureOutcome::AlreadyRunning => {
                    println!("SWAPSRV już działa ({})", swapsrv::swapsrv_autostart::configured_bind())
                }
                EnsureOutcome::Started(pid) => println!(
                    "SWAPSRV wystartował w tle (pid {pid}, {}, pid/log w ~/.swapsrv/)",
                    swapsrv::swapsrv_autostart::configured_bind()
                ),
                EnsureOutcome::Disabled => {
                    println!("autostart SWAPSRV wyłączony (SWAPSRV_AUTOSTART=0 albo config); włącz: swapsrv autostart on");
                    std::process::exit(3);
                }
                EnsureOutcome::RemoteConfigured => {
                    println!("SWAPSRV_URL wskazuje zdalny serwer; lokalnego daemona nie startuję");
                    std::process::exit(3);
                }
                EnsureOutcome::NotFound => {
                    fail("binarki swapsrv nie ma w PATH ani obok programu".into())
                }
                EnsureOutcome::Failed(reason) => fail(reason),
            }
        }
        "stop" => match swapsrv::swapsrv_autostart::stop_daemon() {
            Ok(text) => println!("{text}"),
            Err(e) => fail(e),
        },
        "index" => {
            // Najpierw serwer (GET /index), bez serwera index
            // lokalny z wrapperów i root modułów.
            let mut query = String::new();
            let mut add = |key: &str, value: &str| {
                query.push_str(if query.is_empty() { "?" } else { "&" });
                query.push_str(&format!("{key}={}", value.replace(' ', "%20")));
            };
            if let Some(c) = &args.capability {
                add("capability", c);
            }
            if let Some(t) = &args.search {
                add("search", t);
            }
            if args.format.as_deref() == Some("rdza") {
                add("format", "rdza");
            }
            let from_server = request(&args.server, "GET", &format!("/index{query}"), None, &[])
                .ok()
                .filter(|r| r.status == 200)
                .map(|r| String::from_utf8_lossy(&r.body).into_owned());
            match from_server {
                Some(body) if args.json || args.format.as_deref() == Some("rdza") => {
                    println!("{body}");
                }
                Some(body) => {
                    // Czytelna lista z JSON-a serwera: nazwy programów.
                    let names = swapsrv::swapsrv_autostart::parse_index_program_names(&body);
                    println!(
                        "index SWAPSRV ({}): {} programów: {}",
                        args.server,
                        names.len(),
                        names.join(", ")
                    );
                    println!("pełny index: swapsrv index --json");
                }
                None => {
                    let root = PathBuf::from(args.root.clone().unwrap_or_else(|| {
                        swapsrv::swapsrv_autostart::swapsrv_home()
                            .join("modules")
                            .to_string_lossy()
                            .into_owned()
                    }));
                    let wrappers = swapsrv::index::find_wrappers_dir(
                        args.wrappers.as_deref().map(std::path::Path::new),
                    );
                    let idx = swapsrv::index::build_index(&root, wrappers.as_deref());
                    let filtered = swapsrv::index::filter_index(
                        &idx,
                        args.capability.as_deref(),
                        args.search.as_deref(),
                    );
                    if args.json {
                        println!("{}", swapsrv::index::index_json(&filtered));
                    } else if args.format.as_deref() == Some("rdza") {
                        print!("{}", swapsrv::index::index_rdza(&filtered));
                    } else {
                        println!("(serwer niedostępny — index lokalny)");
                        println!("{}", swapsrv::index::index_text(&filtered));
                    }
                }
            }
        }
        "mould" => {
            let mut margs = vec![args.pos.first().cloned().unwrap_or_default()];
            if let Some(f) = args.pos.get(1) {
                margs.push(f.clone());
            }
            match swapsrv::mould_core::mould_command(&margs) {
                Ok(text) => print!("{text}"),
                Err(e) => fail(e),
            }
        }
        "nikto" => {
            let target = args
                .pos
                .first()
                .cloned()
                .unwrap_or_else(|| args.server.clone());
            if let Err(e) = swapsrv::audit::check_target(&target, args.own_server) {
                fail(e);
            }
            match swapsrv::audit::nikto_audit(&target, args.token.as_deref()) {
                Ok(findings) => {
                    swapsrv::audit::print_findings(&findings);
                    if findings
                        .iter()
                        .any(|x| x.level == swapsrv::audit::Level::Fail)
                    {
                        std::process::exit(2);
                    }
                }
                Err(e) => fail(e),
            }
        }
        "burp" => {
            let bind = args.bind.clone().unwrap_or_else(|| "127.0.0.1:8080".into());
            if let Err(e) = swapsrv::audit::check_target(&args.server, args.own_server) {
                fail(e);
            }
            if let Err(e) =
                swapsrv::audit::burp_proxy(&bind, &args.server, args.log.clone().map(PathBuf::from))
            {
                fail(e);
            }
        }
        other => fail(format!("nieznana komenda {other}, zobacz swapsrv --help")),
    }
}
