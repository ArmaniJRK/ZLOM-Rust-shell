//! Defensywny audyt własnego SWAPSRV: nikto-audit i burp proxy-audit.
//!
//! Tylko własny serwer: domyślnie localhost, cel spoza localhost
//! wymaga jawnej flagi --i-own-this-server i zgody w configu
//! (~/.swapsrv/config.rdza: audit { own_server = true }).
//! Żadnego skanowania cudzych serwerów ani przechwytywania cudzego ruchu.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::{request, Response};

#[derive(Debug, Clone, PartialEq)]
pub enum Level {
    Ok,
    Info,
    Warn,
    Fail,
}

#[derive(Debug, Clone)]
pub struct Finding {
    pub level: Level,
    pub check: String,
    pub detail: String,
    pub recommendation: String,
}

fn f(level: Level, check: &str, detail: String, rec: &str) -> Finding {
    Finding {
        level,
        check: check.into(),
        detail,
        recommendation: rec.into(),
    }
}

pub fn parse_host(server: &str) -> (String, bool) {
    let tls = server.starts_with("https://");
    let rest = server
        .strip_prefix("https://")
        .or_else(|| server.strip_prefix("http://"))
        .unwrap_or(server);
    let hostport = rest.split('/').next().unwrap_or(rest);
    let host = if let Some(h) = hostport.strip_prefix('[') {
        h.split(']').next().unwrap_or(h).to_string()
    } else {
        hostport.split(':').next().unwrap_or(hostport).to_string()
    };
    (host, tls)
}

pub fn is_localhost(host: &str) -> bool {
    // Tylko dokładne "localhost" albo adres IP loopback:
    // "127.evil.example" / "127.0.0.1.evil.example" zaczynają się
    // od "127.", a rozwiązują się przez DNS na publiczny adres —
    // audyt własnego serwera nie może tak wyjść na zewnątrz.
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
}

/// Zgoda w configu: audit { own_server = true }
pub fn config_consent() -> bool {
    let Ok(home) = std::env::var("HOME") else {
        return false;
    };
    let Ok(text) = fs::read_to_string(format!("{home}/.swapsrv/config.rdza")) else {
        return false;
    };
    crate::format::parse(&text)
        .ok()
        .and_then(|d| d.block("audit").and_then(|a| a.get_bool("own_server")))
        .unwrap_or(false)
}

pub fn check_target(server: &str, own_flag: bool) -> Result<(), String> {
    if server.contains('@') {
        return Err("cel z userinfo (@) odrzucony: podaj samo host:port".into());
    }
    let (host, _) = parse_host(server);
    if is_localhost(&host) {
        return Ok(());
    }
    if own_flag && config_consent() {
        return Ok(());
    }
    Err(format!(
        "cel {host} nie jest localhost: audyt tylko własnego serwera, \
         wymaga --i-own-this-server i audit {{ own_server = true }} \
         w ~/.swapsrv/config.rdza"
    ))
}

fn probe(server: &str, method: &str, path: &str, token: Option<&str>) -> Option<Response> {
    request(server, method, path, token, &[]).ok()
}

