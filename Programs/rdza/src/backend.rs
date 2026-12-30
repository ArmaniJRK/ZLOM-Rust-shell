//! Rejestr backendów budowania RDZA.
//!
//! Każdy backend implementuje [`BuildBackend`]: wykrywanie projektu po
//! pliku znacznika oraz akcje build/test/install/clean. Istniejące
//! backendy (COLA, Cargo, CMake, Make, npm, Python, Gradle) i nowy
//! backend `script` (build.sh/test.sh/install.sh/clean.sh) są
//! zarejestrowane w [`registry`]. Szablon do kopiowania:
//! `src/backend_template.rs`, dokumentacja: `docs/backend.md`.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::build::{build_with, clean_with, detect_backend, execute, project_root, Backend};

/// Kontrakt backendu budowania. Implementacja ma być cienka: wykryj
/// projekt, wywołaj narzędzie w katalogu projektu, zwróć błąd jako
/// `String`. Katalog roboczy kroków musi zostać w projekcie.
pub trait BuildBackend {
    fn name(&self) -> &'static str;
    /// Czy ten backend pasuje do projektu w `root` (plik znacznika).
    #[allow(dead_code)] // API backendow budowania
    fn detect(&self, root: &Path) -> bool;
    fn build(&self, root: &Path, extra: &[String]) -> Result<(), String>;
    fn test(&self, root: &Path, extra: &[String]) -> Result<(), String>;
    fn install(&self, root: &Path, extra: &[String]) -> Result<(), String>;
    fn clean(&self, root: &Path) -> Result<(), String>;
}

/// Opakowanie istniejących backendów z `build.rs` w trait.
pub struct RegisteredBackend(pub Backend);

#[allow(dead_code)] // API backendow budowania
fn marker(backend: Backend, root: &Path) -> bool {
    let any = |names: &[&str]| names.iter().any(|n| root.join(n).is_file());
    match backend {
        Backend::Cola => crate::cola::descriptor_path(root).is_some(),
        Backend::Cargo => any(&["Cargo.toml"]),
        Backend::Cmake => any(&["CMakeLists.txt"]),
        Backend::Make => any(&["Makefile", "makefile", "GNUmakefile"]),
        Backend::Node => any(&["package.json"]),
        Backend::Python => any(&["pyproject.toml", "setup.py", "requirements.txt"]),
        Backend::Gradle => any(&[
            "settings.gradle",
            "settings.gradle.kts",
            "build.gradle",
            "build.gradle.kts",
            "gradlew",
        ]),
        Backend::Script => any(&["build.sh"]),
    }
}

impl BuildBackend for RegisteredBackend {
    fn name(&self) -> &'static str {
        self.0.name()
    }
    fn detect(&self, root: &Path) -> bool {
        marker(self.0, root)
    }
    fn build(&self, root: &Path, extra: &[String]) -> Result<(), String> {
        build_with(self.0, root, extra)
    }
    fn clean(&self, root: &Path) -> Result<(), String> {
        clean_with(self.0, root)
    }
    fn test(&self, root: &Path, extra: &[String]) -> Result<(), String> {
        let mut args: Vec<String> = Vec::new();
        let program = match self.0 {
            Backend::Cola => return crate::cola::run(root, "test", extra),
            Backend::Cargo => {
                args.push("test".into());
                "cargo"
            }
            Backend::Cmake => {
                args = vec!["--test-dir".into(), "build".into()];
                "ctest"
            }
            Backend::Make => {
                args.push("test".into());
                "make"
            }
            Backend::Node => {
                args = vec!["test".into()];
                "npm"
            }
            Backend::Python => {
                args = vec!["-m".into(), "pytest".into()];
                "python"
            }
            Backend::Gradle => {
                args.push("test".into());
                if root.join("gradlew").is_file() {
                    "./gradlew"
                } else {
                    "gradle"
                }
            }
            Backend::Script => {
                if !root.join("test.sh").is_file() {
                    return Err("script backend: test.sh is missing".into());
                }
                args.push("test.sh".into());
                "sh"
            }
        };
        args.extend_from_slice(extra);
        execute(program, &args, root)
    }
    fn install(&self, root: &Path, extra: &[String]) -> Result<(), String> {
        let mut args: Vec<String> = Vec::new();
        let program = match self.0 {
            Backend::Cola => return crate::cola::run(root, "install", extra),
            Backend::Cargo => {
                args = vec!["install".into(), "--path".into(), ".".into()];
                "cargo"
            }
            Backend::Cmake => {
                args = vec!["--install".into(), "build".into()];
                "cmake"
            }
            Backend::Make => {
                args.push("install".into());
                "make"
            }
            Backend::Node => {
                args = vec!["install".into(), "-g".into(), ".".into()];
                "npm"
            }
            Backend::Python => {
                args = vec!["-m".into(), "pip".into(), "install".into(), ".".into()];
                "python"
            }
            Backend::Gradle => {
                return Err(
                    "gradle backend has no standard install action; use Cola.rdza descriptor"
                        .into(),
                )
            }
            Backend::Script => {
                if !root.join("install.sh").is_file() {
                    return Err("script backend: install.sh is missing".into());
                }
                args.push("install.sh".into());
                "sh"
            }
        };
        args.extend_from_slice(extra);
        execute(program, &args, root)
    }
}

