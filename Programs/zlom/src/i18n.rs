//! Minimal Polish/English message catalog for ZLOM.
//!
//! Adapted from `src/i18n.rs` of RDZA/COLA (~/workspace/RDZA-manager),
//! the package manager from the same author: same idea (a tiny
//! `match (language, key)` table, `{}` placeholders), widened to the
//! shell's messages and to `LANG` as a fallback variable.
//!
//! Language selection, in order:
//!   1. `ZLOM_LANG` (explicit override, shell variable or env),
//!   2. `LANG` (the usual locale variable, e.g. `pl_PL.UTF-8`),
//!   3. Polish.
//!
//! DEVIATION from RDZA/COLA: there, an unset `RDZA_LANG` meant
//! English. Here, when neither variable says anything, the default
//! is POLISH — ZLOM is Armani's shell and its messages have always
//! been Polish, so the out-of-the-box behaviour must not change.
//! Values `pl*` select Polish, `en*` select English (also the
//! friendly spellings `polski`/`polish`/`english`); an empty value
//! and the `C`/`POSIX` locales carry no language information and
//! are treated as unset. Any other locale (e.g. `de_DE.UTF-8`)
//! falls back to English, like in RDZA/COLA, since those are the
//! only two catalogs.
//!
//! Shell variables may differ from the process environment (a user
//! can `ZLOM_LANG=en` without exporting), so the pure
//! [`language_from`] / [`tr_lang`] / [`trf_lang`] take the values
//! explicitly; [`language`] / [`tr`] / [`trf`] are the env-based
//! convenience wrappers.
//!
//! Templates use `{}` placeholders, filled sequentially by
//! [`trf_lang`] / [`trf`]. An unknown key returns the key itself —
//! visible in the output, never silently empty — which is why
//! `tr_lang`/`tr` return `&'a str` tied to the key instead of
//! `&'static str`: returning the caller's key as `'static` would
//! require leaking memory. Call sites pass string literals, so in
//! practice they still get `&'static str`.

/// Every key in the catalog. Kept in sync with [`tr_lang`] by tests.
#[allow(dead_code)]
pub const KEYS: &[&str] = &[
    "command_not_found",
    "permission_denied",
    "no_such_file",
    "is_directory",
    "help_heading",
    "help_usage",
    "guard_prompt",
    "guard_refused",
    "job_done",
    "job_stopped",
    "job_running",
    "config_unknown_key",
    "config_malformed",
    "config_untrusted",
    "config_written",
    "tui_not_tty",
    "tui_title_history",
    "tui_title_files",
    "tui_title_jobs",
    "tui_hint",
    "unknown_option",
    "requires_argument",
    "exit_usage",
    "cd_no_such",
    "source_not_found",
    "translate_failed",
    "history_empty",
    "alias_not_found",
    "function_not_found",
    "syntax_error",
    "plugin_untrusted",
    "path_warning",
    "rc_untrusted",
    "sandbox_timeout",
    "version_line",
];

/// Classify one variable value: `Some("pl")`, `Some("en")`, or
/// `None` when the value carries no language information (empty,
/// `C`, `POSIX`) and selection should fall through.
fn classify(value: &str) -> Option<&'static str> {
    let v = value.trim().to_ascii_lowercase();
    if v.is_empty() || v == "c" || v == "posix" || v.starts_with("c.") || v.starts_with("c@") {
        return None;
    }
    if v == "pl"
        || v == "pol"
        || v == "polish"
        || v == "polski"
        || v.starts_with("pl_")
        || v.starts_with("pl-")
        || v.starts_with("pl.")
        || v.starts_with("pl@")
    {
        Some("pl")
    } else {
        // `en*` and every other locale: English is the fallback
        // catalog (same as RDZA/COLA for non-Polish values).
        Some("en")
    }
}

/// Pick the language from explicit values (pure, testable):
/// `ZLOM_LANG` first, then `LANG`, Polish when neither says
/// anything. Returns `"pl"` or `"en"`.
pub fn language_from(zlom_lang: Option<&str>, lang: Option<&str>) -> &'static str {
    zlom_lang
        .and_then(classify)
        .or_else(|| lang.and_then(classify))
        .unwrap_or("pl")
}

/// Pick the language from the process environment
/// (`ZLOM_LANG`, then `LANG`, default Polish).
pub fn language() -> &'static str {
    let zlom_lang = std::env::var("ZLOM_LANG").ok();
    let lang = std::env::var("LANG").ok();
    language_from(zlom_lang.as_deref(), lang.as_deref())
}

