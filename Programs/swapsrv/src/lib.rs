//! SWAPSRV — serwer modułów/bibliotek, rdzeń Rust, zero zależności.
//!
//! Udostępnia moduły z katalogu przez TCP (podzbiór HTTP/1.1):
//! lista, metadata JSON i pobieranie artefaktu z nagłówkiem SHA-256.
//! Domyślnie read-only i tylko localhost; upload wymaga tokenu
//! i jawnej flagi zgody `--allow-upload`.

pub mod format;
pub mod sha256;

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: String,
    pub root: PathBuf,
    pub token: Option<String>,
    pub upload: bool,
    pub audit_log: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            bind: "127.0.0.1:7421".into(),
            root: PathBuf::from("modules"),
            token: None,
            upload: false,
            audit_log: None,
        }
    }
}

impl Config {
    /// Config z pliku swapsrv.rdza (format .rdza):
    /// server { bind = "127.0.0.1:7421" root = "modules" token = "" upload = false }
    pub fn from_rdza(text: &str) -> Result<Config, String> {
        let doc = format::parse(text)?;
        let mut cfg = Config::default();
        if let Some(s) = doc.block("server") {
            if let Some(v) = s.get_str("bind") {
                cfg.bind = v.to_string();
            }
            if let Some(v) = s.get_str("root") {
                cfg.root = PathBuf::from(v);
            }
            if let Some(v) = s.get_str("token") {
                if !v.is_empty() {
                    cfg.token = Some(v.to_string());
                }
            }
            if let Some(v) = s.get_bool("upload") {
                cfg.upload = v;
            }
            if let Some(v) = s.get_str("audit_log") {
                if !v.is_empty() {
                    cfg.audit_log = Some(PathBuf::from(v));
                }
            }
        }
        Ok(cfg)
    }
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s != "."
        && s != ".."
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

#[derive(Debug, Clone)]
pub struct VersionInfo {
    pub version: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
    pub signature: String,
    pub description: String,
    pub language: String,
}

fn payload_file(dir: &Path) -> Option<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .filter(|p| p.file_name().map(|n| n != "module.rdza").unwrap_or(true))
        .collect();
    files.sort();
    files.into_iter().next()
}

fn version_info(root: &Path, name: &str, version: &str) -> Option<VersionInfo> {
    let dir = root.join(name).join(version);
    let file = payload_file(&dir)?;
    let data = fs::read(&file).ok()?;
    let mut signature = String::new();
    let mut description = String::new();
    let mut language = String::new();
    if let Ok(meta) = fs::read_to_string(dir.join("module.rdza")) {
        if let Ok(doc) = format::parse(&meta) {
            if let Some(m) = doc.block("module") {
                signature = m.get_str("signature").unwrap_or("").to_string();
                description = m.get_str("description").unwrap_or("").to_string();
                language = m.get_str("language").unwrap_or("").to_string();
            }
        }
    }
    if language.is_empty() {
        language = match file.extension().and_then(|e| e.to_str()) {
            Some("py") => "python",
            Some("rb") => "ruby",
            Some("js") | Some("mjs") => "node",
            Some("kt") | Some("kts") => "kotlin",
            Some("c") | Some("h") => "c",
            Some("cpp") | Some("cc") | Some("cxx") => "cpp",
            Some("rs") => "rust",
            _ => "",
        }
        .to_string();
    }
    Some(VersionInfo {
        version: version.to_string(),
        file: file.file_name()?.to_string_lossy().into_owned(),
        size: data.len() as u64,
        sha256: sha256::sha256_hex(&data),
        signature,
        description,
        language,
    })
}

pub fn list_modules(root: &Path) -> Vec<(String, Vec<VersionInfo>)> {
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(root) {
        let mut names: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| valid_name(n))
            .collect();
        names.sort();
        for name in names {
            let mut versions = Vec::new();
            if let Ok(ventries) = fs::read_dir(root.join(&name)) {
                let mut vs: Vec<String> = ventries
                    .filter_map(|e| e.ok())
                    .filter(|e| e.path().is_dir())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| valid_name(n))
                    .collect();
                vs.sort();
                for v in vs {
                    if let Some(info) = version_info(root, &name, &v) {
                        versions.push(info);
                    }
                }
            }
            if !versions.is_empty() {
                out.push((name, versions));
            }
        }
    }
    out
}

fn json_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

fn module_json(name: &str, versions: &[VersionInfo]) -> String {
    let vs: Vec<String> = versions
        .iter()
        .map(|v| {
            format!(
                "{{\"version\":\"{}\",\"file\":\"{}\",\"size\":{},\"sha256\":\"{}\",\"signature\":\"{}\",\"description\":\"{}\",\"language\":\"{}\"}}",
                json_escape(&v.version),
                json_escape(&v.file),
                v.size,
                v.sha256,
                json_escape(&v.signature),
                json_escape(&v.description),
                json_escape(&v.language)
            )
        })
        .collect();
    format!(
        "{{\"name\":\"{}\",\"versions\":[{}]}}",
        json_escape(name),
        vs.join(",")
    )
}

