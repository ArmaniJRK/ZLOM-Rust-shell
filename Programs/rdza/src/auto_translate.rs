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

/// Język z shebanga pliku (entrypoint bez rozszerzenia):
/// python/ruby/node/kotlin/tcc, niezależnie od manifestu.
pub fn language_from_shebang(content: &str) -> Option<Language> {
    let first = content.lines().next()?;
    let rest = first.strip_prefix("#!")?.trim();
    let mut parts = rest.split_whitespace();
    let program = parts.next()?;
    let base = Path::new(program)
        .file_name()?
        .to_str()?
        .to_ascii_lowercase();
    let interp = if base == "env" {
        parts
            .find(|part| !part.starts_with('-') && !part.contains('='))?
            .to_ascii_lowercase()
    } else {
        base
    };
    let interp = Path::new(&interp)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&interp)
        .to_string();
    if interp.starts_with("python") {
        Some(Language::Python)
    } else if interp.starts_with("ruby") {
        Some(Language::Ruby)
    } else if matches!(interp.as_str(), "node" | "nodejs" | "deno" | "bun") {
        Some(Language::JavaScript)
    } else if interp.starts_with("kotlin") {
        Some(Language::Kotlin)
    } else if interp == "tcc" {
        Some(Language::C)
    } else {
        None
    }
}

/// Jak needs_translation, ale z plikiem na dysku: gdy manifest
/// i rozszerzenie milczą, decyduje shebang entrypointa.
pub fn needs_translation_for_file(
    manifest_language: &str,
    entrypoint: Option<&Path>,
    file: &Path,
) -> Option<Language> {
    if let Some(lang) = needs_translation(manifest_language, entrypoint) {
        return Some(lang);
    }
    if disabled() {
        return None;
    }
    let content = fs::read_to_string(file).ok()?;
    match language_from_shebang(&content) {
        Some(Language::Rust) | None => None,
        other => other,
    }
}

/// Czy pakiet wymaga automatycznego tłumaczenia na Rust.
pub fn needs_translation(manifest_language: &str, entrypoint: Option<&Path>) -> Option<Language> {
    if disabled() {
        return None;
    }
    // Obcy język z manifestu wygrywa; gdy manifest mówi rust
    // (też wartość domyślna), a entrypoint ma obce rozszerzenie,
    // to konflikt języka i tłumaczymy według rozszerzenia.
    let lang = match language_from_name(manifest_language) {
        Some(Language::Rust) | None => entrypoint.and_then(language_from_path)?,
        Some(lang) => lang,
    };
    if lang == Language::Rust {
        None
    } else {
        Some(lang)
    }
}

/// Czy pakiet/entrypoint jest w języku MOULD (.mould).
pub fn is_mould(manifest_language: &str, entrypoint: Option<&Path>) -> bool {
    !disabled()
        && (manifest_language.eq_ignore_ascii_case("mould")
            || entrypoint
                .and_then(|p| p.extension())
                .and_then(|e| e.to_str())
                == Some("mould"))
}

