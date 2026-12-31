//! Rdzeń MOULD obok rdzenia Rust: osadzony parser/kompilator języka
//! MOULD (crate `mould` + frontend Translations), kształty `mould`,
//! capability deklarowane w źródle, uruchamianie `.mould` przez
//! kompilację do Rusta i rustc. Rdzeń Rust aplikacji zostaje bez zmian.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const MAX_MOULD_SOURCE_BYTES: u64 = 4 * 1024 * 1024;

fn check_source_size(source: &str) -> Result<(), String> {
    if source.len() as u64 > MAX_MOULD_SOURCE_BYTES {
        return Err("źródło MOULD za duże (limit 4 MiB)".to_string());
    }
    Ok(())
}

fn read_source(path: &Path) -> Result<String, String> {
    crate::secure_io::read_capped_string(path, MAX_MOULD_SOURCE_BYTES)
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct MouldInfo {
    pub manifest_name: Option<String>,
    pub capabilities: Vec<String>,
    pub shapes: Vec<String>,
}

/// Parsuje i waliduje źródło MOULD (kształty, typy, capability).
pub fn check_source(source: &str) -> Result<MouldInfo, String> {
    check_source_size(source)?;
    let (program, info, _shapes) = mould::parse_with_info(source)?;
    mould::check(&program)?;
    Ok(MouldInfo {
        manifest_name: info.manifest_name,
        capabilities: info.capabilities,
        shapes: info.shapes,
    })
}

pub fn check_file(path: &Path) -> Result<MouldInfo, String> {
    let source = read_source(path)?;
    check_source(&source)
}

/// Kompiluje MOULD do źródła Rusta (rdzeń MOULD -> IR -> Rust).
pub fn compile_rust(source: &str) -> Result<String, String> {
    check_source_size(source)?;
    mould::compile_to_rust(source)
}

/// Tłumaczy MOULD na dowolny język Translations przez wspólny IR.
/// (API rdzenia; builtin jeszcze go nie woła.)
#[allow(dead_code)]
pub fn translate_to(source: &str, to: translations::Language) -> Result<String, String> {
    check_source_size(source)?;
    translations::translate(source, translations::Language::Mould, to).map_err(|e| e.to_string())
}

/// Uruchamia program MOULD: kompilacja do Rusta, rustc, wykonanie.
/// Zwraca stdout programu.
pub fn run_source(source: &str) -> Result<String, String> {
    check_source_size(source)?;
    let rust = compile_rust(source)?;
    if rust.len() > 16 * 1024 * 1024 {
        return Err("wygenerowane źródło Rust za duże".to_string());
    }
    // Prywatny katalog o losowej nazwie (0700), nie przewidywalny
    // pid+czas w publicznym /tmp.
    let base = std::env::temp_dir();
    if !base.is_absolute() {
        return Err("katalog tymczasowy nie jest bezwzględny".to_string());
    }
    let mut dir = None;
    for _ in 0..32 {
        let suffix = crate::secure_io::random_hex(8).map_err(|e| e.to_string())?;
        let candidate = base.join(format!("mould-core-{}-{suffix}", std::process::id()));
        match crate::secure_io::ensure_private_dir(&candidate) {
            Ok(true) => {
                dir = Some(candidate);
                break;
            }
            Ok(false) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    let dir: PathBuf = dir.ok_or("nie udało się utworzyć katalogu tymczasowego")?;
    let result = (|| {
        let rs = dir.join("program.rs");
        let bin = dir.join(crate::os::exe_name("program"));
        crate::secure_io::write_private_atomic(&rs, rust.as_bytes(), 0o600)
            .map_err(|e| e.to_string())?;
        // rustc tylko z bezwzględnych wpisów PATH, zaufany właściciel.
        let rustc = crate::secure_io::resolve_program_env("rustc")
            .filter(|path| crate::secure_io::trusted_executable(path))
            .ok_or("rustc: nie znaleziono w bezwzględnych wpisach PATH")?;
        let mut compile = Command::new(&rustc);
        compile
            .arg("-Awarnings")
            .arg("-o")
            .arg(&bin)
            .arg(&rs)
            .env_clear()
            .env(
                "PATH",
                crate::sandbox::sanitize_path(&std::env::var("PATH").unwrap_or_default()),
            );
        if let Ok(home) = std::env::var("HOME") {
            compile.env("HOME", home);
        }
        let compiled =
            crate::secure_io::run_captured(&mut compile, Duration::from_secs(120), 1024 * 1024)
                .map_err(|e| format!("rustc: {e}"))?;
        if compiled.timed_out {
            return Err("rustc: timeout 120 s".to_string());
        }
        if !compiled.status.success() {
            return Err(crate::secure_io::sanitize_display(
                &String::from_utf8_lossy(&compiled.stderr),
            ));
        }
        let mut run = Command::new(&bin);
        run.env_clear().env(
            "PATH",
            crate::sandbox::sanitize_path(&std::env::var("PATH").unwrap_or_default()),
        );
        if let Ok(home) = std::env::var("HOME") {
            run.env("HOME", home);
        }
        let out =
            crate::secure_io::run_captured(&mut run, Duration::from_secs(30), 16 * 1024 * 1024)
                .map_err(|e| e.to_string())?;
        if out.timed_out {
            return Err("program MOULD: timeout 30 s".to_string());
        }
        if !out.status.success() {
            return Err(crate::secure_io::sanitize_display(
                &String::from_utf8_lossy(&out.stderr),
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

pub fn run_file(path: &Path) -> Result<String, String> {
    let source = read_source(path)?;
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
                crate::secure_io::sanitize_one_line(info.manifest_name.as_deref().unwrap_or("-")),
                if info.capabilities.is_empty() {
                    "-".into()
                } else {
                    crate::secure_io::sanitize_one_line(&info.capabilities.join(", "))
                },
                if info.shapes.is_empty() {
                    "-".into()
                } else {
                    crate::secure_io::sanitize_one_line(&info.shapes.join(", "))
                }
            ))
        }
        "emit" => {
            let source = read_source(path)?;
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