/// Wszystkie zarejestrowane backendy, w kolejności wykrywania.
pub fn registry() -> Vec<Box<dyn BuildBackend>> {
    [
        Backend::Cola,
        Backend::Cargo,
        Backend::Cmake,
        Backend::Make,
        Backend::Script,
        Backend::Node,
        Backend::Gradle,
        Backend::Python,
    ]
    .into_iter()
    .map(|b| Box::new(RegisteredBackend(b)) as Box<dyn BuildBackend>)
    .collect()
}

#[allow(dead_code)] // API backendow budowania
pub fn backend_names() -> Vec<&'static str> {
    registry().iter().map(|b| b.name()).collect()
}

fn valid_backend_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
}

/// Pliki szkieletu nowego backendu: (ścieżka względna, treść).
pub fn scaffold_files(name: &str) -> Vec<(PathBuf, String)> {
    let module = name.replace('-', "_");
    vec![
        (
            PathBuf::from("Cola.rdza"),
            format!(
                "# Backend {name}: deskryptor COLA, działa bez kodu Rust.\n\
                 # Kroki uruchamiają się w katalogu projektu, bez powłoki.\n\n\
                 dependencies {{\n    tools = [\"sh\"]\n    libraries = []\n}}\n\n\
                 build {{\n    step {{\n        program = \"sh\"\n        args = [\"build.sh\"]\n    }}\n}}\n\n\
                 test {{\n    step {{\n        program = \"sh\"\n        args = [\"test.sh\"]\n    }}\n}}\n\n\
                 install {{\n    step {{\n        program = \"sh\"\n        args = [\"install.sh\"]\n    }}\n}}\n\n\
                 clean {{\n    step {{\n        program = \"sh\"\n        args = [\"clean.sh\"]\n    }}\n}}\n"
            ),
        ),
        (
            PathBuf::from(format!("src/{module}.rs")),
            format!(
                "//! Backend {name} — szkielet wygenerowany przez `rdza backend new {name}`.\n\
                 //! TODO: skopiuj do Programs/rdza/src/, dopisz `mod {module};`\n\
                 //! w main.rs i zarejestruj w backend::registry().\n\n\
                 use std::path::Path;\n\n\
                 use crate::backend::BuildBackend;\n                 use crate::build::execute;\n\n\
                 pub struct {}Backend;\n\n\
                 impl BuildBackend for {}Backend {{\n    \
                     fn name(&self) -> &'static str {{ \"{name}\" }}\n\n    \
                     fn detect(&self, root: &Path) -> bool {{\n        \
                         // TODO: plik znacznika Twojego narzędzia.\n        \
                         root.join(\"TODO.marker\").is_file()\n    }}\n\n    \
                     fn build(&self, root: &Path, extra: &[String]) -> Result<(), String> {{\n        \
                         let mut args = vec![\"build\".to_string()];\n        \
                         args.extend_from_slice(extra);\n        \
                         execute(\"{name}\", &args, root)\n    }}\n\n    \
                     fn test(&self, root: &Path, extra: &[String]) -> Result<(), String> {{\n        \
                         let mut args = vec![\"test\".to_string()];\n        \
                         args.extend_from_slice(extra);\n        \
                         execute(\"{name}\", &args, root)\n    }}\n\n    \
                     fn install(&self, root: &Path, extra: &[String]) -> Result<(), String> {{\n        \
                         let mut args = vec![\"install\".to_string()];\n        \
                         args.extend_from_slice(extra);\n        \
                         execute(\"{name}\", &args, root)\n    }}\n\n    \
                     fn clean(&self, root: &Path) -> Result<(), String> {{\n        \
                         execute(\"{name}\", &[\"clean\".into()], root)\n    }}\n}}\n",
                capitalize(&module),
                capitalize(&module),
            ),
        ),
        (
            PathBuf::from("README.md"),
            format!(
                "# Backend {name}\n\n\
                 Szkielet wygenerowany przez `rdza backend new {name}`.\n\n\
                 Dwa sposoby użycia:\n\n\
                 1. Bez kodu: `Cola.rdza` w katalogu projektu, potem\n    \
                    `cola build`, `cola test|install|clean`.\n\
                 2. Moduł Rust: `src/{module}.rs` skopiuj do\n    \
                    `Programs/rdza/src/`, dopisz `mod {module};` w `main.rs`\n    \
                    i zarejestruj w `backend::registry()`.\n\n\
                 Dokumentacja: `Programs/rdza/docs/backend.md`.\n"
            ),
        ),
        (
            PathBuf::from("build.sh"),
            "#!/bin/sh\n# TODO: budowanie projektu.\nset -e\necho \"build: TODO\"\n".into(),
        ),
        (
            PathBuf::from("test.sh"),
            "#!/bin/sh\nset -e\necho \"test: TODO\"\n".into(),
        ),
        (
            PathBuf::from("install.sh"),
            "#!/bin/sh\nset -e\necho \"install: TODO\"\n".into(),
        ),
        (
            PathBuf::from("clean.sh"),
            "#!/bin/sh\nset -e\necho \"clean: TODO\"\n".into(),
        ),
    ]
}

