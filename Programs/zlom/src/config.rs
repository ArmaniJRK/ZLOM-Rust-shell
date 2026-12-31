//! Konfiguracja użytkownika: `~/.zlom/config.rdza`.
//!
//! Plik jest w własnym formacie z RDZA (patrz [`crate::format`]),
//! tym samym, którego RDZA używa zamiast TOML-a:
//!
//! ```text
//! shell {
//!     theme = "color"        # plain | color | minimal | atom
//!     prompt = "zlom> "      # trafia do zmiennej PS1
//!     history_size = 1000
//!     suggest = true         # podpowiedzi z historii (ghost)
//!     highlight = true       # podświetlanie składni w edytorze
//! }
//! alias {
//!     ll = "ls -la"
//! }
//! env {
//!     EDITOR = "vim"
//! }
//! plugins {
//!     enabled = true
//! }
//! sandbox {
//!     mode = "limits"        # full | limits | off (domyślny tryb
//!                            # dla `zlom skrypt` i `zlom --sandbox`)
//!     timeout = 30           # sekundy; 0 = bez timeoutu ściennego
//!     clean_env = false
//! }
//! ```
//!
//! Zasady (te same co dla `~/.zlomrc` i wtyczek):
//! - brak pliku = ustawienia domyślne, bez ostrzeżeń,
//! - plik niezaufany (inny właściciel albo zapis dla grupy/innych,
//!   patrz [`crate::plugins::trusted_file`]) albo uszkodzony składniowo
//!   = ostrzeżenie i cały plik ignorowany, powłoka startuje dalej,
//! - nieznane bloki/klucze i wartości złego typu = ostrzeżenie
//!   i pominięcie tylko tego wpisu, reszta pliku działa,
//! - środowisko procesu ma pierwszeństwo przed plikiem: [`apply`]
//!   ustawia zmienną tylko, gdy nie ma jej w środowisku
//!   (`ZLOM_THEME=color zlom` wygrywa z `theme` w pliku).
//!
//! Mapowanie na zmienne, które naprawdę czytają prompt/editor/plugins/
//! history_file: `theme` -> `ZLOM_THEME` (prompt.rs), `history_size` ->
//! `ZLOM_HISTSIZE` (history_file.rs, main.rs), `suggest = false` ->
//! `ZLOM_NO_SUGGEST=1` (editor.rs), `highlight = false` ->
//! `ZLOM_NO_COLOR=1` (editor.rs; sama obecność wyłącza, jak `NO_COLOR`),
//! `plugins.enabled = false` -> `ZLOM_NO_PLUGINS=1` (plugins.rs).
//! `prompt` trafia do `PS1` — prompt.rs na razie PS1 nie czyta (motyw
//! z `ZLOM_THEME` rysuje prompt sam), więc to przygotowanie pod
//! integrację, a nie działająca zmiana wyglądu.

use crate::format::{parse, Block, Value};
use std::path::{Path, PathBuf};

/// Wczytana konfiguracja z `~/.zlom/config.rdza`.
///
/// Pola `Option` = `None`, gdy plik ich nie ustawia (albo ustawiał źle —
/// wtedy jest ostrzeżenie w `warnings`). `exists` mówi, czy plik w ogóle
/// był na dysku, także gdy został zignorowany jako niezaufany/uszkodzony.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Config {
    pub path: PathBuf,
    pub exists: bool,
    pub theme: Option<String>,
    pub prompt: Option<String>,
    pub history_size: Option<usize>,
    pub suggest: Option<bool>,
    pub highlight: Option<bool>,
    pub plugins_enabled: Option<bool>,
    /// Tryb piaskownicy z bloku `sandbox`: "full" | "limits" | "off".
    pub sandbox_mode: Option<String>,
    /// Timeout piaskownicy w sekundach (0 = bez timeoutu ściennego).
    pub sandbox_timeout: Option<u64>,
    pub sandbox_clean_env: Option<bool>,
    pub aliases: Vec<(String, String)>,
    pub env: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

/// Ścieżka pliku konfiguracji dla danego HOME: `~/.zlom/config.rdza`.
pub fn config_path(home: &str) -> PathBuf {
    Path::new(home).join(".zlom").join("config.rdza")
}