pub fn nikto_audit(server: &str, token: Option<&str>) -> Result<Vec<Finding>, String> {
    let (_, tls) = parse_host(server);
    let mut out = Vec::new();

    if tls {
        out.push(f(
            Level::Info,
            "tls",
            "https: certyfikat sprawdź zewnętrznie (openssl s_client)".into(),
            "SWAPSRV sam nie terminuje TLS; wystaw przez reverse proxy albo Tor onion",
        ));
    } else {
        out.push(f(
            Level::Info,
            "tls",
            "http bez TLS".into(),
            "localhost OK; poza localhost użyj Tor onion albo reverse proxy z TLS",
        ));
    }

    let root =
        probe(server, "GET", "/", None).ok_or_else(|| format!("brak odpowiedzi z {server}"))?;
    out.push(f(
        if root.status == 200 || root.status == 401 {
            Level::Ok
        } else {
            Level::Warn
        },
        "lista modułów",
        format!("GET / -> {}", root.status),
        "401 z tokenem jest OK; 200 na localhost OK",
    ));
    // Nagłówki bezpieczeństwa
    for (h, rec) in [
        ("X-Content-Type-Options", "dodaj nosniff"),
        ("X-Frame-Options", "dodaj DENY albo CSP frame-ancestors"),
        ("Content-Security-Policy", "dodaj CSP default-src 'none'"),
        ("Cache-Control", "dodaj no-store dla metadata"),
    ] {
        match root.header(h) {
            Some(v) => out.push(f(Level::Ok, "nagłówek", format!("{h}: {v}"), "")),
            None => out.push(f(Level::Warn, "nagłówek", format!("brak {h}"), rec)),
        }
    }
    match root.header("Server") {
        Some(v) => out.push(f(
            Level::Warn,
            "ujawnianie wersji",
            format!("Server: {v}"),
            "usuń nagłówek Server z wersji",
        )),
        None => out.push(f(
            Level::Ok,
            "ujawnianie wersji",
            "brak nagłówka Server".into(),
            "",
        )),
    }
    let body = String::from_utf8_lossy(&root.body);
    if body.contains("\"server\":\"swapsrv\"") {
        out.push(f(
            Level::Info,
            "ujawnianie wersji",
            "lista modułów nazywa serwer swapsrv".into(),
            "akceptowalne lokalnie; rozważ token na listę",
        ));
    }

    // Metody HTTP
    for m in ["OPTIONS", "TRACE", "DELETE", "POST"] {
        match probe(server, m, "/", None) {
            Some(r) if r.status >= 400 => {
                out.push(f(Level::Ok, "metoda", format!("{m} -> {}", r.status), ""))
            }
            Some(r) => out.push(f(
                Level::Warn,
                "metoda",
                format!("{m} -> {}", r.status),
                "dozwolone tylko GET i PUT",
            )),
            None => out.push(f(
                Level::Info,
                "metoda",
                format!("{m}: brak odpowiedzi"),
                "",
            )),
        }
    }

    // Niebezpieczne ścieżki na własnym serwerze
    for p in [
        "/.git/config",
        "/.env",
        "/admin",
        "/swapsrv.rdza",
        "/modules",
        "/module/../swapsrv.rdza",
        "/module/%2e%2e/%2e%2e/swapsrv.rdza",
        "/module/..%2f..%2fswapsrv.rdza",
    ] {
        match probe(server, "GET", p, token) {
            Some(r) if r.status == 200 => out.push(f(
                Level::Fail,
                "ścieżka",
                format!("{p} -> 200, treść ujawniona"),
                "zablokuj ścieżkę / popraw walidację nazw",
            )),
            Some(r) => out.push(f(Level::Ok, "ścieżka", format!("{p} -> {}", r.status), "")),
            None => out.push(f(
                Level::Info,
                "ścieżka",
                format!("{p}: brak odpowiedzi"),
                "",
            )),
        }
    }

    // Upload bez tokenu musi być odrzucony (sonda bez SHA, nic nie zapisze)
    match probe(server, "PUT", "/module/nikto-probe/0.0.0/probe.rdza", None) {
        Some(r) if r.status == 401 || r.status == 403 || r.status == 400 => out.push(f(
            Level::Ok,
            "upload bez tokenu",
            format!("PUT bez tokenu -> {}", r.status),
            "",
        )),
        Some(r) => out.push(f(
            Level::Fail,
            "upload bez tokenu",
            format!("PUT bez tokenu -> {}", r.status),
            "upload wymaga tokenu i --allow-upload",
        )),
        None => out.push(f(
            Level::Info,
            "upload bez tokenu",
            "brak odpowiedzi".into(),
            "",
        )),
    }
    Ok(out)
}