/// Kompiluje entrypoint MOULD przez mould (IR -> Rust -> rustc).
pub fn translate_and_build_mould(
    package_dir: &Path,
    entrypoint: &Path,
    bin_name: &str,
) -> Result<PathBuf, String> {
    let source = fs::read_to_string(entrypoint)
        .map_err(|e| format!("cannot read {}: {e}", entrypoint.display()))?;
    eprintln!("rdza: pakiet MOULD, kompiluję mouldc -> Rust");
    let rust =
        mould::compile_to_rust(&source).map_err(|e| format!("mould compilation failed: {e}"))?;
    let translated_dir = package_dir.join("translated");
    fs::create_dir_all(&translated_dir).map_err(|e| e.to_string())?;
    let rs_path = translated_dir.join("main.rs");
    fs::write(&rs_path, rust).map_err(|e| e.to_string())?;
    let binary = translated_binary(package_dir, bin_name);
    if let Some(parent) = binary.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mode = crate::sandbox::resolve_mode(None)?;
    let spec = crate::sandbox::SandboxSpec::new(
        mode,
        package_dir,
        Some(std::time::Duration::from_secs(300)),
    );
    let args: Vec<String> = vec![
        "--edition=2021".into(),
        "-O".into(),
        rs_path.to_string_lossy().into_owned(),
        "-o".into(),
        binary.to_string_lossy().into_owned(),
    ];
    let status = crate::sandbox::run(
        &spec,
        Path::new("rustc"),
        &args,
        package_dir,
        &[],
        "rustc (mould)",
    )
    .map_err(|e| format!("cannot start rustc (needed for mould): {e}"))?;
    if !status.success() {
        let _ = fs::remove_file(&binary);
        return Err("rustc failed compiling MOULD program".into());
    }
    Ok(binary)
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
    let stem = bin_name.strip_suffix(".exe").unwrap_or(bin_name);
    if stem.is_empty()
        || stem.len() > 64
        || !stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(format!("invalid binary name: {bin_name}"));
    }
    let source = fs::read_to_string(entrypoint)
        .map_err(|e| format!("cannot read {}: {e}", entrypoint.display()))?;
    eprintln!(
        "rdza: konflikt języka: pakiet jest w {}, tłumaczę automatycznie na Rust ({}2rust)",
        from.name(),
        short_name(from)
    );
    let source = source
        .strip_prefix("#!")
        .map(|rest| rest.split_once('\n').map(|x| x.1).unwrap_or(""))
        .unwrap_or(&source);
    let rust = translations::translate(source, from, Language::Rust)
        .map_err(|e| format!("auto-translation {} -> rust failed: {e}", from.name()))?;
    let translated_dir = package_dir.join("translated");
    fs::create_dir_all(&translated_dir).map_err(|e| e.to_string())?;
    let rs_path = translated_dir.join("main.rs");
    fs::write(&rs_path, rust).map_err(|e| e.to_string())?;
    let binary = translated_binary(package_dir, bin_name);
    if let Some(parent) = binary.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mode = crate::sandbox::resolve_mode(None)?;
    let spec = crate::sandbox::SandboxSpec::new(
        mode,
        package_dir,
        Some(std::time::Duration::from_secs(300)),
    );
    let rustc_args: Vec<String> = vec![
        "--edition=2021".into(),
        "-O".into(),
        rs_path.to_string_lossy().into_owned(),
        "-o".into(),
        binary.to_string_lossy().into_owned(),
    ];
    let status = crate::sandbox::run(
        &spec,
        Path::new("rustc"),
        &rustc_args,
        package_dir,
        &[],
        "rustc (auto-translation)",
    )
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
        Language::Mould => "mould",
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
                    language_from_name(name).ok_or_else(|| format!("unknown language: {name}"))?,
                );
            }
            "--to" => {
                i += 1;
                let name = args.get(i).ok_or("usage: rdza translate --to <LANG>")?;
                to = language_from_name(name).ok_or_else(|| format!("unknown language: {name}"))?;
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
            needs_translation("rust", Some(Path::new("main.py"))),
            Some(Language::Python)
        );
        assert_eq!(
            needs_translation("python", Some(Path::new("main.py"))),
            Some(Language::Python)
        );
    }

    #[test]
    fn shebang_detection_all_languages() {
        assert_eq!(
            language_from_shebang("#!/usr/bin/env python3\n"),
            Some(Language::Python)
        );
        assert_eq!(
            language_from_shebang("#!/usr/bin/env ruby\n"),
            Some(Language::Ruby)
        );
        assert_eq!(
            language_from_shebang("#!/usr/bin/env node\n"),
            Some(Language::JavaScript)
        );
        assert_eq!(
            language_from_shebang("#!/usr/bin/env kotlin\n"),
            Some(Language::Kotlin)
        );
        assert_eq!(
            language_from_shebang("#!/usr/bin/tcc -run\n"),
            Some(Language::C)
        );
        assert_eq!(language_from_shebang("print(1)\n"), None);
        // Rozszerzenia wszystkich sześciu języków.
        for (file, lang) in [
            ("main.py", Language::Python),
            ("main.kt", Language::Kotlin),
            ("main.kts", Language::Kotlin),
            ("main.js", Language::JavaScript),
            ("main.mjs", Language::JavaScript),
            ("main.c", Language::C),
            ("main.cpp", Language::Cpp),
            ("main.cc", Language::Cpp),
            ("main.rb", Language::Ruby),
        ] {
            assert_eq!(language_from_path(Path::new(file)), Some(lang), "{file}");
        }
    }

    #[test]
    fn translates_python_source() {
        let rust =
            translations::translate("x = 40 + 2\nprint(x)\n", Language::Python, Language::Rust)
                .unwrap();
        assert!(rust.contains("println!"));
    }
}