/// Wczytuje `~/.zlom/config.rdza`. Nigdy nie panikuje i nigdy nie jest
/// błędem krytycznym: każdy problem ląduje w `warnings`, a problematyczny
/// wpis (albo cały plik) jest pomijany.
pub fn load(home: &str) -> Config {
    let path = config_path(home);
    let mut cfg = Config {
        path: path.clone(),
        ..Config::default()
    };

    // symlink_metadata: uszkodzony symlink też liczy się jako "plik jest",
    // a trusted_file (metadata za symlinkiem) go wtedy odrzuci.
    if std::fs::symlink_metadata(&path).is_err() {
        return cfg; // brak pliku: exists=false, bez ostrzeżeń
    }
    cfg.exists = true;

    let content = match crate::plugins::read_trusted_file(&path) {
        Some(content) => content,
        None => {
            cfg.warnings.push(format!(
                "zlom: UWAGA: pomijam konfigurację {}: właściciel inny niż Ty, \
                 zapis dla grupy/innych, niezaufany katalog albo plik za duży \
                 (chmod 600 {}; chmod 700 ~/.zlom)",
                path.display(),
                path.display()
            ));
            return cfg;
        }
    };

    let document = match parse(&content) {
        Ok(document) => document,
        Err(e) => {
            cfg.warnings.push(format!(
                "zlom: UWAGA: błąd składni w {}: {e} — ignoruję cały plik",
                path.display()
            ));
            return cfg;
        }
    };

    for block in &document.blocks {
        match block.name.as_str() {
            "shell" => load_shell_block(&mut cfg, block),
            "alias" => load_alias_block(&mut cfg, block),
            "env" => load_env_block(&mut cfg, block),
            "plugins" => load_plugins_block(&mut cfg, block),
            "sandbox" => load_sandbox_block(&mut cfg, block),
            other => cfg.warnings.push(format!(
                "config.rdza: nieznany blok '{other}' (linia {}) — pomijam; \
                 znane bloki: shell, alias, env, plugins, sandbox",
                block.line
            )),
        }
    }
    cfg
}

/// Ostrzeżenie o blokach zagnieżdżonych — żaden znany blok ich nie używa.
fn warn_children(cfg: &mut Config, block: &Block) {
    for child in &block.children {
        cfg.warnings.push(format!(
            "config.rdza: nieznany blok zagnieżdżony '{}' w bloku '{}' \
             (linia {}) — pomijam",
            child.name, block.name, child.line
        ));
    }
}

fn value_kind(value: &Value) -> &'static str {
    match value {
        Value::String(_) => "tekst",
        Value::Ident(_) => "identyfikator",
        Value::Number(_) => "liczba",
        Value::Bool(_) => "wartość logiczna",
        Value::List(_) => "lista",
    }
}

fn warn_wrong_type(
    cfg: &mut Config,
    block: &str,
    key: &str,
    line: usize,
    expected: &str,
    value: &Value,
) {
    cfg.warnings.push(format!(
        "config.rdza: klucz '{key}' w bloku '{block}' (linia {line}) powinien \
         być typu {expected}, a jest {} — pomijam",
        value_kind(value)
    ));
}

/// Tekst z wartości: string w cudzysłowie albo goły identyfikator
/// (`theme = color` działa tak samo jak `theme = "color"`).
fn as_text(value: &Value) -> Option<&str> {
    value.as_str()
}

fn load_shell_block(cfg: &mut Config, block: &Block) {
    warn_children(cfg, block);
    for assignment in &block.assignments {
        let key = assignment.key.as_str();
        let value = &assignment.value;
        match key {
            "theme" => match as_text(value) {
                Some(theme) => {
                    let theme = theme.trim().to_ascii_lowercase();
                    if matches!(theme.as_str(), "plain" | "color" | "minimal" | "atom") {
                        cfg.theme = Some(theme);
                    } else {
                        cfg.warnings.push(format!(
                            "config.rdza: nieznany motyw '{theme}' (linia {}) — \
                             pomijam; znane motywy: plain, color, minimal",
                            assignment.line
                        ));
                    }
                }
                None => warn_wrong_type(cfg, "shell", key, assignment.line, "tekst", value),
            },
            "prompt" => match as_text(value) {
                Some(prompt) if prompt.len() <= 512 => cfg.prompt = Some(prompt.to_string()),
                Some(_) => cfg.warnings.push(format!(
                    "config.rdza: prompt (linia {}) dłuższy niż 512 znaków — pomijam",
                    assignment.line
                )),
                None => warn_wrong_type(cfg, "shell", key, assignment.line, "tekst", value),
            },
            "history_size" => match value {
                Value::Number(number) => match number.parse::<usize>() {
                    Ok(size) if size > 0 && size <= 100_000 => cfg.history_size = Some(size),
                    _ => cfg.warnings.push(format!(
                        "config.rdza: history_size (linia {}) musi być dodatnią \
                         liczbą całkowitą, a jest '{number}' — pomijam",
                        assignment.line
                    )),
                },
                other => warn_wrong_type(
                    cfg,
                    "shell",
                    key,
                    assignment.line,
                    "liczba całkowita",
                    other,
                ),
            },
            "suggest" => match value.as_bool() {
                Some(suggest) => cfg.suggest = Some(suggest),
                None => warn_wrong_type(cfg, "shell", key, assignment.line, "true/false", value),
            },
            "highlight" => match value.as_bool() {
                Some(highlight) => cfg.highlight = Some(highlight),
                None => warn_wrong_type(cfg, "shell", key, assignment.line, "true/false", value),
            },
            other => cfg.warnings.push(format!(
                "config.rdza: nieznany klucz '{other}' w bloku 'shell' \
                 (linia {}) — pomijam; znane klucze: theme, prompt, \
                 history_size, suggest, highlight",
                assignment.line
            )),
        }
    }
}