struct Request {
    method: String,
    path: String,
    token: Option<String>,
    sha256: Option<String>,
    signature: Option<String>,
    force: bool,
    keep_extension: bool,
    body: Vec<u8>,
}

fn audit(cfg: &Config, event: &str) {
    if let Some(path) = &cfg.audit_log {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{ts} {event}");
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.lines();
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut token = None;
    let mut sha256 = None;
    let mut signature = None;
    let mut force = false;
    let mut keep_extension = false;
    let mut content_length = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            match k.as_str() {
                "authorization" => {
                    token = v.strip_prefix("Bearer ").map(|s| s.to_string());
                }
                "x-swap-token" => token = Some(v.to_string()),
                "x-sha256" => sha256 = Some(v.to_string()),
                "x-signature" => signature = Some(v.to_string()),
                "x-force" => force = v == "1" || v.eq_ignore_ascii_case("true"),
                "x-keep-extension" => keep_extension = v == "1" || v.eq_ignore_ascii_case("true"),
                "content-length" => content_length = v.parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    if content_length > 512 * 1024 * 1024 {
        return None;
    }
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_length);
    Some(Request {
        method,
        path,
        token,
        sha256,
        signature,
        force,
        keep_extension,
        body,
    })
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn respond(stream: &mut TcpStream, status: &str, ctype: &str, body: &[u8], extra: &[(&str, String)]) {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

fn authorized(cfg: &Config, req: &Request) -> bool {
    match &cfg.token {
        None => true,
        Some(t) => req.token.as_deref() == Some(t.as_str()),
    }
}

fn handle(cfg: &Config, stream: &mut TcpStream) {
    let Some(req) = read_request(stream) else {
        respond(stream, "400 Bad Request", "text/plain", b"bad request\n", &[]);
        return;
    };
    let path = req.path.split('?').next().unwrap_or("/").to_string();
    let seg: Vec<&str> = path.trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();

    // GET / — lista modułów (publiczna, bez artefaktów)
    if req.method == "GET" && seg.is_empty() {
        let mods = list_modules(&cfg.root);
        let items: Vec<String> = mods
            .iter()
            .map(|(n, vs)| module_json(n, vs))
            .collect();
        let body = format!("{{\"server\":\"swapsrv\",\"modules\":[{}]}}", items.join(","));
        respond(stream, "200 OK", "application/json", body.as_bytes(), &[]);
        return;
    }

    if seg.first() == Some(&"module") && seg.len() >= 2 {
        if !authorized(cfg, &req) {
            audit(cfg, &format!("auth-fail {} {}", req.method, path));
            respond(stream, "401 Unauthorized", "text/plain", b"token required\n", &[]);
            return;
        }
        let name = seg[1];
        if !valid_name(name) {
            respond(stream, "400 Bad Request", "text/plain", b"bad module name\n", &[]);
            return;
        }
        match (req.method.as_str(), seg.len()) {
            // GET /module/<name> — metadata
            ("GET", 2) => {
                let mods = list_modules(&cfg.root);
                if let Some((_, vs)) = mods.iter().find(|(n, _)| n == name) {
                    let body = module_json(name, vs);
                    respond(stream, "200 OK", "application/json", body.as_bytes(), &[]);
                } else {
                    respond(stream, "404 Not Found", "text/plain", b"no such module\n", &[]);
                }
            }
            // GET /module/<name>/<version> — pobranie artefaktu
            ("GET", 3) => {
                let version = seg[2];
                if !valid_name(version) {
                    respond(stream, "400 Bad Request", "text/plain", b"bad version\n", &[]);
                    return;
                }
                match version_info(&cfg.root, name, version) {
                    Some(info) => {
                        audit(cfg, &format!("download {name}/{version}"));
                        let data = fs::read(cfg.root.join(name).join(version).join(&info.file))
                            .unwrap_or_default();
                        respond(
                            stream,
                            "200 OK",
                            "application/octet-stream",
                            &data,
                            &[
                                ("X-Sha256", info.sha256.clone()),
                                ("X-Signature", info.signature.clone()),
                                (
                                    "Content-Disposition",
                                    format!("attachment; filename=\"{}\"", info.file),
                                ),
                            ],
                        );
                    }
                    None => {
                        respond(stream, "404 Not Found", "text/plain", b"no such version\n", &[])
                    }
                }
            }
            // PUT /module/<name>/<version>/<file> — upload, tylko token + zgoda
            ("PUT", 4) => {
                if !cfg.upload {
                    respond(
                        stream,
                        "403 Forbidden",
                        "text/plain",
                        b"upload disabled: start with --allow-upload\n",
                        &[],
                    );
                    return;
                }
                if cfg.token.is_none() {
                    respond(
                        stream,
                        "403 Forbidden",
                        "text/plain",
                        b"upload requires token in config\n",
                        &[],
                    );
                    return;
                }
                let (version, file) = (seg[2], seg[3]);
                if !valid_name(version) || !valid_name(file) {
                    respond(stream, "400 Bad Request", "text/plain", b"bad path\n", &[]);
                    return;
                }
                let actual = sha256::sha256_hex(&req.body);
                if let Some(expected) = &req.sha256 {
                    if expected != &actual {
                        audit(cfg, &format!("publish-reject-checksum {name}/{version}"));
                        respond(stream, "400 Bad Request", "text/plain", b"sha256 mismatch\n", &[]);
                        return;
                    }
                }
                // Zasada Armaniego: pliki po wyjściu z rdza/cola i moduły
                // SWAPSRV domyślnie dostają rozszerzenie .rdza (oryginalna
                // nazwa w metadata), opt-out X-Keep-Extension / --keep-extension.
                // Nie dotyczy plików wykonywalnych bez rozszerzenia.
                let stored_file = if req.keep_extension
                    || file.ends_with(".rdza")
                    || !file.contains('.')
                {
                    file.to_string()
                } else {
                    format!("{}.rdza", file.rsplit_once('.').map(|(a, _)| a).unwrap_or(file))
                };
                let file = stored_file.as_str();
                let dir = cfg.root.join(name).join(version);
                let target = dir.join(file);
                if target.exists() && !req.force {
                    audit(cfg, &format!("publish-reject-exists {name}/{version}/{file}"));
                    respond(stream, "409 Conflict", "text/plain", b"already exists, use --force\n", &[]);
                    return;
                }
                if fs::create_dir_all(&dir).is_err()
                    || fs::write(&target, &req.body).is_err()
                {
                    respond(stream, "500 Internal Server Error", "text/plain", b"write failed\n", &[]);
                    return;
                }
                if let Some(sig) = &req.signature {
                    let meta = format!(
                        "module {{\n    name = \"{name}\"\n    version = \"{version}\"\n    signature = \"{}\"\n    original_name = \"{}\"\n}}\n",
                        sig.replace('"', ""),
                        seg[3]
                    );
                    let _ = fs::write(dir.join("module.rdza"), meta);
                }
                audit(cfg, &format!("publish {name}/{version}/{file} sha256={actual}"));
                let body = format!(
                    "{{\"stored\":\"{}/{}/{}\",\"sha256\":\"{actual}\"}}",
                    name, version, file
                );
                respond(stream, "201 Created", "application/json", body.as_bytes(), &[]);
            }
            _ => respond(stream, "405 Method Not Allowed", "text/plain", b"method\n", &[]),
        }
        return;
    }

    respond(stream, "404 Not Found", "text/plain", b"not found\n", &[]);
}

pub fn serve_on(listener: TcpListener, cfg: Config) {
    let cfg = Arc::new(cfg);
    for stream in listener.incoming() {
        if let Ok(mut s) = stream {
            let cfg = Arc::clone(&cfg);
            std::thread::spawn(move || handle(&cfg, &mut s));
        }
    }
}

pub fn serve(cfg: Config) -> Result<(), String> {
    let listener = TcpListener::bind(&cfg.bind)
        .map_err(|e| format!("bind {}: {e}", cfg.bind))?;
    eprintln!(
        "swapsrv: http://{} root={} upload={} token={}",
        cfg.bind,
        cfg.root.display(),
        cfg.upload,
        if cfg.token.is_some() { "yes" } else { "no" }
    );
    serve_on(listener, cfg);
    Ok(())
}

// ---------- klient ----------

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

pub fn request(
    server: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &[u8],
) -> Result<Response, String> {
    request_ext(server, method, path, token, body, &[])
}

pub fn request_ext(
    server: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &[u8],
    extra_headers: &[(&str, String)],
) -> Result<Response, String> {
    let addr = server
        .strip_prefix("http://")
        .unwrap_or(server)
        .trim_end_matches('/');
    let mut stream = TcpStream::connect(addr).map_err(|e| format!("connect {addr}: {e}"))?;
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(t) = token {
        head.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream
        .write_all(head.as_bytes())
        .and_then(|_| stream.write_all(body))
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    let split = find(&raw, b"\r\n\r\n").ok_or("bad response")?;
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.lines();
    let status: u16 = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or("bad status")?;
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    Ok(Response {
        status,
        headers,
        body: raw[split + 4..].to_vec(),
    })
}