/// Look up `key` in the catalog for `lang` (`"pl"`/`"en"`, also
/// accepts locale spellings like `pl_PL.UTF-8`; empty/`C` means the
/// Polish default, anything else non-Polish means English).
/// Unknown keys return the key itself.
pub fn tr_lang<'a>(lang: &str, key: &'a str) -> &'a str {
    let lang = classify(lang).unwrap_or("pl");
    match (lang, key) {
        ("pl", "command_not_found") => "zlom: {}: nie znaleziono komendy",
        ("en", "command_not_found") => "zlom: {}: command not found",
        ("pl", "permission_denied") => "zlom: {}: brak uprawnień",
        ("en", "permission_denied") => "zlom: {}: permission denied",
        ("pl", "no_such_file") => "zlom: {}: nie ma takiego pliku ani katalogu",
        ("en", "no_such_file") => "zlom: {}: no such file or directory",
        ("pl", "is_directory") => "zlom: {}: to jest katalog",
        ("en", "is_directory") => "zlom: {}: is a directory",
        ("pl", "help_heading") => "Komendy wbudowane:",
        ("en", "help_heading") => "Built-in commands:",
        ("pl", "help_usage") => "Użycie: zlom [opcje] [skrypt [argumenty]]",
        ("en", "help_usage") => "Usage: zlom [options] [script [arguments]]",
        ("pl", "guard_prompt") => "zlom: UWAGA (strażnik): {}. Kontynuować? [y/N] ",
        ("en", "guard_prompt") => "zlom: WARNING (guard): {}. Continue? [y/N] ",
        ("pl", "guard_refused") => "zlom: strażnik: odmowa wykonania: {} (ZLOM_STRICT=1)",
        ("en", "guard_refused") => "zlom: guard: refused to run: {} (ZLOM_STRICT=1)",
        // Jobs: id, exit code / signal, description (running: no code).
        ("pl", "job_done") => "[{}] Zakończone ({}) {}",
        ("en", "job_done") => "[{}] Done ({}) {}",
        ("pl", "job_stopped") => "[{}] Zatrzymane (sygnał {}) {}",
        ("en", "job_stopped") => "[{}] Stopped (signal {}) {}",
        ("pl", "job_running") => "[{}] Działa {}",
        ("en", "job_running") => "[{}] Running {}",
        ("pl", "config_unknown_key") => "zlom: config: nieznany klucz: {}",
        ("en", "config_unknown_key") => "zlom: config: unknown key: {}",
        ("pl", "config_malformed") => "zlom: config: błędny zapis: {}",
        ("en", "config_malformed") => "zlom: config: malformed entry: {}",
        ("pl", "config_untrusted") => {
            "zlom: UWAGA: pomijam config {}: właściciel inny niż Ty albo zapis dla grupy/innych"
        }
        ("en", "config_untrusted") => {
            "zlom: WARNING: skipping config {}: not owned by you or writable by group/others"
        }
        ("pl", "config_written") => "zlom: config: zapisano {}",
        ("en", "config_written") => "zlom: config: wrote {}",
        ("pl", "tui_not_tty") => "zlom: TUI wymaga terminala (TTY)",
        ("en", "tui_not_tty") => "zlom: TUI requires a terminal (TTY)",
        ("pl", "tui_title_history") => "Historia",
        ("en", "tui_title_history") => "History",
        ("pl", "tui_title_files") => "Pliki",
        ("en", "tui_title_files") => "Files",
        ("pl", "tui_title_jobs") => "Zadania",
        ("en", "tui_title_jobs") => "Jobs",
        ("pl", "tui_hint") => "↑/↓ wybór, Enter zatwierdź, Esc anuluj",
        ("en", "tui_hint") => "↑/↓ select, Enter confirm, Esc cancel",
        ("pl", "unknown_option") => "zlom: nieznana opcja: {} (zobacz --help)",
        ("en", "unknown_option") => "zlom: unknown option: {} (see --help)",
        ("pl", "requires_argument") => "zlom: {} wymaga argumentu",
        ("en", "requires_argument") => "zlom: {} requires an argument",
        ("pl", "exit_usage") => "użycie: exit [kod]",
        ("en", "exit_usage") => "usage: exit [code]",
        ("pl", "cd_no_such") => "zlom: cd: {}: nie ma takiego katalogu",
        ("en", "cd_no_such") => "zlom: cd: {}: no such directory",
        ("pl", "source_not_found") => "zlom: source: {}: nie ma takiego pliku",
        ("en", "source_not_found") => "zlom: source: {}: no such file",
        // from-language, to-language, error detail.
        ("pl", "translate_failed") => "zlom: translate: błąd tłumaczenia {} -> {}: {}",
        ("en", "translate_failed") => "zlom: translate: translation failed {} -> {}: {}",
        ("pl", "history_empty") => "zlom: historia jest pusta",
        ("en", "history_empty") => "zlom: history is empty",
        ("pl", "alias_not_found") => "zlom: alias: {}: brak aliasu",
        ("en", "alias_not_found") => "zlom: alias: {}: no such alias",
        ("pl", "function_not_found") => "zlom: {}: brak funkcji",
        ("en", "function_not_found") => "zlom: {}: no such function",
        ("pl", "syntax_error") => "zlom: błąd składni: {}",
        ("en", "syntax_error") => "zlom: syntax error: {}",
        // Plugin path twice: the message and its chmod hint.
        ("pl", "plugin_untrusted") => {
            "zlom: UWAGA: pomijam wtyczkę {}: właściciel inny niż Ty albo zapis dla grupy/innych (chmod 600 {})"
        }
        ("en", "plugin_untrusted") => {
            "zlom: WARNING: skipping plugin {}: not owned by you or writable by group/others (chmod 600 {})"
        }
        ("pl", "path_warning") => {
            "zlom: UWAGA: PATH zawiera pusty wpis albo '.' (bieżący katalog) — wyszukiwanie komend go pomija, ale inne programy mogą nie"
        }
        ("en", "path_warning") => {
            "zlom: WARNING: PATH contains an empty entry or '.' (current directory) — command lookup skips it, but other programs may not"
        }
        ("pl", "rc_untrusted") => {
            "zlom: UWAGA: pomijam {}: właściciel inny niż Ty albo zapis dla grupy/innych (chmod 600 ~/.zlomrc)"
        }
        ("en", "rc_untrusted") => {
            "zlom: WARNING: skipping {}: not owned by you or writable by group/others (chmod 600 ~/.zlomrc)"
        }
        ("pl", "sandbox_timeout") => {
            "zlom: --sandbox: przekroczono timeout {} s, zabijam skrypt"
        }
        ("en", "sandbox_timeout") => "zlom: --sandbox: timeout of {} s exceeded, killing script",
        ("pl", "version_line") => "zlom {} — powłoka w stylu bash/sh, w całości w Rust",
        ("en", "version_line") => "zlom {} — a bash/sh-style shell, entirely in Rust",
        _ => key,
    }
}