fn load_plugins_block(cfg: &mut Config, block: &Block) {
    warn_children(cfg, block);
    for assignment in &block.assignments {
        match assignment.key.as_str() {
            "enabled" => match assignment.value.as_bool() {
                Some(enabled) => cfg.plugins_enabled = Some(enabled),
                None => warn_wrong_type(
                    cfg,
                    "plugins",
                    "enabled",
                    assignment.line,
                    "true/false",
                    &assignment.value,
                ),
            },
            other => cfg.warnings.push(format!(
                "config.rdza: nieznany klucz '{other}' w bloku 'plugins' \
                 (linia {}) — pomijam; znany klucz: enabled",
                assignment.line
            )),
        }
    }
}

fn load_sandbox_block(cfg: &mut Config, block: &Block) {
    warn_children(cfg, block);
    for assignment in &block.assignments {
        match assignment.key.as_str() {
            "mode" => match as_text(&assignment.value) {
                Some(mode) => {
                    let mode = mode.trim().to_ascii_lowercase();
                    if matches!(mode.as_str(), "full" | "limits" | "off") {
                        cfg.sandbox_mode = Some(mode);
                    } else {
                        cfg.warnings.push(format!(
                            "config.rdza: nieznany tryb sandbox '{mode}' (linia {}) — \
                             pomijam; znane tryby: full, limits, off",
                            assignment.line
                        ));
                    }
                }
                None => warn_wrong_type(
                    cfg,
                    "sandbox",
                    "mode",
                    assignment.line,
                    "tekst",
                    &assignment.value,
                ),
            },
            "timeout" => match &assignment.value {
                Value::Number(number) => match number.parse::<u64>() {
                    Ok(secs) if secs <= crate::sandbox::MAX_TIMEOUT_SECS => {
                        cfg.sandbox_timeout = Some(secs)
                    }
                    _ => cfg.warnings.push(format!(
                        "config.rdza: sandbox.timeout (linia {}) musi być liczbą \
                         0..={}, a jest '{number}' — pomijam",
                        assignment.line,
                        crate::sandbox::MAX_TIMEOUT_SECS
                    )),
                },
                other => warn_wrong_type(
                    cfg,
                    "sandbox",
                    "timeout",
                    assignment.line,
                    "liczba całkowita",
                    other,
                ),
            },
            "clean_env" => match assignment.value.as_bool() {
                Some(clean) => cfg.sandbox_clean_env = Some(clean),
                None => warn_wrong_type(
                    cfg,
                    "sandbox",
                    "clean_env",
                    assignment.line,
                    "true/false",
                    &assignment.value,
                ),
            },
            other => cfg.warnings.push(format!(
                "config.rdza: nieznany klucz '{other}' w bloku 'sandbox' \
                 (linia {}) — pomijam; znane klucze: mode, timeout, clean_env",
                assignment.line
            )),
        }
    }
}

/// Zmienne, których blok `env` nie może ustawić: wstrzykiwałyby kod
/// do procesów potomnych (LD_*/DYLD_*), wyłączały zabezpieczenia
/// (ZLOM_UNSAFE, ZLOM_NO_PLUGINS — od tego jest blok plugins),
/// przekierowywały audyt/HOME albo podmieniały kompilator.
/// Ustaw je w środowisku procesu, jeśli naprawdę musisz.
pub(crate) fn dangerous_env_name(name: &str) -> bool {
    name.starts_with("LD_")
        || name.starts_with("DYLD_")
        || name.starts_with("_RLD")
        || matches!(
            name,
            "ZLOM_UNSAFE"
                | "ZLOM_NO_PLUGINS"
                | "ZLOM_SANDBOX_MODE"
                | "ZLOM_SANDBOX_ACTIVE"
                | "ZLOM_AUDIT"
                | "ZLOM_NO_AUTOTRANSLATE"
                | "ZLOM_SWAPSRV_BIN"
                | "ZLOM_TOOLS_DIR"
                | "ZLOM_MUX_DIR"
                | "ZLOM_BACKUP_DIR"
                | "ZLOM_SESSION_DIR"
                | "ZLOM_PLUGIN_SIGN_KEY"
                | "HOME"
                | "PYTHONPATH"
                | "PYTHONHOME"
                | "PYTHONSTARTUP"
                | "NODE_OPTIONS"
                | "RUBYOPT"
                | "PERL5OPT"
                | "RUSTC"
                | "RUSTC_WRAPPER"
                | "RUSTFLAGS"
                | "CARGO_HOME"
                | "GIT_SSH_COMMAND"
                | "GIT_ASKPASS"
                | "SSH_ASKPASS"
        )
}

