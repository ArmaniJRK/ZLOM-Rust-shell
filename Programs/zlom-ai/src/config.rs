//! Konfiguracja zlom-ai: język, historia, opcjonalna ollama (tylko
//! loopback, tylko gdy jawnie skonfigurowana) i opcjonalny lokalny
//! plik modelu. Bez konfiguracji program nie otwiera żadnego
//! połączenia sieciowego.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Pl,
    En,
}

impl Lang {
    pub fn parse(s: &str) -> Result<Lang, String> {
        match s.to_ascii_lowercase().as_str() {
            "pl" | "polski" | "polish" => Ok(Lang::Pl),
            "en" | "english" | "angielski" => Ok(Lang::En),
            other => Err(format!("nieznany język {other} (pl|en)")),
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Lang::Pl => "pl",
            Lang::En => "en",
        }
    }
    /// Prosta detekcja: polskie znaki albo typowe polskie słowa = PL,
    /// typowe angielskie słowa = EN, inaczej PL (język projektu).
    pub fn detect(text: &str) -> Lang {
        if text.chars().any(|c| "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ".contains(c)) {
            return Lang::Pl;
        }
        let lower = format!(" {} ", text.to_ascii_lowercase());
        let pl_words = [
            " jak ",
            " co ",
            " czy ",
            " nie ",
            " jest ",
            " do ",
            " na ",
            " sie ",
            " się ",
            " prosze ",
            " dziekuje ",
            " wyjaśnij ",
            " wyjasnij ",
        ];
        let en_words = [
            " how ",
            " what ",
            " is ",
            " the ",
            " please ",
            " explain ",
            " why ",
            " can ",
            " does ",
            " thank ",
        ];
        let pl = pl_words.iter().filter(|w| lower.contains(**w)).count();
        let en = en_words.iter().filter(|w| lower.contains(**w)).count();
        if en > pl {
            Lang::En
        } else {
            Lang::Pl
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub lang: Option<Lang>,
    pub history_path: PathBuf,
    pub no_history: bool,
    pub ollama_url: Option<String>,
    pub ollama_model: Option<String>,
    pub model_file: Option<PathBuf>,
    pub knowledge_file: Option<PathBuf>,
    pub json: bool,
}

pub fn default_history_path() -> PathBuf {
    if let Ok(p) = std::env::var("ZLOM_AI_HISTORY") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(p) = std::env::var("ZLOM_AI_HOME") {
        if !p.is_empty() {
            return PathBuf::from(p).join("history.rdza");
        }
    }
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() => PathBuf::from(home).join(".zlom-ai").join("history.rdza"),
        _ => PathBuf::from(".zlom-ai").join("history.rdza"),
    }
}

fn env_opt(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|s| !s.trim().is_empty())
}

impl Config {
    pub fn from_env() -> Config {
        Config {
            lang: env_opt("ZLOM_AI_LANG").and_then(|s| Lang::parse(&s).ok()),
            history_path: default_history_path(),
            no_history: env_opt("ZLOM_AI_NO_HISTORY")
                .map(|v| v == "1")
                .unwrap_or(false),
            ollama_url: env_opt("ZLOM_AI_OLLAMA"),
            ollama_model: env_opt("ZLOM_AI_OLLAMA_MODEL"),
            model_file: env_opt("ZLOM_AI_MODEL_FILE").map(PathBuf::from),
            knowledge_file: env_opt("ZLOM_AI_KNOWLEDGE_FILE").map(PathBuf::from),
            json: false,
        }
    }
    pub fn lang_for(&self, text: &str) -> Lang {
        self.lang.unwrap_or_else(|| Lang::detect(text))
    }
}

/// Zweryfikowany endpoint ollamy: wyłącznie loopback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OllamaEndpoint {
    /// Host do nagłówka Host: (127.0.0.1 / localhost / [::1]).
    pub host_header: String,
    /// Adres IP do połączenia — localhost mapujemy wprost na
    /// 127.0.0.1, bez DNS (brak wycieku zapytania i DNS-rebindingu).
    pub ip: std::net::IpAddr,
    pub port: u16,
}

impl OllamaEndpoint {
    pub fn display(&self) -> String {
        format!("http://{}:{}", self.host_header, self.port)
    }
}

