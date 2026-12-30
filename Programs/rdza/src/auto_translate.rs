//! Automatyczne tłumaczenie pakietów w obcych językach na Rust.
//!
//! Gdy pakiet aplikacji ma `package.language` inny niż rust/native
//! (python, node, kotlin, c, cpp, ruby) albo entrypoint z obcym
//! rozszerzeniem, RDZA przy instalacji sama tłumaczy entrypoint na
//! Rust przez bibliotekę Translations z tego repozytorium, kompiluje
//! go rustc i zapisuje binarkę w target/release/. `rdza run` używa
//! potem tej binarki zamiast interpretera. Wyłączenie:
//! RDZA_NO_AUTOTRANSLATE=1 (wtedy działa dawna ścieżka runtime).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use translations::Language;

pub fn disabled() -> bool {
    std::env::var_os("RDZA_NO_AUTOTRANSLATE").is_some_and(|v| v != "0")
}

/// Język z nazwy w manifeście (python/node/kotlin/c/cpp/ruby...).
pub fn language_from_name(name: &str) -> Option<Language> {
    match name.to_ascii_lowercase().as_str() {
        "python" | "py" => Some(Language::Python),
        "node" | "nodejs" | "javascript" | "js" => Some(Language::JavaScript),
        "kotlin" | "kt" => Some(Language::Kotlin),
        "c" => Some(Language::C),
        "cpp" | "c++" | "cxx" => Some(Language::Cpp),
        "ruby" | "rb" => Some(Language::Ruby),
        "rust" | "rs" => Some(Language::Rust),
        _ => None,
    }
}

/// Język z rozszerzenia pliku entrypointa.
pub fn language_from_path(path: &Path) -> Option<Language> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "py" => Some(Language::Python),
        "js" | "mjs" => Some(Language::JavaScript),
        "kt" | "kts" => Some(Language::Kotlin),
        "c" | "h" => Some(Language::C),
        "cpp" | "cc" | "cxx" | "hpp" => Some(Language::Cpp),
        "rb" => Some(Language::Ruby),
        "rs" => Some(Language::Rust),
        _ => None,
    }
}

/// Czy pakiet wymaga automatycznego tłumaczenia na Rust.
pub fn needs_translation(manifest_language: &str, entrypoint: Option<&Path>) -> Option<Language> {
    if disabled() {
        return None;
    }
    let lang = language_from_name(manifest_language)
        .or_else(|| entrypoint.and_then(language_from_path))?;
    if lang == Language::Rust {
        None
    } else {
        Some(lang)
    }
}

pub fn translated_binary(package_dir: &Path, bin_name: &str) -> PathBuf {
    package_dir.join("target").join("release").join(bin_name)
}

/// Tłumaczy entrypoint na Rust i kompiluje do target/release/<bin>.
/// Zwraca ścieżkę binarki. Błąd tłumaczenia/kompilacji jest jasny
/// i nie zostawia połowicznej instalacji binarki.
pub fn translate_and_build(
    package_dir: &Path,
    entrypoint: &Path,
    from: Language,
    bin_name: &str,
) -> Result<PathBuf, String> {
    let source = fs::read_to_string(entrypoint)
        .map_err(|e| format!("cannot read {}: {e}", entrypoint.display()))?;
    eprintln!(
        "rdza: konflikt języka: pakiet jest w {}, tłumaczę automatycznie na Rust ({}2rust)",
        from.name(),
        short_name(from)
    );
    let rust = translations::translate(&source, from, Language::Rust)
        .map_err(|e| format!("auto-translation {} -> rust failed: {e}", from.name()))?;
    let translated_dir = package_dir.join("translated");
    fs::create_dir_all(&translated_dir).map_err(|e| e.to_string())?;
    let rs_path = translated_dir.join("main.rs");
    fs::write(&rs_path, rust).map_err(|e| e.to_string())?;
    let binary = translated_binary(package_dir, bin_name);
    if let Some(parent) = binary.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let status = Command::new("rustc")
        .args(["--edition=2021", "-O"])
        .arg(&rs_path)
        .arg("-o")
        .arg(&binary)
        .status()
        .map_err(|e| format!("cannot start rustc (needed for auto-translation): {e}"))?;
    if !status.success() {
        let _ = fs::remove_file(&binary);
        return Err(format!(
            "rustc failed compiling auto-translated {} (source kept at {})",
            entrypoint.display(),
            rs_path.display()
        ));
    }
    eprintln!("rdza: przetłumaczono i zbudowano {}", binary.display());
    Ok(binary)
}

