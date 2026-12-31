//! Zestaw repozytoriów oprogramowania RDZA.
//!
//! Domyślny zestaw (config `~/.rdza/config.rdza`, blok `repositories`):
//! `main` (oficjalne, najwyższy priorytet, podpisany indeks),
//! `testing` (nowe wersje, domyślnie wyłączone), `swapsrv`
//! (lokalny serwer modułów http://127.0.0.1:7421) i `mirror`
//! (zapasowe, najniższy priorytet, fallback). Adresy oficjalnych
//! repozytoriów to PLACEHOLDERY (`*.example.invalid`) — nie istnieją
//! publicznie; podmień je na prawdziwe i włącz repo, gdy powstaną.
//! Placeholder jest pomijany przy pobieraniu (nie generuje ruchu).
//!
//! Transport per repo: `auto` (globalne ustawienia Tor/HTTPS),
//! `tor` (zawsze Tor, fail-closed), `https` (bezpośrednio HTTPS),
//! `direct` (bezpośrednio, tylko loopback/.onion-http reguły URL).

use crate::format::{Block, Document, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoTransport {
    Auto,
    Tor,
    Https,
    Direct,
}

impl RepoTransport {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "tor" => Ok(Self::Tor),
            "https" => Ok(Self::Https),
            "direct" | "none" => Ok(Self::Direct),
            other => Err(format!(
                "unknown repository transport '{other}' (auto, tor, https, direct)"
            )),
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Tor => "tor",
            Self::Https => "https",
            Self::Direct => "direct",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub name: String,
    pub url: String,
    pub priority: i64,
    pub enabled: bool,
    pub transport: RepoTransport,
    /// Indeks musi mieć ważny podpis Ed25519 (brak podpisu = błąd).
    pub signed: bool,
}

impl Repository {
    pub fn is_placeholder(&self) -> bool {
        self.url.contains(".example.invalid")
    }
    /// Repo bierze udział w pobieraniu: włączone i nie-placeholder.
    pub fn is_active(&self) -> bool {
        self.enabled && !self.is_placeholder()
    }
}

/// Domyślny zestaw repozytoriów. Oficjalne adresy to placeholdery.
pub fn default_repositories() -> Vec<Repository> {
    vec![
        Repository {
            name: "main".into(),
            url: "https://repo.rdza.example.invalid/main/index.json".into(),
            priority: 1000,
            enabled: true,
            transport: RepoTransport::Auto,
            signed: true,
        },
        Repository {
            name: "swapsrv".into(),
            url: "http://127.0.0.1:7421/index.json".into(),
            priority: 900,
            enabled: true,
            transport: RepoTransport::Direct,
            signed: false,
        },
        Repository {
            name: "testing".into(),
            url: "https://repo.rdza.example.invalid/testing/index.json".into(),
            priority: 700,
            enabled: false,
            transport: RepoTransport::Auto,
            signed: true,
        },
        Repository {
            name: "mirror".into(),
            url: "https://mirror.rdza.example.invalid/main/index.json".into(),
            priority: 100,
            enabled: true,
            transport: RepoTransport::Auto,
            signed: true,
        },
    ]
}

pub fn valid_repo_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// URL repo: HTTPS, http tylko dla .onion (Tor) albo loopback
/// (lokalny SWAPSRV). Bez poświadczeń w URL. Host i port są
/// walidowane wprost, też dla IPv6 (`http://[::1]:7421` to
/// loopback; wcześniej parser hosta gubił się na dwukropkach IPv6
/// i taki adres był odrzucany, a `https://host:99999` przechodził).
pub fn validate_repo_url(url: &str) -> Result<(), String> {
    let clean = !url.is_empty()
        && url.len() <= 4096
        && !url
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control() || b == b'\\');
    let authority = url
        .split("://")
        .nth(1)
        .map(|rest| rest.split(['/', '?', '#']).next().unwrap_or(""));
    let has_userinfo = authority.is_some_and(|a| a.contains('@'));
    let (host, port_ok) = match authority {
        Some(authority) if authority.starts_with('[') => match authority.find(']') {
            Some(end) => {
                let host = &authority[..=end];
                let rest = &authority[end + 1..];
                let port_ok = rest.is_empty() || rest.strip_prefix(':').is_some_and(valid_port);
                (host, port_ok)
            }
            None => ("", false),
        },
        Some(authority) => match authority.rsplit_once(':') {
            Some((host, port)) => (host, valid_port(port)),
            None => (authority, true),
        },
        None => ("", false),
    };
    let host_ok = !host.is_empty()
        && port_ok
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._[]:".contains(&b));
    let loopback = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    let onion = host.ends_with(".onion");
    if clean
        && !has_userinfo
        && host_ok
        && (url.starts_with("https://") || (url.starts_with("http://") && (onion || loopback)))
    {
        Ok(())
    } else {
        Err(format!(
            "refusing repository URL '{url}' (HTTPS required, http only for .onion or loopback, no credentials)"
        ))
    }
}