/// Surowsza polityka dla danych spoza zaufanego configu (manifest
/// pluginu, przywracana sesja): dodatkowo zmienne wybierające program
/// do uruchomienia albo katalog domowy. PATH osobno: w sesji wolno go
/// przywrócić tylko, gdy wszystkie wpisy są bezwzględne.
pub(crate) fn untrusted_env_name(name: &str) -> bool {
    dangerous_env_name(name)
        || matches!(
            name,
            "PATH"
                | "EDITOR"
                | "VISUAL"
                | "PAGER"
                | "SHELL"
                | "TMPDIR"
                | "TEMP"
                | "TMP"
                | "PREFIX"
                | "SWAPSRV_TOKEN"
                | "SWAPSRV_URL"
        )
}

/// Dopisuje parę albo nadpisuje istniejącą o tej samej nazwie
/// (powtórzony wpis w pliku: ostatni wygrywa, kolejność pierwszego).
fn upsert(list: &mut Vec<(String, String)>, name: &str, value: &str) {
    if let Some(existing) = list.iter_mut().find(|(n, _)| n == name) {
        existing.1 = value.to_string();
    } else {
        list.push((name.to_string(), value.to_string()));
    }
}

fn load_alias_block(cfg: &mut Config, block: &Block) {
    warn_children(cfg, block);
    for assignment in &block.assignments {
        if assignment.key.is_empty()
            || assignment.key.contains('/')
            || assignment
                .key
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            cfg.warnings.push(format!(
                "config.rdza: '{}' (linia {}) nie jest poprawną nazwą aliasu — pomijam",
                assignment.key, assignment.line
            ));
            continue;
        }
        match as_text(&assignment.value) {
            Some(command) if command.len() <= 4096 && cfg.aliases.len() < 256 => {
                upsert(&mut cfg.aliases, &assignment.key, command)
            }
            Some(_) => cfg.warnings.push(format!(
                "config.rdza: alias '{}' (linia {}) za długi albo za dużo aliasów — pomijam",
                assignment.key, assignment.line
            )),
            None => warn_wrong_type(
                cfg,
                "alias",
                &assignment.key,
                assignment.line,
                "tekst",
                &assignment.value,
            ),
        }
    }
}

/// Czy nazwa nadaje się na zmienną środowiskową: `[A-Za-z_][A-Za-z0-9_]*`.
/// Format pozwala też na `-` i `.` w identyfikatorach (dobre dla aliasów,
/// złe dla env), więc tu sprawdzamy osobno.
pub(crate) fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn load_env_block(cfg: &mut Config, block: &Block) {
    warn_children(cfg, block);
    for assignment in &block.assignments {
        if !valid_env_name(&assignment.key) {
            cfg.warnings.push(format!(
                "config.rdza: '{}' (linia {}) nie jest poprawną nazwą zmiennej \
                 środowiskowej — pomijam",
                assignment.key, assignment.line
            ));
            continue;
        }
        if dangerous_env_name(&assignment.key) {
            cfg.warnings.push(format!(
                "config.rdza: env '{}' (linia {}) jest zablokowane ze względów \
                 bezpieczeństwa — pomijam (ustaw w środowisku procesu, jeśli musisz)",
                assignment.key, assignment.line
            ));
            continue;
        }
        match as_text(&assignment.value) {
            Some(value)
                if assignment.key == "PATH" && crate::guard::path_has_unsafe_entry(value) =>
            {
                cfg.warnings.push(format!(
                    "config.rdza: env PATH (linia {}) zawiera pusty/względny wpis — pomijam",
                    assignment.line
                ));
            }
            Some(value) if value.len() <= 4096 && cfg.env.len() < 256 => {
                upsert(&mut cfg.env, &assignment.key, value)
            }
            Some(_) => cfg.warnings.push(format!(
                "config.rdza: env '{}' (linia {}) za długie albo za dużo wpisów — pomijam",
                assignment.key, assignment.line
            )),
            None => warn_wrong_type(
                cfg,
                "env",
                &assignment.key,
                assignment.line,
                "tekst",
                &assignment.value,
            ),
        }
    }
}

/// Ustawia zmienną powłoki tylko, gdy nie ma jej w środowisku procesu —
/// środowisko wygrywa z plikiem konfiguracji.
fn set_if_env_absent(shell: &mut crate::shell::Shell, name: &str, value: &str, export: bool) {
    if std::env::var_os(name).is_none() {
        shell.set_var(name, value, export);
    }
}