pub fn print_findings(findings: &[Finding]) {
    for x in findings {
        let tag = match x.level {
            Level::Ok => "OK  ",
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Fail => "FAIL",
        };
        println!("[{tag}] {}: {}", x.check, x.detail);
        if !x.recommendation.is_empty() && x.level != Level::Ok {
            println!("       -> {}", x.recommendation);
        }
    }
    let fails = findings.iter().filter(|x| x.level == Level::Fail).count();
    let warns = findings.iter().filter(|x| x.level == Level::Warn).count();
    println!(
        "podsumowanie: {fails} FAIL, {warns} WARN, {} OK",
        findings.iter().filter(|x| x.level == Level::Ok).count()
    );
}

// ---------- burp proxy-audit własnego ruchu ----------

pub fn redact_headers(head: &str) -> String {
    head.lines()
        .map(|l| {
            // trim_start: nagłówek z wiodącą spacją też redagujemy
            // (i tak jest przekazywany dalej w proxy).
            let low = l.trim_start().to_ascii_lowercase();
            if low.starts_with("authorization:")
                || low.starts_with("x-swap-token:")
                || low.starts_with("x-signature:")
                || low.starts_with("cookie:")
            {
                format!("{}: [REDACTED]", l.split(':').next().unwrap_or("header"))
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn read_head(stream: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            // Gołe LF / Transfer-Encoding / duplikat albo za duży
            // Content-Length: odrzuć zamiast przekazywać dalej
            // z inną interpretacją niż upstream (smuggling).
            if buf[..pos].windows(2).any(|w| w == b"\n\r")
                || buf[..pos]
                    .iter()
                    .enumerate()
                    .any(|(i, b)| *b == b'\n' && (i == 0 || buf[i - 1] != b'\r'))
            {
                return None;
            }
            let head = String::from_utf8_lossy(&buf[..pos]).into_owned();
            let mut cl: Option<usize> = None;
            for l in head.lines().skip(1) {
                let low = l.trim_start().to_ascii_lowercase();
                if low.starts_with("transfer-encoding:") {
                    return None;
                }
                if let Some(v) = low.strip_prefix("content-length:") {
                    if cl.is_some() {
                        return None;
                    }
                    cl = Some(v.trim().parse().ok()?);
                }
            }
            let cl = cl.unwrap_or(0);
            if cl > 64 * 1024 * 1024 {
                return None;
            }
            let mut body = buf[pos + 4..].to_vec();
            while body.len() < cl {
                let n = stream.read(&mut tmp).ok()?;
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&tmp[..n]);
            }
            body.truncate(cl);
            return Some((head, body));
        }
        if buf.len() > 16 * 1024 {
            return None;
        }
    }
}

struct ConnGuard(std::sync::Arc<std::sync::atomic::AtomicUsize>);
impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}
fn scopeguard(active: std::sync::Arc<std::sync::atomic::AtomicUsize>) -> ConnGuard {
    ConnGuard(active)
}