/// Look up `key` in the environment-selected language.
/// Unknown keys return the key itself.
#[allow(dead_code)]
pub fn tr<'a>(key: &'a str) -> &'a str {
    tr_lang(language(), key)
}

/// [`tr_lang`] with `{}` placeholders filled sequentially from
/// `args`. Extra args are ignored; a placeholder without a
/// matching arg stays as a visible `{}`. Substituted text is
/// never re-scanned, so an arg containing `{}` stays literal.
pub fn trf_lang(lang: &str, key: &str, args: &[&str]) -> String {
    let template = tr_lang(lang, key);
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    let mut next = 0;
    while let Some(pos) = rest.find("{}") {
        out.push_str(&rest[..pos]);
        if next < args.len() {
            out.push_str(args[next]);
            next += 1;
        } else {
            out.push_str("{}");
        }
        rest = &rest[pos + 2..];
    }
    out.push_str(rest);
    out
}

/// [`tr`] with `{}` placeholders filled sequentially from `args`
/// (same rules as [`trf_lang`]).
pub fn trf(key: &str, args: &[&str]) -> String {
    trf_lang(language(), key, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_selection_matrix() {
        // Neither set: Polish default (the deviation from RDZA/COLA).
        assert_eq!(language_from(None, None), "pl");
        assert_eq!(language_from(Some(""), Some("")), "pl");
        assert_eq!(language_from(Some("  "), None), "pl");
        // C/POSIX carry no language information: treated as unset.
        assert_eq!(language_from(None, Some("C")), "pl");
        assert_eq!(language_from(None, Some("C.UTF-8")), "pl");
        assert_eq!(language_from(Some("POSIX"), Some("pl_PL.UTF-8")), "pl");
        // ZLOM_LANG wins over LANG, both ways.
        assert_eq!(language_from(Some("en"), Some("pl_PL.UTF-8")), "en");
        assert_eq!(language_from(Some("pl"), Some("en_US.UTF-8")), "pl");
        // LANG alone, locale spellings.
        assert_eq!(language_from(None, Some("pl_PL.UTF-8")), "pl");
        assert_eq!(language_from(None, Some("en_GB.UTF-8")), "en");
        assert_eq!(language_from(None, Some("pl-PL")), "pl");
        assert_eq!(language_from(Some("PL"), None), "pl");
        assert_eq!(language_from(Some("en_US"), None), "en");
        // Friendly spellings.
        assert_eq!(language_from(Some("polski"), None), "pl");
        assert_eq!(language_from(Some("english"), None), "en");
        // Other locales fall back to English and, when explicit in
        // ZLOM_LANG, override LANG.
        assert_eq!(language_from(None, Some("de_DE.UTF-8")), "en");
        assert_eq!(language_from(Some("de"), Some("pl_PL.UTF-8")), "en");
    }

    #[test]
    fn both_languages_for_several_keys() {
        assert_eq!(
            tr_lang("pl", "command_not_found"),
            "zlom: {}: nie znaleziono komendy"
        );
        assert_eq!(
            tr_lang("en", "command_not_found"),
            "zlom: {}: command not found"
        );
        assert_eq!(tr_lang("pl", "help_heading"), "Komendy wbudowane:");
        assert_eq!(tr_lang("en", "help_heading"), "Built-in commands:");
        assert_eq!(tr_lang("pl", "tui_title_jobs"), "Zadania");
        assert_eq!(tr_lang("en", "tui_title_jobs"), "Jobs");
        assert_eq!(
            tr_lang("pl", "version_line"),
            "zlom {} — powłoka w stylu bash/sh, w całości w Rust"
        );
        assert_eq!(
            tr_lang("en", "version_line"),
            "zlom {} — a bash/sh-style shell, entirely in Rust"
        );
        // Locale spellings and the empty/C default work as `lang` too.
        assert_eq!(tr_lang("pl_PL.UTF-8", "history_empty"), "zlom: historia jest pusta");
        assert_eq!(tr_lang("", "history_empty"), "zlom: historia jest pusta");
        assert_eq!(tr_lang("de_DE.UTF-8", "history_empty"), "zlom: history is empty");
    }

    #[test]
    fn placeholder_substitution() {
        assert_eq!(
            trf_lang("pl", "command_not_found", &["foo"]),
            "zlom: foo: nie znaleziono komendy"
        );
        // Sequential, several placeholders.
        assert_eq!(
            trf_lang("en", "translate_failed", &["py", "rust", "boom"]),
            "zlom: translate: translation failed py -> rust: boom"
        );
        assert_eq!(
            trf_lang("pl", "job_stopped", &["2", "19", "sleep 100"]),
            "[2] Zatrzymane (sygnał 19) sleep 100"
        );
        // Same value twice (plugin path + chmod hint).
        assert_eq!(
            trf_lang("en", "plugin_untrusted", &["/x/p.zlom", "/x/p.zlom"]),
            "zlom: WARNING: skipping plugin /x/p.zlom: not owned by you or writable by group/others (chmod 600 /x/p.zlom)"
        );
        // An arg containing {} is not re-substituted.
        assert_eq!(
            trf_lang("en", "syntax_error", &["{}"]),
            "zlom: syntax error: {}"
        );
        // Missing arg leaves a visible {}; extra args are ignored.
        assert_eq!(
            trf_lang("en", "job_done", &["1"]),
            "[1] Done ({}) {}"
        );
        assert_eq!(
            trf_lang("en", "history_empty", &["ignored"]),
            "zlom: history is empty"
        );
        // No placeholders, no args.
        assert_eq!(trf_lang("pl", "exit_usage", &[]), "użycie: exit [kod]");
    }

    #[test]
    fn unknown_key_returns_key_itself() {
        assert_eq!(tr_lang("pl", "no_such_key"), "no_such_key");
        assert_eq!(tr_lang("en", "no_such_key"), "no_such_key");
        assert_eq!(trf_lang("pl", "no_such_key", &["x"]), "no_such_key");
    }

    #[test]
    fn catalog_is_complete_and_balanced() {
        assert_eq!(KEYS.len(), 35);
        for key in KEYS {
            let pl = tr_lang("pl", key);
            let en = tr_lang("en", key);
            assert_ne!(pl, *key, "missing Polish text for {key}");
            assert_ne!(en, *key, "missing English text for {key}");
            assert!(!pl.is_empty() && !en.is_empty(), "empty text for {}", key);
            assert_ne!(pl, en, "Polish and English identical for {key}");
            assert_eq!(
                pl.matches("{}").count(),
                en.matches("{}").count(),
                "placeholder count differs between languages for {key}"
            );
        }
    }
}

/// Język z zmiennych powłoki (ZLOM_LANG/LANG mogą być nieeksportowane).
pub fn shell_lang(shell: &crate::shell::Shell) -> &'static str {
    language_from(shell.get_var("ZLOM_LANG"), shell.get_var("LANG"))
}

/// Komunikat z katalogu w języku powłoki, z placeholderami.
pub fn tr_shell(shell: &crate::shell::Shell, key: &str, args: &[&str]) -> String {
    trf_lang(shell_lang(shell), key, args)
}
