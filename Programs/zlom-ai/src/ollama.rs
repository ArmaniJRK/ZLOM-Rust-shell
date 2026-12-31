//! Opcjonalny klient ollamy: wyłącznie loopback (walidacja w
//! `config::validate_ollama_url` przed połączeniem), wyłącznie gdy
//! użytkownik jawnie skonfigurował `--ollama`. Zero zależności:
//! surowy HTTP/1.1 po TcpStream, limit odpowiedzi, timeouty.
//! localhost łączymy wprost do 127.0.0.1 — bez DNS.

use crate::config::OllamaEndpoint;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const MAX_RESPONSE: u64 = 4 * 1024 * 1024;

pub fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Wyciąga wartość tekstową pola JSON (np. "response") z odkodowaniem
/// ucieczek, w tym \uXXXX z parami zastępczymi.
pub fn extract_json_string(json: &str, field: &str) -> Option<String> {
    let needle = format!("\"{}\"", json_escape(field));
    let start = json.find(&needle)? + needle.len();
    let rest = json[start..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'b' => out.push('\u{0008}'),
                'f' => out.push('\u{000c}'),
                '/' => out.push('/'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    let mut code = u32::from_str_radix(&hex, 16).ok()?;
                    if (0xD800..0xDC00).contains(&code) {
                        // Para zastępcza: \uXXXX\uYYYY
                        let it = chars.by_ref();
                        if it.next() == Some('\\') && it.next() == Some('u') {
                            let hex2: String = it.take(4).collect();
                            if let Ok(low) = u32::from_str_radix(&hex2, 16) {
                                if (0xDC00..0xE000).contains(&low) {
                                    code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                                }
                            }
                        }
                    }
                    out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                }
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

fn http_request(
    endpoint: &OllamaEndpoint,
    request: &str,
    timeout: Duration,
) -> Result<(u16, String), String> {
    let addr = std::net::SocketAddr::new(endpoint.ip, endpoint.port);
    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|e| format!("ollama {}: {e}", endpoint.display()))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| format!("ollama: {e}"))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| format!("ollama: {e}"))?;
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("ollama {}: {e}", endpoint.display()))?;
    let mut raw = Vec::new();
    stream
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut raw)
        .map_err(|e| format!("ollama {}: {e}", endpoint.display()))?;
    if raw.len() as u64 > MAX_RESPONSE {
        return Err("ollama: odpowiedź za duża (limit 4 MiB)".into());
    }
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| "ollama: niepoprawna odpowiedź HTTP".to_string())?;
    let status: u16 = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "ollama: niepoprawny status HTTP".to_string())?;
    // Odpowiedź chunked: sklejamy chunki (ollama zwykle zwraca
    // Content-Length przy stream:false, ale bądźmy odporni).
    let body = if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        decode_chunked(body)
    } else {
        body.to_string()
    };
    Ok((status, body))
}

fn decode_chunked(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    loop {
        let Some((size_line, after)) = rest.split_once("\r\n") else {
            break;
        };
        let Ok(size) = usize::from_str_radix(size_line.trim(), 16) else {
            break;
        };
        if size == 0 || after.len() < size {
            if size > 0 {
                out.push_str(after);
            }
            break;
        }
        let Some(chunk) = after.get(..size) else {
            break;
        };
        out.push_str(chunk);
        let tail = &after[size..];
        rest = tail.strip_prefix("\r\n").unwrap_or(tail);
    }
    out
}

/// POST /api/generate (stream:false). Model musi wskazać użytkownik.
pub fn generate(
    endpoint: &OllamaEndpoint,
    model: &str,
    prompt: &str,
    timeout: Duration,
) -> Result<String, String> {
    if model.trim().is_empty() {
        return Err("ollama: brak nazwy modelu (--ollama-model albo ZLOM_AI_OLLAMA_MODEL)".into());
    }
    let body = format!(
        "{{\"model\":\"{}\",\"prompt\":\"{}\",\"stream\":false}}",
        json_escape(model),
        json_escape(prompt)
    );
    let request = format!(
        "POST /api/generate HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        endpoint.host_header,
        endpoint.port,
        body.len(),
        body
    );
    let (status, resp) = http_request(endpoint, &request, timeout)?;
    if status != 200 {
        let detail = extract_json_string(&resp, "error").unwrap_or_else(|| resp.trim().to_string());
        return Err(format!(
            "ollama {}: HTTP {status}: {detail}",
            endpoint.display()
        ));
    }
    extract_json_string(&resp, "response")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "ollama: pusta odpowiedź modelu".to_string())
}

/// GET /api/tags — tylko na wyraźne żądanie (`doctor --probe`).
pub fn probe(endpoint: &OllamaEndpoint, timeout: Duration) -> Result<String, String> {
    let request = format!(
        "GET /api/tags HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n\r\n",
        endpoint.host_header, endpoint.port
    );
    let (status, resp) = http_request(endpoint, &request, timeout)?;
    if status != 200 {
        return Err(format!("ollama {}: HTTP {status}", endpoint.display()));
    }
    let models = resp.matches("\"name\"").count();
    Ok(format!("odpowiada na loopback, modeli na liście: {models}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_escape_and_extract() {
        assert_eq!(json_escape("a\"b\nc"), "a\\\"b\\nc");
        let json = r#"{"model":"x","response":"Cześć \"ZLOM\"\nlinia2 ą","done":true}"#;
        assert_eq!(
            extract_json_string(json, "response").as_deref(),
            Some("Cześć \"ZLOM\"\nlinia2 ą")
        );
        assert_eq!(extract_json_string(json, "brak"), None);
    }

    #[test]
    fn chunked_decode() {
        assert_eq!(
            decode_chunked("4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n"),
            "Wikipedia"
        );
    }
}