fn short_name(lang: Language) -> &'static str {
    match lang {
        Language::Python => "py",
        Language::JavaScript => "node",
        Language::Kotlin => "kotlin",
        Language::C => "c",
        Language::Cpp => "cpp",
        Language::Ruby => "ruby",
        Language::Rust => "rust",
    }
}

/// `rdza translate [--from LANG] [--to LANG] [PLIK] [-o WYJŚCIE]`
/// oraz dawne formy routes|plan/python2rust obsługuje translations::run.
pub fn translate_command(args: &[String]) -> Result<(), String> {
    let mut from: Option<Language> = None;
    let mut to = Language::Rust;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--from" => {
                i += 1;
                let name = args.get(i).ok_or("usage: rdza translate --from <LANG>")?;
                from = Some(
                    language_from_name(name)
                        .ok_or_else(|| format!("unknown language: {name}"))?,
                );
            }
            "--to" => {
                i += 1;
                let name = args.get(i).ok_or("usage: rdza translate --to <LANG>")?;
                to = language_from_name(name)
                    .ok_or_else(|| format!("unknown language: {name}"))?;
            }
            "-o" | "--output" => {
                i += 1;
                output = Some(PathBuf::from(
                    args.get(i).ok_or("usage: rdza translate -o <FILE>")?,
                ));
            }
            "--help" | "-h" => {
                println!(
                    "rdza translate [--from LANG] [--to LANG] [PLIK] [-o WYJŚCIE]\n\
                     Języki: rust python kotlin node c cpp ruby. Bez PLIK czyta stdin,\n\
                     język źródłowy z rozszerzenia, docelowy domyślnie rust."
                );
                return Ok(());
            }
            other if other.starts_with('-') && other != "-" => {
                return Err(format!("unknown option: {other}"));
            }
            other => input = Some(PathBuf::from(other)),
        }
        i += 1;
    }
    let (source, from) = match &input {
        Some(path) => (
            fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?,
            from.or_else(|| language_from_path(path))
                .ok_or("cannot detect source language; pass --from <LANG>")?,
        ),
        None => {
            use std::io::Read;
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .map_err(|e| e.to_string())?;
            (text, from.ok_or("pass --from <LANG> when reading stdin")?)
        }
    };
    let result = translations::translate(&source, from, to)
        .map_err(|e| format!("translation {} -> {} failed: {e}", from.name(), to.name()))?;
    match output {
        Some(path) => fs::write(&path, result).map_err(|e| e.to_string())?,
        None => print!("{result}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_languages() {
        assert_eq!(language_from_name("python"), Some(Language::Python));
        assert_eq!(language_from_name("node"), Some(Language::JavaScript));
        assert_eq!(language_from_name("cpp"), Some(Language::Cpp));
        assert_eq!(language_from_name("native"), None);
        assert_eq!(
            language_from_path(Path::new("main.rb")),
            Some(Language::Ruby)
        );
        assert_eq!(needs_translation("rust", None), None);
        assert_eq!(
            needs_translation("python", Some(Path::new("main.py"))),
            Some(Language::Python)
        );
    }

    #[test]
    fn translates_python_source() {
        let rust = translations::translate(
            "x = 40 + 2\nprint(x)\n",
            Language::Python,
            Language::Rust,
        )
        .unwrap();
        assert!(rust.contains("println!"));
    }
}
