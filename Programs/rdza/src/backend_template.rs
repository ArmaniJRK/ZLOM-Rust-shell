//! SZABLON backendu budowania — skopiuj ten plik, zmień nazwę i TODO.
//!
//! Ten moduł NIE jest zarejestrowany w `backend::registry()`; to wzór
//! do kopiowania. Szybszy start: `rdza backend new <nazwa>` generuje
//! szkielet z deskryptorem COLA i stubem modułu. Dokumentacja:
//! `docs/backend.md`.
//!
//! Kroki po skopiowaniu:
//! 1. Zmień `TemplateBackend` i `"template"` na nazwę narzędzia.
//! 2. W `detect` wpisz plik znacznika, np. `build.ninja`.
//! 3. W akcjach wpisz prawdziwe komendy narzędzia.
//! 4. Dopisz `mod twoj_backend;` w `main.rs` i zarejestruj
//!    w `backend::registry()` oraz w `build::detect_backend`
//!    (nazwa dla `--system` i automatyczne wykrywanie).
//! 5. Dodaj testy wykrywania i budowania na projekcie tymczasowym.
//!
//! Zasady bezpieczeństwa: kroki działają w katalogu projektu, bez
//! powłoki, argumenty jako lista; nie buduj komend z niezaufanych
//! stringów i nie wychodź poza projekt.

#![allow(dead_code)]

use std::path::Path;

use crate::backend::BuildBackend;
use crate::build::execute;

pub struct TemplateBackend;

impl BuildBackend for TemplateBackend {
    fn name(&self) -> &'static str {
        // TODO: nazwa backendu, ta sama co dla `--system`.
        "template"
    }

    fn detect(&self, root: &Path) -> bool {
        // TODO: plik znacznika Twojego narzędzia.
        root.join("TODO.marker").is_file()
    }

    fn build(&self, root: &Path, extra: &[String]) -> Result<(), String> {
        // TODO: komenda budowania; `extra` to argumenty użytkownika.
        let mut args = vec!["build".to_string()];
        args.extend_from_slice(extra);
        execute("template-tool", &args, root)
    }

    fn test(&self, root: &Path, extra: &[String]) -> Result<(), String> {
        let mut args = vec!["test".to_string()];
        args.extend_from_slice(extra);
        execute("template-tool", &args, root)
    }

    fn install(&self, root: &Path, extra: &[String]) -> Result<(), String> {
        // Brak standardowej instalacji? Zwróć jasny błąd, jak Gradle:
        // Err("template backend has no standard install action".into())
        let mut args = vec!["install".to_string()];
        args.extend_from_slice(extra);
        execute("template-tool", &args, root)
    }

    fn clean(&self, root: &Path) -> Result<(), String> {
        execute("template-tool", &["clean".into()], root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn template_detects_marker_file() {
        let d = tempfile::tempdir().unwrap();
        let backend = TemplateBackend;
        assert!(!backend.detect(d.path()));
        fs::write(d.path().join("TODO.marker"), "").unwrap();
        assert!(backend.detect(d.path()));
        assert_eq!(backend.name(), "template");
    }
}