/// Stosuje konfigurację do powłoki. Zmienne wewnętrzne ZLOM-a
/// (`ZLOM_THEME`, `PS1`, `ZLOM_HISTSIZE`, `ZLOM_NO_*`) ustawiamy bez
/// eksportu, wpisy z bloku `env` z eksportem. Aliasy nadpisują aliasy
/// o tej samej nazwie. Blok `env` idzie na końcu, więc jego wpis
/// wygrywa z ustawieniem z bloku `shell` (ale nie ze środowiskiem).
pub fn apply(shell: &mut crate::shell::Shell, cfg: &Config) {
    if let Some(theme) = &cfg.theme {
        set_if_env_absent(shell, "ZLOM_THEME", theme, false);
    }
    if let Some(prompt) = &cfg.prompt {
        // prompt.rs na razie nie czyta PS1 — patrz nagłówek modułu.
        set_if_env_absent(shell, "PS1", prompt, false);
    }
    if let Some(history_size) = cfg.history_size {
        set_if_env_absent(shell, "ZLOM_HISTSIZE", &history_size.to_string(), false);
    }
    if cfg.suggest == Some(false) {
        set_if_env_absent(shell, "ZLOM_NO_SUGGEST", "1", false);
    }
    if cfg.highlight == Some(false) {
        set_if_env_absent(shell, "ZLOM_NO_COLOR", "1", false);
    }
    if cfg.plugins_enabled == Some(false) {
        set_if_env_absent(shell, "ZLOM_NO_PLUGINS", "1", false);
    }
    if let Some(mode) = &cfg.sandbox_mode {
        set_if_env_absent(shell, "ZLOM_SANDBOX_MODE", mode, false);
    }
    for (name, command) in &cfg.aliases {
        shell.aliases.insert(name.clone(), command.clone());
    }
    for (name, value) in &cfg.env {
        set_if_env_absent(shell, name, value, true);
    }
}

/// Przykładowy `config.rdza` (z komentarzami) — do zapisania jako
/// `~/.zlom/config.rdza` i dostosowania. Wpisany dosłownie nie zmienia
/// zachowania powłoki: aktywne są tylko wartości domyślne, reszta jest
/// zakomentowana.
pub fn example() -> String {
    "\
# Konfiguracja ZLOM — zapisz jako ~/.zlom/config.rdza (chmod 600).
# Format z RDZA: bloki shell / alias / env / plugins,
# komentarze od #. Zmienne ze środowiska procesu mają
# pierwszeństwo przed tym plikiem (np. ZLOM_THEME=color zlom).

shell {
    # Motyw promptu: plain | color | minimal | atom (zmienna ZLOM_THEME).
    theme = \"plain\"
    # Własny prompt (zmienna PS1).
    # prompt = \"zlom> \"
    # Limit trwałej historii ~/.zlom_history (ZLOM_HISTSIZE).
    history_size = 1000
    # Podpowiedzi z historii przy pisaniu (false = ZLOM_NO_SUGGEST=1).
    suggest = true
    # Podświetlanie składni w edytorze (false = ZLOM_NO_COLOR=1).
    highlight = true
}

alias {
    # ll = \"ls -la\"
    # gs = \"git status\"
}

env {
    # Zmienne ustawiane i eksportowane przy starcie,
    # o ile nie ma ich już w środowisku.
    # EDITOR = \"vim\"
    # PAGER = \"less\"
}

plugins {
    # Wtyczki ~/.zlom/plugins/*.zlom (false = ZLOM_NO_PLUGINS=1).
    enabled = true
}

sandbox {
    # Domyślny tryb piaskownicy skryptów: full | limits | off.
    # Bez tego bloku: `zlom skrypt` działa bez piaskownicy (off),
    # a `zlom --sandbox skrypt` używa limits. CLI --sandbox=TRYB
    # i ZLOM_SANDBOX_MODE mają pierwszeństwo przed tym plikiem.
    # mode = \"limits\"
    # timeout = 30
    # clean_env = false
}
"
    .to_string()
}

fn describe_bool(value: Option<bool>, default_label: &str) -> String {
    match value {
        Some(true) => "włączone".to_string(),
        Some(false) => "wyłączone".to_string(),
        None => format!("domyślnie {default_label}"),
    }
}