fn valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
        && port
            .parse::<u32>()
            .is_ok_and(|port| (1..=65535).contains(&port))
}

fn repo_from_block(block: &Block) -> Result<Repository, String> {
    let name = block.name.clone();
    if !valid_repo_name(&name) {
        return Err(format!("invalid repository name '{name}' in config"));
    }
    let url = block
        .get_str("url")
        .ok_or_else(|| format!("repository '{name}' has no url"))?
        .to_string();
    validate_repo_url(&url)?;
    let priority = match block.get("priority") {
        Some(Value::Number(n)) => n
            .parse::<i64>()
            .map_err(|_| format!("repository '{name}': invalid priority"))?,
        Some(Value::String(text)) => text
            .parse::<i64>()
            .map_err(|_| format!("repository '{name}': invalid priority"))?,
        _ => 500,
    };
    let transport = match block.get_str("transport") {
        Some(text) => {
            RepoTransport::parse(text).map_err(|e| format!("repository '{name}': {e}"))?
        }
        None => RepoTransport::Auto,
    };
    Ok(Repository {
        name,
        url,
        priority,
        enabled: block.get_bool("enabled").unwrap_or(true),
        transport,
        signed: block.get_bool("signed").unwrap_or(false),
    })
}

/// Czyta repozytoria z configu: blok `repositories` z dziećmi
/// `main { url = ... priority = 1000 enabled = true transport = auto signed = true }`,
/// plus legacy blok `registries { nazwa = "url" }` i `priorities`.
/// Brak obu = domyślny zestaw. Wynik posortowany malejąco priorytetem
/// (wyższy wygrywa przy wyborze kandydata; kolejność pobierania =
/// fallback od najwyższego do najniższego).
pub fn repositories_from_config(config: &Document) -> Result<Vec<Repository>, String> {
    let mut repos = Vec::new();
    if let Some(block) = config.block("repositories") {
        for child in &block.children {
            repos.push(repo_from_block(child)?);
        }
    }
    if let Some(block) = config.block("registries") {
        for assignment in &block.assignments {
            if let Some(url) = assignment.value.as_str() {
                if repos.iter().any(|r| r.name == assignment.key) {
                    continue;
                }
                if !valid_repo_name(&assignment.key) {
                    return Err(format!(
                        "invalid repository name '{}' in config",
                        assignment.key
                    ));
                }
                validate_repo_url(url)?;
                let priority = config
                    .block("priorities")
                    .and_then(|p| p.get(&assignment.key))
                    .and_then(|value| match value {
                        Value::Number(n) => n.parse::<i64>().ok(),
                        Value::String(text) => text.parse::<i64>().ok(),
                        _ => None,
                    })
                    .unwrap_or(500);
                repos.push(Repository {
                    name: assignment.key.clone(),
                    url: url.to_string(),
                    priority,
                    enabled: true,
                    transport: RepoTransport::Auto,
                    signed: false,
                });
            }
        }
    }
    if repos.is_empty() {
        repos = default_repositories();
    }
    sort_repositories(&mut repos);
    Ok(repos)
}

