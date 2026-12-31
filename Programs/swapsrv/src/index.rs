//! Index programów i modułów SWAPSRV (`GET /index`,
//! `swapsrv index`): co można współdzielić między programami.
//!
//! Index składa się z trzech części:
//! - `programs`: programy ekosystemu ZLOM z wersjami (wersja
//!   z Cargo.toml przy repo, inaczej z manifestu wrappera),
//! - `wrappers`: manifesty `Programs/wrappers/*.rdza` (nazwa,
//!   wersja, opis, capabilities, publish/subscribe, autonomous),
//! - `modules`: artefakty opublikowane w SWAPSRV (nazwa, wersja,
//!   kind, platforma, SHA-256, rozmiar).
//!
//! Index jest lokalny (localhost), odczyt bez tokenu tylko
//! z loopback; zapis/publikacja dalej wymagają tokenu i zgody.
//! Index nigdy nie zawiera sekretów, tokenów ani ścieżek domowych.

use crate::format;
use std::path::{Path, PathBuf};

/// Program ekosystemu: (nazwa, katalog w repo, opis).
pub const ECOSYSTEM: &[(&str, &str, &str)] = &[
    ("zlom", "Programs/zlom", "powłoka ZLOM"),
    ("rdza", "Programs/rdza", "menedżer pakietów RDZA"),
    ("cola", "Programs/rdza", "builder COLA (osobny program)"),
    ("mouldc", "Programs/mould", "kompilator języka MOULD"),
    (
        "translations",
        "Translations",
        "Translations + 56 programów język2język",
    ),
    ("translate", "Translations", "tłumacz kodu translate"),
    ("swapsrv", "Programs/swapsrv", "serwer modułów SWAPSRV"),
    ("cx80", "Programs/cx80", "CX80 język x11, silnik 11 rdzeni"),
    ("zlom-edit", "Programs/zlom-edit", "edytor TUI"),
    ("zlom-proc", "Programs/zlom-proc", "menedżer procesów"),
    ("zlom-db", "Programs/zlom-db", "lokalna baza"),
    ("zlom-dev", "Programs/zlom-dev", "centrum deweloperskie"),
    (
        "zlom-ai",
        "Programs/zlom-ai",
        "offline asystent i aplikacja audytująca",
    ),
    ("zlom-usb", "Programs/zlom-usb", "urządzenia USB"),
    (
        "clamav",
        "",
        "moduł bezpieczeństwa: ClamAV (zlom-ai test clamav)",
    ),
    (
        "auditd",
        "",
        "moduł bezpieczeństwa: Linux Audit (zlom-ai test auditd)",
    ),
    (
        "wazuh",
        "",
        "moduł bezpieczeństwa: Wazuh (zlom-ai test wazuh)",
    ),
    (
        "opendkim",
        "",
        "moduł bezpieczeństwa: OpenDKIM (zlom-ai test opendkim)",
    ),
    (
        "meth",
        "",
        "moduł bezpieczeństwa: meth, metadata binarek (zlom-ai test meth)",
    ),
];