/// Tekst skutecznej konfiguracji, np. dla builtina `config`.
/// Pokazuje wartości z pliku (albo domyślne, gdy plik ich nie ustawia);
/// środowisko procesu może je jeszcze nadpisać przy [`apply`].
pub fn describe(cfg: &Config) -> String {
    let mut out = String::new();
    out.push_str("Konfiguracja ZLOM\n");
    out.push_str(&format!(
        "Plik: {} ({})\n",
        cfg.path.display(),
        if cfg.exists {
            "istnieje"
        } else {
            "nie istnieje — obowiązują ustawienia domyślne"
        }
    ));
    out.push_str(&format!(
        "Motyw (shell.theme / ZLOM_THEME): {}\n",
        cfg.theme.as_deref().unwrap_or("domyślny (plain)")
    ));
    out.push_str(&format!(
        "Prompt (shell.prompt / PS1): {}\n",
        cfg.prompt.as_deref().unwrap_or("nie ustawiony")
    ));
    out.push_str(&format!(
        "Historia (shell.history_size / ZLOM_HISTSIZE): {}\n",
        cfg.history_size
            .map(|size| size.to_string())
            .unwrap_or_else(|| "domyślnie 1000".to_string())
    ));
    out.push_str(&format!(
        "Podpowiedzi (shell.suggest): {}\n",
        describe_bool(cfg.suggest, "włączone")
    ));
    out.push_str(&format!(
        "Podświetlanie (shell.highlight): {}\n",
        describe_bool(cfg.highlight, "włączone")
    ));
    out.push_str(&format!(
        "Wtyczki (plugins.enabled): {}\n",
        describe_bool(cfg.plugins_enabled, "włączone")
    ));
    out.push_str(&format!(
        "Piaskownica (sandbox.mode): {}\n",
        cfg.sandbox_mode
            .as_deref()
            .unwrap_or("nie ustawiony (skrypt: off, --sandbox: limits)")
    ));
    if let Some(timeout) = cfg.sandbox_timeout {
        out.push_str(&format!(
            "Piaskownica timeout (sandbox.timeout): {timeout} s\n"
        ));
    }
    if let Some(clean) = cfg.sandbox_clean_env {
        out.push_str(&format!(
            "Piaskownica clean_env (sandbox.clean_env): {}\n",
            if clean { "włączone" } else { "wyłączone" }
        ));
    }

    if cfg.aliases.is_empty() {
        out.push_str("Aliasy: brak\n");
    } else {
        out.push_str(&format!("Aliasy ({}):\n", cfg.aliases.len()));
        for (name, command) in &cfg.aliases {
            out.push_str(&format!("  {name} = {command}\n"));
        }
    }
    if cfg.env.is_empty() {
        out.push_str("Zmienne środowiskowe: brak\n");
    } else {
        out.push_str(&format!("Zmienne środowiskowe ({}):\n", cfg.env.len()));
        for (name, value) in &cfg.env {
            out.push_str(&format!("  {name}={value}\n"));
        }
    }
    if cfg.warnings.is_empty() {
        out.push_str("Ostrzeżenia: brak\n");
    } else {
        out.push_str(&format!("Ostrzeżenia ({}):\n", cfg.warnings.len()));
        for warning in &cfg.warnings {
            out.push_str(&format!("  - {warning}\n"));
        }
    }
    out.push_str("Uwaga: zmienne ze środowiska procesu mają pierwszeństwo przed plikiem.\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::Shell;

    /// Tymczasowy HOME z katalogiem .zlom (jak w testach plugins.rs).
    fn temp_home(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zlom-config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".zlom")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for d in [&dir, &dir.join(".zlom")] {
                std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
        dir
    }

    /// Zapisuje config.rdza z uprawnieniami 0600, żeby był zaufany.
    fn write_config(home: &Path, content: &str) -> PathBuf {
        let path = config_path(home.to_str().unwrap());
        std::fs::write(&path, content).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        path
    }

    #[test]
    fn path_is_dot_zlom_config_rdza() {
        assert_eq!(
            config_path("/home/armani"),
            PathBuf::from("/home/armani/.zlom/config.rdza")
        );
    }

    #[test]
    fn missing_file_is_defaults_without_warnings() {
        let home = temp_home("missing");
        let cfg = load(home.to_str().unwrap());
        assert!(!cfg.exists);
        assert!(cfg.warnings.is_empty(), "{:?}", cfg.warnings);
        assert_eq!(cfg.theme, None);
        assert!(cfg.aliases.is_empty() && cfg.env.is_empty());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn parses_all_blocks() {
        let home = temp_home("full");
        write_config(
            &home,
            "\
# komentarz
shell {
    theme = \"color\"
    prompt = \"zlom> \"
    history_size = 500
    suggest = false
    highlight = false
}
alias {
    ll = \"ls -la\"
    gs = \"git status\"
}
env {
    EDITOR = \"vim\"
    PAGER = less
}
plugins {
    enabled = false
}
",
        );
        let cfg = load(home.to_str().unwrap());
        assert!(cfg.exists);
        assert!(cfg.warnings.is_empty(), "{:?}", cfg.warnings);
        assert_eq!(cfg.theme.as_deref(), Some("color"));
        assert_eq!(cfg.prompt.as_deref(), Some("zlom> "));
        assert_eq!(cfg.history_size, Some(500));
        assert_eq!(cfg.suggest, Some(false));
        assert_eq!(cfg.highlight, Some(false));
        assert_eq!(cfg.plugins_enabled, Some(false));
        assert_eq!(
            cfg.aliases,
            vec![
                ("ll".to_string(), "ls -la".to_string()),
                ("gs".to_string(), "git status".to_string()),
            ]
        );
        assert_eq!(
            cfg.env,
            vec![
                ("EDITOR".to_string(), "vim".to_string()),
                ("PAGER".to_string(), "less".to_string()),
            ]
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn malformed_file_warns_and_is_ignored() {
        let home = temp_home("malformed");
        write_config(&home, "shell {\n    theme = \"color\"\n"); // brak }
        let cfg = load(home.to_str().unwrap());
        assert!(cfg.exists);
        assert_eq!(cfg.warnings.len(), 1, "{:?}", cfg.warnings);
        assert!(
            cfg.warnings[0].contains("błąd składni"),
            "{}",
            cfg.warnings[0]
        );
        assert_eq!(cfg.theme, None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn unknown_and_wrong_types_warn_but_rest_loads() {
        let home = temp_home("unknown");
        write_config(
            &home,
            "\
shell {
    theme = \"tęcza\"
    history_size = \"dużo\"
    suggest = \"tak\"
    kolory = true
    zagniezdzony {
        x = 1
    }
    highlight = false
}
env {
    ZLA-NAZWA = \"x\"
    DOBRA = 42
    TEZ_DOBRA = \"ok\"
}
nieznany {
    a = 1
}
plugins {
    enabled = \"nie\"
}
",
        );
        let cfg = load(home.to_str().unwrap());
        assert!(cfg.exists);
        // theme, history_size, suggest, kolory, zagniezdzony,
        // ZLA-NAZWA, DOBRA, nieznany, plugins.enabled
        assert_eq!(cfg.warnings.len(), 9, "{:?}", cfg.warnings);
        assert_eq!(cfg.theme, None);
        assert_eq!(cfg.history_size, None);
        assert_eq!(cfg.suggest, None);
        assert_eq!(cfg.plugins_enabled, None);
        // Poprawne wpisy mimo ostrzeżeń się wczytały.
        assert_eq!(cfg.highlight, Some(false));
        assert_eq!(cfg.env, vec![("TEZ_DOBRA".to_string(), "ok".to_string())]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn history_size_must_be_positive_integer() {
        let home = temp_home("histsize");
        for bad in ["0", "-5", "1.5"] {
            write_config(&home, &format!("shell {{\n    history_size = {bad}\n}}\n"));
            let cfg = load(home.to_str().unwrap());
            assert_eq!(cfg.history_size, None, "history_size = {bad}");
            assert_eq!(cfg.warnings.len(), 1, "{:?}", cfg.warnings);
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn untrusted_file_warns_and_is_ignored() {
        use std::os::unix::fs::PermissionsExt;
        let home = temp_home("untrusted");
        let path = write_config(&home, "shell {\n    theme = \"color\"\n}\n");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666)).unwrap();
        let cfg = load(home.to_str().unwrap());
        assert!(cfg.exists);
        assert_eq!(cfg.warnings.len(), 1, "{:?}", cfg.warnings);
        assert!(cfg.warnings[0].contains("chmod 600"), "{}", cfg.warnings[0]);
        assert_eq!(cfg.theme, None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn example_parses_without_warnings() {
        let home = temp_home("example");
        write_config(&home, &example());
        let cfg = load(home.to_str().unwrap());
        assert!(cfg.exists);
        assert!(cfg.warnings.is_empty(), "{:?}", cfg.warnings);
        assert_eq!(cfg.theme.as_deref(), Some("plain"));
        assert_eq!(cfg.history_size, Some(1000));
        assert_eq!(cfg.suggest, Some(true));
        assert_eq!(cfg.highlight, Some(true));
        assert_eq!(cfg.plugins_enabled, Some(true));
        assert!(cfg.aliases.is_empty() && cfg.env.is_empty());
        let _ = std::fs::remove_dir_all(&home);
    }

    /// apply + nadpisywanie przez środowisko w jednym teście: zmienne
    /// środowiskowe są globalne dla procesu testów, więc nie wolno ich
    /// ruszać równolegle w kilku testach.
    #[test]
    fn apply_sets_vars_and_environment_wins() {
        const TEST_ENV: &str = "ZLOM_CONFIG_TEST_ENV";
        let names = [
            "ZLOM_THEME",
            "PS1",
            "ZLOM_HISTSIZE",
            "ZLOM_NO_SUGGEST",
            "ZLOM_NO_COLOR",
            "ZLOM_NO_PLUGINS",
            TEST_ENV,
        ];
        for name in names {
            std::env::remove_var(name);
        }

        let cfg = Config {
            theme: Some("color".to_string()),
            prompt: Some("zlom> ".to_string()),
            history_size: Some(500),
            suggest: Some(false),
            highlight: Some(false),
            plugins_enabled: Some(false),
            aliases: vec![("ll".to_string(), "ls -la".to_string())],
            env: vec![(TEST_ENV.to_string(), "z-pliku".to_string())],
            ..Config::default()
        };

        let mut shell = Shell::new(false);
        apply(&mut shell, &cfg);
        assert_eq!(shell.get_var("ZLOM_THEME"), Some("color"));
        assert_eq!(shell.get_var("PS1"), Some("zlom> "));
        assert_eq!(shell.get_var("ZLOM_HISTSIZE"), Some("500"));
        assert_eq!(shell.get_var("ZLOM_NO_SUGGEST"), Some("1"));
        assert_eq!(shell.get_var("ZLOM_NO_COLOR"), Some("1"));
        assert_eq!(shell.get_var("ZLOM_NO_PLUGINS"), Some("1"));
        assert_eq!(shell.aliases.get("ll").map(|s| s.as_str()), Some("ls -la"));
        assert_eq!(shell.get_var(TEST_ENV), Some("z-pliku"));
        assert!(shell.exported.contains(TEST_ENV), "env ma być eksportowane");
        assert!(
            !shell.exported.contains("ZLOM_THEME"),
            "wewnętrzne bez eksportu"
        );

        // Środowisko wygrywa z plikiem.
        std::env::set_var("ZLOM_THEME", "minimal");
        std::env::set_var(TEST_ENV, "ze-srodowiska");
        let mut shell = Shell::new(false);
        apply(&mut shell, &cfg);
        assert_eq!(shell.get_var("ZLOM_THEME"), Some("minimal"));
        assert_eq!(shell.get_var(TEST_ENV), Some("ze-srodowiska"));
        // Reszta (bez odpowiednika w środowisku) nadal z pliku.
        assert_eq!(shell.get_var("ZLOM_HISTSIZE"), Some("500"));

        for name in names {
            std::env::remove_var(name);
        }
    }

    #[test]
    fn sandbox_block_and_dangerous_env() {
        let home = temp_home("sandbox");
        write_config(
            &home,
            "sandbox {\n    mode = \"full\"\n    timeout = 5\n    clean_env = true\n}\n\
             env {\n    LD_PRELOAD = \"/tmp/zlo.so\"\n    ZLOM_UNSAFE = \"1\"\n\
             PATH = \".:/usr/bin\"\n    EDITOR = \"vim\"\n}\n",
        );
        let cfg = load(home.to_str().unwrap());
        assert_eq!(cfg.sandbox_mode.as_deref(), Some("full"));
        assert_eq!(cfg.sandbox_timeout, Some(5));
        assert_eq!(cfg.sandbox_clean_env, Some(true));
        assert_eq!(cfg.env, vec![("EDITOR".to_string(), "vim".to_string())]);
        assert_eq!(cfg.warnings.len(), 3, "{:?}", cfg.warnings);
        // Zły tryb = ostrzeżenie i brak ustawienia (nie cichy fallback).
        write_config(&home, "sandbox {\n    mode = \"mocny\"\n}\n");
        let cfg = load(home.to_str().unwrap());
        assert_eq!(cfg.sandbox_mode, None);
        assert_eq!(cfg.warnings.len(), 1, "{:?}", cfg.warnings);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn describe_shows_effective_config_and_warnings() {
        let cfg = Config {
            path: PathBuf::from("/home/armani/.zlom/config.rdza"),
            exists: true,
            theme: Some("color".to_string()),
            suggest: Some(false),
            aliases: vec![("ll".to_string(), "ls -la".to_string())],
            env: vec![("EDITOR".to_string(), "vim".to_string())],
            warnings: vec!["config.rdza: coś nie tak".to_string()],
            ..Config::default()
        };
        let text = describe(&cfg);
        assert!(text.contains("/home/armani/.zlom/config.rdza"), "{text}");
        assert!(text.contains("color"), "{text}");
        assert!(text.contains("domyślnie 1000"), "{text}");
        assert!(text.contains("ll = ls -la"), "{text}");
        assert!(text.contains("EDITOR=vim"), "{text}");
        assert!(text.contains("coś nie tak"), "{text}");

        let missing = describe(&Config {
            path: PathBuf::from("/home/armani/.zlom/config.rdza"),
            ..Config::default()
        });
        assert!(missing.contains("nie istnieje"), "{missing}");
        assert!(missing.contains("domyślny (plain)"), "{missing}");
    }
}
