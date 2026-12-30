//! Przykładowy plugin Rust dla ZLOM Plugin API 2.0.
//! Protokół: JSON-RPC 2.0 po stdio, jedna linia = jedna wiadomość.
//! Budowanie: rustc -O main.rs -o witaj-rust
use std::io::{BufRead, Write};

fn main() {
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.contains("\"plugin.run\"") {
            // Minimalny przykład bez parsera JSON: argumenty wyciągamy
            // z pola args prostym skanem stringów. Prawdziwy plugin
            // powinien użyć pełnego parsera JSON.
            let args = extract_args(&line);
            let kto = if args.is_empty() {
                "świecie".to_string()
            } else {
                args.join(" ")
            };
            let output = format!("witaj, {kto}!");
            println!(
                "{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"status\":0,\"output\":{}}}}}",
                json_string(&output)
            );
            let _ = std::io::stdout().flush();
            return;
        }
    }
}

fn extract_args(line: &str) -> Vec<String> {
    let Some(start) = line.find("\"args\":[") else {
        return Vec::new();
    };
    let rest = &line[start + 8..];
    let Some(end) = rest.find(']') else {
        return Vec::new();
    };
    rest[..end]
        .split(',')
        .filter_map(|item| {
            let item = item.trim().trim_matches('"');
            if item.is_empty() {
                None
            } else {
                Some(item.replace("\\\"", "\"").replace("\\\\", "\\"))
            }
        })
        .collect()
}

fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