#[derive(Debug, Clone, PartialEq)]
pub struct WrapperEntry {
    pub name: String,
    pub version: String,
    pub description: String,
    pub command: Vec<String>,
    pub capabilities: Vec<String>,
    pub publish: Vec<String>,
    pub subscribe: Vec<String>,
    pub autonomous: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProgramEntry {
    pub name: String,
    pub version: String,
    pub description: String,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModuleEntry {
    pub name: String,
    pub version: String,
    pub kind: String,
    pub platform: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Index {
    pub programs: Vec<ProgramEntry>,
    pub wrappers: Vec<WrapperEntry>,
    pub modules: Vec<ModuleEntry>,
}

fn list_value(block: &format::Block, key: &str) -> Vec<String> {
    match block.get(key) {
        Some(format::Value::List(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect(),
        Some(format::Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

/// Parsuje manifest wrappera (`wrapper { ... }`).
pub fn parse_wrapper(text: &str) -> Option<WrapperEntry> {
    let doc = format::parse(text).ok()?;
    let block = doc.block("wrapper")?;
    Some(WrapperEntry {
        name: block.get_str("name")?.to_string(),
        version: block.get_str("version").unwrap_or("").to_string(),
        description: block.get_str("description").unwrap_or("").to_string(),
        command: list_value(block, "command"),
        capabilities: list_value(block, "capabilities"),
        publish: list_value(block, "publish"),
        subscribe: list_value(block, "subscribe"),
        autonomous: block
            .get("autonomous")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    })
}

/// Wczytuje manifesty wrapperów z katalogu (maks. 256 plików,
/// każdy maks. 64 KiB; błędne manifesty pomijane).
pub fn load_wrappers(dir: &Path) -> Vec<WrapperEntry> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|e| e == "rdza").unwrap_or(false))
        .collect();
    files.sort();
    for file in files.into_iter().take(256) {
        if std::fs::metadata(&file)
            .map(|m| m.len() > 64 * 1024)
            .unwrap_or(true)
        {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&file) {
            if let Some(entry) = parse_wrapper(&text) {
                out.push(entry);
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Wersja programu z Cargo.toml w repo (sekcja package).
fn cargo_version(repo_root: &Path, dir: &str) -> Option<String> {
    if dir.is_empty() {
        return None;
    }
    let text = std::fs::read_to_string(repo_root.join(dir).join("Cargo.toml")).ok()?;
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if in_package {
            if let Some(rest) = line.strip_prefix("version") {
                if let Some(value) = rest.trim_start().strip_prefix('=') {
                    return Some(value.trim().trim_matches('"').to_string());
                }
            }
        }
    }
    None
}

/// Buduje index: programy ekosystemu (wersje z repo przy
/// katalogu wrapperów `Programs/wrappers` -> korzeń repo dwa
/// poziomy wyżej), wrappery i opublikowane moduły z root serwera.
pub fn build_index(root: &Path, wrappers_dir: Option<&Path>) -> Index {
    let wrappers = wrappers_dir.map(load_wrappers).unwrap_or_default();
    let repo_root = wrappers_dir
        .and_then(|d| d.parent())
        .and_then(|d| d.parent());
    let programs = ECOSYSTEM
        .iter()
        .map(|(name, dir, desc)| {
            let version = repo_root
                .and_then(|r| cargo_version(r, dir))
                .or_else(|| {
                    wrappers
                        .iter()
                        .find(|w| w.name == *name)
                        .map(|w| w.version.clone())
                })
                .unwrap_or_default();
            let capabilities = wrappers
                .iter()
                .find(|w| w.name == *name)
                .map(|w| w.capabilities.clone())
                .unwrap_or_default();
            ProgramEntry {
                name: name.to_string(),
                version,
                description: desc.to_string(),
                capabilities,
            }
        })
        .collect();
    let mut modules = Vec::new();
    for (name, versions) in crate::list_modules(root) {
        for v in versions {
            modules.push(ModuleEntry {
                name: name.clone(),
                version: v.version,
                kind: v.kind,
                platform: v.platform,
                sha256: v.sha256,
                size: v.size,
            });
        }
    }
    Index {
        programs,
        wrappers,
        modules,
    }
}

/// Filtr indexu: capability i/lub tekst szukany w nazwie/opisie.
pub fn filter_index(index: &Index, capability: Option<&str>, search: Option<&str>) -> Index {
    let matches = |name: &str, desc: &str, caps: &[String]| -> bool {
        let cap_ok = capability
            .map(|c| caps.iter().any(|x| x.eq_ignore_ascii_case(c)))
            .unwrap_or(true);
        let search_ok = search
            .map(|s| {
                let s = s.to_ascii_lowercase();
                name.to_ascii_lowercase().contains(&s)
                    || desc.to_ascii_lowercase().contains(&s)
                    || caps.iter().any(|c| c.to_ascii_lowercase().contains(&s))
            })
            .unwrap_or(true);
        cap_ok && search_ok
    };
    Index {
        programs: index
            .programs
            .iter()
            .filter(|p| matches(&p.name, &p.description, &p.capabilities))
            .cloned()
            .collect(),
        wrappers: index
            .wrappers
            .iter()
            .filter(|w| matches(&w.name, &w.description, &w.capabilities))
            .cloned()
            .collect(),
        modules: index
            .modules
            .iter()
            .filter(|m| {
                search
                    .map(|s| {
                        let s = s.to_ascii_lowercase();
                        m.name.to_ascii_lowercase().contains(&s)
                            || m.kind.to_ascii_lowercase().contains(&s)
                    })
                    .unwrap_or(true)
                    && capability.is_none()
            })
            .cloned()
            .collect(),
    }
}

fn json_escape(s: &str) -> String {
    s.chars()
        .flat_map(|c| match c {
            '"' => "\\\"".chars().collect::<Vec<_>>(),
            '\\' => "\\\\".chars().collect(),
            c if (c as u32) < 0x20 => format!("\\u{:04x}", c as u32).chars().collect(),
            c => vec![c],
        })
        .collect()
}

fn json_list(items: &[String]) -> String {
    items
        .iter()
        .map(|i| format!("\"{}\"", json_escape(i)))
        .collect::<Vec<_>>()
        .join(",")
}

pub fn index_json(index: &Index) -> String {
    let programs: Vec<String> = index
        .programs
        .iter()
        .map(|p| {
            format!(
                "{{\"name\":\"{}\",\"version\":\"{}\",\"description\":\"{}\",\"capabilities\":[{}]}}",
                json_escape(&p.name),
                json_escape(&p.version),
                json_escape(&p.description),
                json_list(&p.capabilities)
            )
        })
        .collect();
    let wrappers: Vec<String> = index
        .wrappers
        .iter()
        .map(|w| {
            format!(
                "{{\"name\":\"{}\",\"version\":\"{}\",\"description\":\"{}\",\"command\":[{}],\"capabilities\":[{}],\"publish\":[{}],\"subscribe\":[{}],\"autonomous\":{}}}",
                json_escape(&w.name),
                json_escape(&w.version),
                json_escape(&w.description),
                json_list(&w.command),
                json_list(&w.capabilities),
                json_list(&w.publish),
                json_list(&w.subscribe),
                w.autonomous
            )
        })
        .collect();
    let modules: Vec<String> = index
        .modules
        .iter()
        .map(|m| {
            format!(
                "{{\"name\":\"{}\",\"version\":\"{}\",\"kind\":\"{}\",\"platform\":\"{}\",\"sha256\":\"{}\",\"size\":{}}}",
                json_escape(&m.name),
                json_escape(&m.version),
                json_escape(&m.kind),
                json_escape(&m.platform),
                json_escape(&m.sha256),
                m.size
            )
        })
        .collect();
    format!(
        "{{\"server\":\"swapsrv-index\",\"programs\":[{}],\"wrappers\":[{}],\"modules\":[{}]}}",
        programs.join(","),
        wrappers.join(","),
        modules.join(",")
    )
}

/// Index w formacie .rdza (dla programów ekosystemu bez JSON-a).
pub fn index_rdza(index: &Index) -> String {
    let mut out = String::from("# Index programów/modułów SWAPSRV (lokalny, bez sekretów)\n");
    for p in &index.programs {
        out.push_str(&format!(
            "program {{\n    name = \"{}\"\n    version = \"{}\"\n    description = \"{}\"\n    capabilities = [{}]\n}}\n",
            crate::rdza_escape(&p.name),
            crate::rdza_escape(&p.version),
            crate::rdza_escape(&p.description),
            p.capabilities
                .iter()
                .map(|c| format!("\"{}\"", crate::rdza_escape(c)))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    for w in &index.wrappers {
        out.push_str(&format!(
            "wrapper {{\n    name = \"{}\"\n    version = \"{}\"\n    description = \"{}\"\n    capabilities = [{}]\n    publish = [{}]\n    subscribe = [{}]\n    autonomous = {}\n}}\n",
            crate::rdza_escape(&w.name),
            crate::rdza_escape(&w.version),
            crate::rdza_escape(&w.description),
            w.capabilities
                .iter()
                .map(|c| format!("\"{}\"", crate::rdza_escape(c)))
                .collect::<Vec<_>>()
                .join(", "),
            w.publish
                .iter()
                .map(|c| format!("\"{}\"", crate::rdza_escape(c)))
                .collect::<Vec<_>>()
                .join(", "),
            w.subscribe
                .iter()
                .map(|c| format!("\"{}\"", crate::rdza_escape(c)))
                .collect::<Vec<_>>()
                .join(", "),
            w.autonomous
        ));
    }
    for m in &index.modules {
        out.push_str(&format!(
            "module {{\n    name = \"{}\"\n    version = \"{}\"\n    kind = \"{}\"\n    platform = \"{}\"\n    sha256 = \"{}\"\n    size = {}\n}}\n",
            crate::rdza_escape(&m.name),
            crate::rdza_escape(&m.version),
            crate::rdza_escape(&m.kind),
            crate::rdza_escape(&m.platform),
            crate::rdza_escape(&m.sha256),
            m.size
        ));
    }
    out
}

/// Czytelna lista do terminala (`swapsrv index` bez --json).
pub fn index_text(index: &Index) -> String {
    let mut lines = vec![format!(
        "index SWAPSRV: {} programów, {} wrapperów, {} modułów",
        index.programs.len(),
        index.wrappers.len(),
        index.modules.len()
    )];
    for p in &index.programs {
        lines.push(format!(
            "  program {:<14} {:<14} {}",
            p.name,
            if p.version.is_empty() {
                "-"
            } else {
                &p.version
            },
            p.description
        ));
    }
    for w in &index.wrappers {
        lines.push(format!(
            "  wrapper {:<14} {:<14} [{}] {}",
            w.name,
            w.version,
            w.capabilities.join(","),
            w.description
        ));
    }
    for m in &index.modules {
        lines.push(format!(
            "  moduł   {:<14} {:<14} {} {} {} B sha256:{}",
            m.name,
            m.version,
            m.kind,
            m.platform,
            m.size,
            &m.sha256[..m.sha256.len().min(12)]
        ));
    }
    lines.join("\n")
}

/// Odcisk źródeł indexu do cache: mtime+rozmiar manifestów
/// wrapperów i liczba modułów w root. Zmiana = odświeżenie.
pub fn index_fingerprint(root: &Path, wrappers_dir: Option<&Path>) -> String {
    let mut parts = Vec::new();
    if let Some(dir) = wrappers_dir {
        if let Ok(entries) = std::fs::read_dir(dir) {
            let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            files.sort();
            for file in files {
                if let Ok(meta) = std::fs::metadata(&file) {
                    let mtime = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    parts.push(format!(
                        "{}:{}:{}",
                        file.file_name().unwrap_or_default().to_string_lossy(),
                        meta.len(),
                        mtime
                    ));
                }
            }
        }
    }
    let module_count: usize = crate::list_modules(root)
        .iter()
        .map(|(_, vs)| vs.len())
        .sum();
    parts.push(format!("modules:{module_count}"));
    parts.join("|")
}

/// Znajduje katalog wrapperów: jawny z configu/CLI, env
/// SWAPSRV_WRAPPERS, Programs/wrappers od cwd w górę,
/// ~/.swapsrv/wrappers.
pub fn find_wrappers_dir(configured: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = configured {
        if dir.is_dir() {
            return Some(dir.to_path_buf());
        }
    }
    if let Ok(dir) = std::env::var("SWAPSRV_WRAPPERS") {
        let path = PathBuf::from(dir);
        if path.is_dir() {
            return Some(path);
        }
    }
    if let Ok(mut dir) = std::env::current_dir() {
        for _ in 0..6 {
            let candidate = dir.join("Programs/wrappers");
            if candidate.is_dir() {
                return Some(candidate);
            }
            if !dir.pop() {
                break;
            }
        }
    }
    let home = crate::swapsrv_autostart::swapsrv_home().join("wrappers");
    if home.is_dir() {
        return Some(home);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "wrapper {\n    name = \"zlom-ai\"\n    version = \"0.2.1\"\n    description = \"asystent\"\n    command = [\"zlom-ai\"]\n    capabilities = [\"audit\", \"clamav\"]\n    publish = [\"zlom-ai.audit.results\"]\n    subscribe = [\"zlom-ai.audit.run\"]\n    autonomous = true\n}\n";

    #[test]
    fn parse_wrapper_manifest() {
        let w = parse_wrapper(MANIFEST).unwrap();
        assert_eq!(w.name, "zlom-ai");
        assert_eq!(w.capabilities, vec!["audit", "clamav"]);
        assert!(w.autonomous);
    }

    #[test]
    fn index_json_and_filter_no_secrets() {
        let dir = std::env::temp_dir().join(format!("swapsrv-index-test-{}", std::process::id()));
        let wrappers = dir.join("Programs/wrappers");
        std::fs::create_dir_all(&wrappers).unwrap();
        std::fs::write(wrappers.join("zlom-ai.rdza"), MANIFEST).unwrap();
        let root = dir.join("modules");
        std::fs::create_dir_all(&root).unwrap();
        let index = build_index(&root, Some(&wrappers));
        assert_eq!(index.wrappers.len(), 1);
        assert!(index.programs.iter().any(|p| p.name == "zlom-ai"));
        let json = index_json(&index);
        assert!(json.contains("\"swapsrv-index\""));
        assert!(!json.contains("token"));
        assert!(!json.contains(&dir.to_string_lossy().to_string()));
        let filtered = filter_index(&index, Some("audit"), None);
        assert_eq!(filtered.wrappers.len(), 1);
        assert!(filtered.modules.is_empty());
        let searched = filter_index(&index, None, Some("clamav"));
        assert!(searched.programs.iter().any(|p| p.name == "clamav"));
        let rdza = index_rdza(&index);
        assert!(rdza.contains("program {"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