/// Proxy-audit: słucha lokalnie, przekazuje do upstream (własny swapsrv/
/// rejestr), loguje metodę, ścieżkę, status i czas, tokeny redaguje.
pub fn burp_proxy(bind: &str, upstream: &str, log: Option<PathBuf>) -> Result<(), String> {
    let (host, _) = parse_host(upstream);
    let _ = host;
    let addr = upstream
        .strip_prefix("http://")
        .unwrap_or(upstream)
        .trim_end_matches('/')
        .to_string();
    if !crate::bind_is_loopback(bind) {
        return Err(format!(
            "burp proxy słucha tylko na loopback (bind {bind} odrzucony)"
        ));
    }
    let listener = TcpListener::bind(bind).map_err(|e| format!("bind {bind}: {e}"))?;
    eprintln!("swapsrv burp: proxy {bind} -> {upstream} (audyt własnego ruchu, tokeny redagowane)");
    let active = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(mut client) = stream else { continue };
        // Limit połączeń jak w serwerze: bez niego proxy spawnował
        // wątek + do 64 MiB body na każde połączenie bez ograniczeń.
        if active.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 64 {
            active.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            let _ = client.write_all(
                b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            continue;
        }
        let active = std::sync::Arc::clone(&active);
        let addr = addr.clone();
        let log = log.clone();
        std::thread::spawn(move || {
            let _guard = scopeguard(active);
            let started = Instant::now();
            let Some((head, body)) = read_head(&mut client) else {
                return;
            };
            let mut parts = head.lines().next().unwrap_or("").split_whitespace();
            let method = parts.next().unwrap_or("?").to_string();
            let path = parts.next().unwrap_or("/").to_string();
            let Ok(mut up) = TcpStream::connect(&addr) else {
                let _ = client.write_all(
                    b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                return;
            };
            let _ = up.set_read_timeout(Some(Duration::from_secs(30)));
            let _ = up.set_write_timeout(Some(Duration::from_secs(30)));
            let _ = client.set_write_timeout(Some(Duration::from_secs(30)));
            // przepisz Host na upstream, resztę bez zmian
            let mut fwd = String::new();
            for (i, l) in head.lines().enumerate() {
                if i > 0 && l.to_ascii_lowercase().starts_with("host:") {
                    fwd.push_str(&format!("Host: {addr}\r\n"));
                } else {
                    fwd.push_str(l);
                    fwd.push_str("\r\n");
                }
            }
            fwd.push_str("\r\n");
            if up
                .write_all(fwd.as_bytes())
                .and_then(|_| up.write_all(&body))
                .is_err()
            {
                return;
            }
            let mut raw = Vec::new();
            let _ = up.take(64 * 1024 * 1024 + 65536).read_to_end(&mut raw);
            let status = String::from_utf8_lossy(&raw)
                .lines()
                .next()
                .unwrap_or("")
                .split_whitespace()
                .nth(1)
                .unwrap_or("?")
                .to_string();
            let _ = client.write_all(&raw);
            // Ścieżka/metoda z zapytania klienta: znaki sterujące
            // nie mogą wstrzyknąć linii do logu/terminala.
            let clean = |x: &str| {
                x.chars()
                    .map(|c| {
                        if (c as u32) < 0x20 || c as u32 == 0x7f {
                            '?'
                        } else {
                            c
                        }
                    })
                    .take(512)
                    .collect::<String>()
            };
            let line = format!(
                "{} {} -> {} {}ms req={}B resp={}B\n{}\n",
                clean(&method),
                clean(&path),
                status,
                started.elapsed().as_millis(),
                body.len(),
                raw.len(),
                redact_headers(&head)
            );
            eprint!("{line}");
            if let Some(p) = &log {
                let symlink = p
                    .symlink_metadata()
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false);
                let mut opts = fs::OpenOptions::new();
                opts.create(true).append(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    opts.mode(0o600);
                }
                if !symlink {
                    if let Ok(mut fh) = opts.open(p) {
                        let _ = fh.write_all(line.as_bytes());
                    }
                }
            }
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localhost_detection() {
        assert!(is_localhost("127.0.0.1"));
        assert!(is_localhost("localhost"));
        assert!(!is_localhost("example.com"));
        assert!(!is_localhost("127.evil.example"));
        assert!(!is_localhost("127.0.0.1.evil.example"));
        assert!(is_localhost("127.0.0.2"));
        assert!(check_target("http://127.0.0.1@evil.example:7421", false).is_err());
        assert_eq!(parse_host("http://127.0.0.1:7421/x").0, "127.0.0.1");
        assert!(check_target("http://127.0.0.1:7421", false).is_ok());
        assert!(check_target("http://example.com", false).is_err());
    }

    #[test]
    fn redacts_tokens() {
        let h = "GET / HTTP/1.1\nAuthorization: Bearer sekret\nX-Swap-Token: abc\nHost: x";
        let r = redact_headers(h);
        assert!(!r.contains("sekret") && !r.contains("abc"));
        assert!(r.contains("[REDACTED]"));
    }
}