/// Przyjmuje tylko `http://127.0.0.1[:port]`, `http://localhost[:port]`
/// albo `http://[::1][:port]` (opcjonalny końcowy `/`). Wszystko inne —
/// inny host, https, userinfo, ścieżka, query — jest odrzucane, zanim
/// powstanie jakiekolwiek połączenie.
pub fn validate_ollama_url(url: &str) -> Result<OllamaEndpoint, String> {
    let url = url.trim();
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("ollama: niedozwolony adres {url:?}"));
    }
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("ollama: dozwolone tylko http:// na loopback, nie {url:?}"))?;
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.is_empty()
        || authority.contains('/')
        || authority.contains('?')
        || authority.contains('#')
        || authority.contains('@')
    {
        return Err(format!(
            "ollama: niedozwolony adres {url:?} (bez ścieżki/userinfo/query)"
        ));
    }
    let (host, port) = if let Some(stripped) = authority.strip_prefix("[::1]") {
        match stripped {
            "" => ("[::1]", 11434),
            s if s.starts_with(':') => ("[::1]", parse_port(&s[1..], url)?),
            _ => return Err(format!("ollama: niedozwolony adres {url:?}")),
        }
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h, parse_port(p, url)?)
    } else {
        (authority, 11434)
    };
    let ip: std::net::IpAddr = match host {
        "127.0.0.1" | "localhost" => "127.0.0.1".parse().unwrap(),
        "[::1]" => "::1".parse().unwrap(),
        other => {
            return Err(format!(
                "ollama: host {other:?} odrzucony — dozwolony tylko loopback (127.0.0.1, localhost, [::1])"
            ))
        }
    };
    Ok(OllamaEndpoint {
        host_header: host.to_string(),
        ip,
        port,
    })
}

fn parse_port(s: &str, url: &str) -> Result<u16, String> {
    let port: u16 = s
        .parse()
        .map_err(|_| format!("ollama: zły port w {url:?}"))?;
    if port == 0 {
        return Err(format!("ollama: port 0 w {url:?}"));
    }
    Ok(port)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub path: PathBuf,
    pub size: u64,
    pub extension: String,
    pub known_extension: bool,
}

const MODEL_EXTENSIONS: &[&str] = &["gguf", "ggml", "bin", "safetensors", "onnx", "pt", "pth"];

/// Waliduje opcjonalny lokalny plik modelu: istnieje, zwykły plik,
/// niepusty. Program nie zawiera silnika inferencji (zero zależności),
/// więc pliku nie uruchamia — raportuje go `doctor`, a obsługuje go
/// lokalna ollama skonfigurowana przez użytkownika.
pub fn check_model_file(path: &Path) -> Result<ModelInfo, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("plik modelu {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "plik modelu {}: nie jest zwykłym plikiem",
            path.display()
        ));
    }
    if meta.len() == 0 {
        return Err(format!("plik modelu {}: pusty plik", path.display()));
    }
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    Ok(ModelInfo {
        path: path.to_path_buf(),
        size: meta.len(),
        known_extension: MODEL_EXTENSIONS.contains(&extension.as_str()),
        extension,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ollama_only_loopback() {
        assert_eq!(
            validate_ollama_url("http://127.0.0.1:11434").unwrap().port,
            11434
        );
        assert_eq!(validate_ollama_url("http://localhost").unwrap().port, 11434);
        assert_eq!(
            validate_ollama_url("http://localhost:9999/")
                .unwrap()
                .ip
                .to_string(),
            "127.0.0.1"
        );
        assert_eq!(
            validate_ollama_url("http://[::1]:11434")
                .unwrap()
                .ip
                .to_string(),
            "::1"
        );
        for bad in [
            "http://example.com:11434",
            "https://127.0.0.1:11434",
            "http://192.168.1.5:11434",
            "http://127.0.0.1.evil.example",
            "http://user@127.0.0.1:11434",
            "http://127.0.0.1:11434/api",
            "http://127.0.0.1:0",
            "127.0.0.1:11434",
            "",
        ] {
            assert!(validate_ollama_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn lang_detect() {
        assert_eq!(Lang::detect("jak działa rdza?"), Lang::Pl);
        assert_eq!(Lang::detect("how does rdza work?"), Lang::En);
        assert_eq!(Lang::detect("rdza"), Lang::Pl);
    }
}