pub fn sort_repositories(repos: &mut [Repository]) {
    repos.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// Aktywne repozytoria w kolejności fallbacku (priorytet malejąco).
pub fn active_repositories(repos: &[Repository]) -> Vec<Repository> {
    let mut active: Vec<Repository> = repos.iter().filter(|r| r.is_active()).cloned().collect();
    sort_repositories(&mut active);
    active
}

/// Blok configu z domyślnym zestawem (generowanie config.rdza).
pub fn default_config_block() -> Block {
    let children = default_repositories()
        .into_iter()
        .map(|repo| Block {
            name: repo.name,
            assignments: vec![
                assignment("url", Value::String(repo.url)),
                assignment("priority", Value::Number(repo.priority.to_string())),
                assignment("enabled", Value::Bool(repo.enabled)),
                assignment(
                    "transport",
                    Value::String(repo.transport.as_str().to_string()),
                ),
                assignment("signed", Value::Bool(repo.signed)),
            ],
            children: Vec::new(),
            line: 0,
        })
        .collect();
    Block {
        name: "repositories".into(),
        assignments: Vec::new(),
        children,
        line: 0,
    }
}

fn assignment(key: &str, value: Value) -> crate::format::Assignment {
    crate::format::Assignment {
        key: key.to_string(),
        value,
        line: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format;

    #[test]
    fn default_set_order_and_placeholders() {
        let repos = default_repositories();
        let names: Vec<&str> = repos.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["main", "swapsrv", "testing", "mirror"]);
        assert!(repos[0].signed && repos[0].priority > repos[3].priority);
        assert!(repos[0].is_placeholder() && !repos[0].is_active());
        assert!(!repos[2].enabled);
        let active = active_repositories(&repos);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].name, "swapsrv");
    }

    #[test]
    fn config_parsing_priority_and_fallback() {
        let doc = format::parse(
            "repositories {\n\
             mirror {\n url = \"https://m.example.test/i.json\"\n priority = 100\n enabled = true\n signed = true\n }\n\
             main {\n url = \"https://repo.example.test/i.json\"\n priority = 1000\n transport = tor\n signed = true\n }\n\
             testing {\n url = \"https://t.example.test/i.json\"\n priority = 700\n enabled = false\n }\n\
             }\n",
        )
        .unwrap();
        let repos = repositories_from_config(&doc).unwrap();
        let names: Vec<&str> = repos.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["main", "testing", "mirror"]);
        assert_eq!(repos[0].transport, RepoTransport::Tor);
        let active = active_repositories(&repos);
        let names: Vec<&str> = active.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["main", "mirror"]);
    }

    #[test]
    fn legacy_registries_and_priorities() {
        let doc = format::parse(
            "registries { default = \"https://example.test/i.json\" }\n\
             priorities { default = 42 }\n",
        )
        .unwrap();
        let repos = repositories_from_config(&doc).unwrap();
        assert_eq!(repos.len(), 1);
        assert_eq!(repos[0].priority, 42);
    }

    #[test]
    fn empty_config_gives_default_set() {
        let doc = format::parse("").unwrap();
        assert_eq!(repositories_from_config(&doc).unwrap().len(), 4);
    }

    #[test]
    fn url_rules() {
        assert!(validate_repo_url("https://example.test/i.json").is_ok());
        assert!(validate_repo_url("http://127.0.0.1:7421/index.json").is_ok());
        assert!(validate_repo_url("http://abc.onion/i.json").is_ok());
        assert!(validate_repo_url("http://example.test/i.json").is_err());
        assert!(validate_repo_url("https://user:pass@example.test/i.json").is_err());
        assert!(validate_repo_url("http://127.0.0.1.evil.test/i.json").is_err());
        // IPv6 loopback z portem to loopback (SWAPSRV na ::1).
        assert!(validate_repo_url("http://[::1]:7421/index.json").is_ok());
        assert!(validate_repo_url("http://[::1]/index.json").is_ok());
        assert!(validate_repo_url("http://[2001:db8::1]:7421/i.json").is_err());
        // Zły port / niedomknięty nawias IPv6 / pusty host.
        assert!(validate_repo_url("https://example.test:99999/i.json").is_err());
        assert!(validate_repo_url("https://example.test:0/i.json").is_err());
        assert!(validate_repo_url("https://example.test:abc/i.json").is_err());
        assert!(validate_repo_url("https://[::1/i.json").is_err());
        assert!(validate_repo_url("https:///i.json").is_err());
        assert!(validate_repo_url("https://example.test:8443/i.json").is_ok());
    }

    #[test]
    fn default_block_roundtrip() {
        let doc = Document {
            blocks: vec![default_config_block()],
        };
        let text = format::serialize(&doc);
        let parsed = format::parse(&text).unwrap();
        let repos = repositories_from_config(&parsed).unwrap();
        assert_eq!(repos.len(), 4);
        assert_eq!(repos[0].name, "main");
    }
}
