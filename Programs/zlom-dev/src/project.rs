//! Wykrywanie projektu: Cargo.toml / Cargo.rdza / Cola.rdza
//! (legacy OdRdza.rdza), nazwa/wersja z manifestów, układ plików.
//! Szuka w górę od katalogu startowego, jak cargo/git.

use std::path::{Path, PathBuf};

pub const MANIFESTS: [&str; 4] = ["Cola.rdza", "Cargo.rdza", "Cargo.toml", "OdRdza.rdza"];

#[derive(Debug, Clone, PartialEq)]
pub struct ManifestInfo {
    pub file: String,
    pub name: Option<String>,
    pub version: Option<String>,
    pub workspace: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    pub root: PathBuf,
    pub manifests: Vec<ManifestInfo>,
    /// cola-native | rdza-manifest | cargo | legacy-odrdza | unknown
    pub kind: String,
    pub name: Option<String>,
    pub version: Option<String>,
    pub workspace: bool,
    pub has_main: bool,
    pub has_lib: bool,
    pub has_readme: bool,
    pub has_readme_en: bool,
    pub has_changelog: bool,
    pub has_man: bool,
    pub has_git: bool,
    pub lockfiles: Vec<String>,
}

fn kind_of(file: &str) -> &'static str {
    match file {
        "Cola.rdza" => "cola-native",
        "Cargo.rdza" => "rdza-manifest",
        "Cargo.toml" => "cargo",
        _ => "legacy-odrdza",
    }
}

/// Wyciąga name/version z bloku package (TOML `[package]` albo
/// .rdza `package { ... }`). Celowo lekki parser liniowy: manifest
/// projektu, nie dowolny TOML. Wartość w cudzysłowie albo goła.
pub fn parse_manifest(text: &str) -> (Option<String>, Option<String>, bool) {
    let mut name = None;
    let mut version = None;
    let mut workspace = false;
    let mut in_package = false;
    let mut depth = 0i32;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('#') {
            continue;
        }
        if line == "[workspace]" || line.starts_with("workspace {") || line == "workspace {" {
            workspace = true;
        }
        if line == "[package]" || line.starts_with("package {") || line == "package {" {
            in_package = true;
            depth = line.matches('{').count() as i32 - line.matches('}').count() as i32;
            continue;
        }
        if in_package {
            // koniec sekcji TOML albo bloku .rdza
            if line.starts_with('[') && line.ends_with(']') {
                in_package = false;
                continue;
            }
            depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
            if depth < 0 {
                in_package = false;
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                let value = value
                    .trim()
                    .trim_end_matches(',')
                    .trim()
                    .trim_matches('"')
                    .trim()
                    .to_string();
                if value.is_empty() || value.starts_with('{') {
                    continue;
                }
                match key.trim() {
                    "name" if name.is_none() => name = Some(value),
                    "version" if version.is_none() => version = Some(value),
                    _ => {}
                }
            }
            if depth == 0 && line.contains('}') {
                in_package = false;
            }
        }
    }
    (name, version, workspace)
}

fn manifests_in(dir: &Path) -> Vec<ManifestInfo> {
    let mut out = Vec::new();
    for file in MANIFESTS {
        let path = dir.join(file);
        if path.is_file() {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let (name, version, workspace) = parse_manifest(&text);
            out.push(ManifestInfo {
                file: file.to_string(),
                name,
                version,
                workspace,
            });
        }
    }
    out
}

fn has_man_page(root: &Path) -> bool {
    let man = root.join("man");
    if let Ok(entries) = std::fs::read_dir(&man) {
        for e in entries.flatten() {
            if e.path().extension().map(|x| x == "1").unwrap_or(false) {
                return true;
            }
        }
    }
    false
}

/// Wykrywa projekt od `start` w górę. Bez manifestu root = start,
/// kind = unknown (doctor zgłosi to jako FAIL, info pokaże wprost).
pub fn detect(start: &Path) -> Project {
    let start_abs = if start.is_absolute() {
        start.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(start)
    };
    let mut dir: Option<&Path> = Some(&start_abs);
    let mut root = start_abs.clone();
    let mut manifests = Vec::new();
    while let Some(d) = dir {
        let found = manifests_in(d);
        if !found.is_empty() {
            root = d.to_path_buf();
            manifests = found;
            break;
        }
        dir = d.parent();
    }
    let kind = manifests
        .first()
        .map(|m| kind_of(&m.file).to_string())
        .unwrap_or_else(|| "unknown".to_string());
    let name = manifests.iter().find_map(|m| m.name.clone());
    let version = manifests.iter().find_map(|m| m.version.clone());
    let workspace = manifests.iter().any(|m| m.workspace);
    let lockfiles = ["Cargo.lock", "cola.lock.rdza"]
        .iter()
        .filter(|f| root.join(f).is_file())
        .map(|f| f.to_string())
        .collect();
    Project {
        has_main: root.join("src/main.rs").is_file(),
        has_lib: root.join("src/lib.rs").is_file(),
        has_readme: root.join("README.md").is_file(),
        has_readme_en: root.join("README.en.md").is_file(),
        has_changelog: root.join("CHANGELOG").is_file() || root.join("CHANGELOG.md").is_file(),
        has_man: has_man_page(&root),
        has_git: root.ancestors().any(|d| d.join(".git").exists()),
        root,
        manifests,
        kind,
        name,
        version,
        workspace,
        lockfiles,
    }
}

impl Project {
    /// Rozjazdy nazwy/wersji między manifestami (doctor: WARN).
    pub fn manifest_mismatches(&self) -> Vec<String> {
        let mut out = Vec::new();
        for field in ["name", "version"] {
            let mut seen: Vec<(&str, &str)> = Vec::new();
            for m in &self.manifests {
                let v = if field == "name" { &m.name } else { &m.version };
                if let Some(v) = v {
                    if !seen.iter().any(|(_, s)| s == v) {
                        seen.push((&m.file, v));
                    }
                }
            }
            if seen.len() > 1 {
                let parts: Vec<String> = seen.iter().map(|(f, v)| format!("{f}={v}")).collect();
                out.push(format!("{field}: {}", parts.join(", ")));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_toml_and_rdza() {
        let (n, v, w) = parse_manifest(
            "[package]\nname = \"zlom-dev\"\nversion = \"0.1.0\"\n[dependencies]\nname = \"x\"\n",
        );
        assert_eq!(n.as_deref(), Some("zlom-dev"));
        assert_eq!(v.as_deref(), Some("0.1.0"));
        assert!(!w);
        let (n, v, w) =
            parse_manifest("package {\n name = \"a\"\n version = \"1.2\"\n}\nworkspace {\n}\n");
        assert_eq!(n.as_deref(), Some("a"));
        assert_eq!(v.as_deref(), Some("1.2"));
        assert!(w);
    }

    #[test]
    fn detect_walks_up() {
        let base = std::env::temp_dir().join(format!("zlom-dev-proj-{}", std::process::id()));
        let sub = base.join("src/deep");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(
            base.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.2.0\"\n",
        )
        .unwrap();
        std::fs::write(
            base.join("Cola.rdza"),
            "package {\n name = \"demo\"\n version = \"0.3.0\"\n}\n",
        )
        .unwrap();
        let p = detect(&sub);
        assert_eq!(p.root, base);
        assert_eq!(p.kind, "cola-native");
        assert_eq!(p.manifests.len(), 2);
        assert_eq!(p.manifest_mismatches().len(), 1);
        let _ = std::fs::remove_dir_all(&base);
    }
}
