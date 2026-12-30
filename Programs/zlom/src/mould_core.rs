//! Rdzeń MOULD obok rdzenia Rust: osadzony parser/kompilator języka
//! MOULD (crate `mould` + frontend Translations), kształty `mould`,
//! capability deklarowane w źródle, uruchamianie `.mould` przez
//! kompilację do Rusta i rustc. Rdzeń Rust aplikacji zostaje bez zmian.

use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, PartialEq)]
pub struct MouldInfo {
    pub manifest_name: Option<String>,
    pub capabilities: Vec<String>,
    pub shapes: Vec<String>,
}

/// Parsuje i waliduje źródło MOULD (kształty, typy, capability).
pub fn check_source(source: &str) -> Result<MouldInfo, String> {
    let (program, info, _shapes) = mould::parse_with_info(source)?;
    mould::check(&program)?;
    Ok(MouldInfo {
        manifest_name: info.manifest_name,
        capabilities: info.capabilities,
        shapes: info.shapes,
    })
}

pub fn check_file(path: &Path) -> Result<MouldInfo, String> {
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    check_source(&source)
}

/// Kompiluje MOULD do źródła Rusta (rdzeń MOULD -> IR -> Rust).
pub fn compile_rust(source: &str) -> Result<String, String> {
    mould::compile_to_rust(source)
}

/// Tłumaczy MOULD na dowolny język Translations przez wspólny IR.
/// (API rdzenia; builtin jeszcze go nie woła.)
#[allow(dead_code)]
pub fn translate_to(source: &str, to: translations::Language) -> Result<String, String> {
    translations::translate(source, translations::Language::Mould, to).map_err(|e| e.to_string())
}

/// Uruchamia program MOULD: kompilacja do Rusta, rustc, wykonanie.
/// Zwraca stdout programu.
pub fn run_source(source: &str) -> Result<String, String> {
    let rust = compile_rust(source)?;
    let dir = std::env::temp_dir().join(format!(
        "mould-core-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let result = (|| {
        let rs = dir.join("program.rs");
        let bin = dir.join("program");
        std::fs::write(&rs, rust).map_err(|e| e.to_string())?;
        let compiled = Command::new("rustc")
            .arg("-Awarnings")
            .arg("-o")
            .arg(&bin)
            .arg(&rs)
            .output()
            .map_err(|e| format!("rustc: {e}"))?;
        if !compiled.status.success() {
            return Err(String::from_utf8_lossy(&compiled.stderr).into_owned());
        }
        let out = Command::new(&bin).output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

pub fn run_file(path: &Path) -> Result<String, String> {
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    run_source(&source)
}

/// Wspólna obsługa komendy `mould check|info|emit|run plik.mould`.
pub fn mould_command(args: &[String]) -> Result<String, String> {
    let (cmd, file) = match args {
        [cmd, file] => (cmd.as_str(), file.as_str()),
        _ => return Err("usage: mould check|info|emit|run <plik.mould>".into()),
    };
    let path = Path::new(file);
    match cmd {
        "check" => {
            check_file(path)?;
            Ok(format!("{file}: ok"))
        }
        "info" => {
            let info = check_file(path)?;
            Ok(format!(
                "manifest: {}\ncapabilities: {}\nshapes: {}",
                info.manifest_name.as_deref().unwrap_or("-"),
                if info.capabilities.is_empty() {
                    "-".into()
                } else {
                    info.capabilities.join(", ")
                },
                if info.shapes.is_empty() {
                    "-".into()
                } else {
                    info.shapes.join(", ")
                }
            ))
        }
        "emit" => {
            let source =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            compile_rust(&source)
        }
        "run" => run_file(path),
        other => Err(format!("nieznana akcja mould {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "manifest {\n    name = \"app\"\n    permissions = fs_read\n}\nmould Punkt {\n    x: int;\n    y: int;\n}\nfn main[] {\n    let p = Punkt[20, 22];\n    print[p.x + p.y];\n}\n";

    #[test]
    fn mould_core_check_shapes_capabilities() {
        let info = check_source(SRC).unwrap();
        assert_eq!(info.manifest_name.as_deref(), Some("app"));
        assert_eq!(info.capabilities, vec!["fs_read"]);
        assert_eq!(info.shapes, vec!["Punkt"]);
        // capability bez deklaracji odrzucona przez rdzeń MOULD
        assert!(
            check_source("fn main[] { print[read_file[\"/etc/hosts\"]]; }").is_err()
                || compile_rust("fn main[] { print[read_file[\"/etc/hosts\"]]; }").is_err()
        );
    }

    #[test]
    fn mould_core_compile_and_translate() {
        let rust = compile_rust(SRC).unwrap();
        assert!(rust.contains("struct Punkt"), "{rust}");
        let py = translate_to(SRC, translations::Language::Python).unwrap();
        assert!(py.contains("class Punkt"), "{py}");
    }
}