fn capitalize(s: &str) -> String {
    s.split('_')
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

/// Tworzy szkielet backendu w `dir/<name>-backend/`, nie nadpisuje.
pub fn scaffold(name: &str, dir: &Path) -> Result<PathBuf, String> {
    if !valid_backend_name(name) {
        return Err(format!(
            "invalid backend name '{name}' (lowercase letters, digits, '-' and '_', starting with a letter)"
        ));
    }
    let target = dir.join(format!("{name}-backend"));
    if target.exists() {
        return Err(format!("{} already exists", target.display()));
    }
    for (relative, content) in scaffold_files(name) {
        let path = target.join(&relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::write(&path, content).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(target)
}

/// `rdza backend list|new <nazwa> [katalog]|detect|run <akcja>`
pub fn backend_command(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("list") => {
            for backend in registry() {
                println!("{}", backend.name());
            }
            Ok(())
        }
        Some("new") => {
            let name = args
                .get(1)
                .ok_or("usage: rdza backend new <NAME> [DIR]")?;
            let dir = args
                .get(2)
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            let target = scaffold(name, &dir)?;
            println!("created {}", target.display());
            println!("next: edit {}/Cola.rdza or src/{}.rs, see docs/backend.md",
                target.display(),
                name.replace('-', "_"));
            Ok(())
        }
        Some("detect") => {
            let (root, system, _) = project_root(&args[1..])?;
            let backend = detect_backend(&root, system.as_deref())?;
            println!("{}", backend.name());
            Ok(())
        }
        Some("run") => {
            let action = args
                .get(1)
                .ok_or("usage: rdza backend run <build|test|install|clean> [--system BACKEND] [--dir DIR]")?
                .clone();
            let (root, system, extra) = project_root(&args[2..])?;
            let detected = detect_backend(&root, system.as_deref())?;
            let backend = RegisteredBackend(detected);
            eprintln!("rdza-backend: {} {}", backend.name(), action);
            match action.as_str() {
                "build" => backend.build(&root, &extra),
                "test" => backend.test(&root, &extra),
                "install" => backend.install(&root, &extra),
                "clean" => backend.clean(&root),
                other => Err(format!(
                    "unknown backend action '{other}' (build, test, install, clean)"
                )),
            }
        }
        _ => Err(
            "usage: rdza backend list | new <NAME> [DIR] | detect [--dir DIR] | run <build|test|install|clean> [--system BACKEND] [--dir DIR]"
                .into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_lists_all_backends() {
        assert_eq!(
            backend_names(),
            vec!["cola", "cargo", "cmake", "make", "script", "npm", "gradle", "python"]
        );
    }

    #[test]
    fn script_backend_detects_and_builds() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("build.sh"), "echo zbudowano > wynik.txt\n").unwrap();
        fs::write(d.path().join("test.sh"), "test -f wynik.txt\n").unwrap();
        let backend = RegisteredBackend(Backend::Script);
        assert!(backend.detect(d.path()));
        backend.build(d.path(), &[]).unwrap();
        backend.test(d.path(), &[]).unwrap();
        assert!(backend.install(d.path(), &[]).is_err());
        backend.clean(d.path()).unwrap();
    }

    #[test]
    fn scaffold_creates_skeleton_without_overwriting() {
        let d = tempfile::tempdir().unwrap();
        let target = scaffold("ninja", d.path()).unwrap();
        assert!(target.join("Cola.rdza").is_file());
        assert!(target.join("src/ninja.rs").is_file());
        assert!(target.join("README.md").is_file());
        let stub = fs::read_to_string(target.join("src/ninja.rs")).unwrap();
        assert!(stub.contains("impl BuildBackend for NinjaBackend"));
        assert!(scaffold("ninja", d.path()).is_err());
        assert!(scaffold("Zła Nazwa", d.path()).is_err());
    }
}
