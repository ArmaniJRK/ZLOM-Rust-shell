//! Inteligentne podpowiedzi terminala: rozpoznawanie literówek
//! (odległość edycyjna Damerau–Levenshteina), flagi i subkomendy
//! znanych narzędzi (ręczne tabele + generowane ze stron man/*.1,
//! patrz [`ManCompletions`]), argumenty z historii i pakiety RDZA.
//! Czysta logika, testowana jednostkowo; edytor (editor.rs) wpina
//! to w dopełnianie Tab i ducha podpowiedzi, exec.rs w komunikat
//! „nie znaleziono komendy”.

/// Odległość Damerau–Levenshteina (wstawianie, usuwanie, zamiana,
/// transpozycja sąsiednich znaków — typowa literówka).
#[allow(clippy::needless_range_loop)] // macierz odleglosci edycyjnej
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (n, m) = (a.len(), b.len());
    if n == 0 {
        return m;
    }
    if m == 0 {
        return n;
    }
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for i in 0..=n {
        d[i][0] = i;
    }
    for j in 0..=m {
        d[0][j] = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            let mut best = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[n][m]
}

/// Najbliższy kandydat dla literówki albo None. Próg rośnie z długością:
/// do 4 znaków 1, dłuższe 2; kandydat identyczny nie jest podpowiedzią.
pub fn did_you_mean<'a>(name: &str, candidates: &[&'a str]) -> Option<&'a str> {
    if name.is_empty() || name.contains('/') {
        return None;
    }
    let threshold = if name.chars().count() <= 4 { 1 } else { 2 };
    let mut best: Option<(usize, &str)> = None;
    for candidate in candidates {
        if *candidate == name {
            return None;
        }
        let distance = edit_distance(name, candidate);
        if distance <= threshold && best.map(|(d, _)| distance < d).unwrap_or(true) {
            best = Some((distance, candidate));
        }
    }
    best.map(|(_, candidate)| candidate)
}

/// Subkomendy znanych narzędzi (pierwszy argument).
pub fn subcommands(command: &str) -> &'static [&'static str] {
    match command {
        "git" => &[
            "add", "branch", "checkout", "clone", "commit", "diff", "fetch", "init", "log",
            "merge", "pull", "push", "rebase", "remote", "reset", "restore", "stash", "status",
            "switch", "tag",
        ],
        "cargo" => &[
            "add", "bench", "build", "check", "clean", "clippy", "doc", "fetch", "fmt", "init",
            "install", "login", "logout", "metadata", "new", "package", "publish", "remove", "run",
            "search", "test", "tree", "update",
        ],
        "cola" => &[
            "add", "android", "apk", "bench", "build", "check", "chimera", "clean", "clippy",
            "doc", "doctor", "fetch", "flash", "fmt", "init", "install", "login", "logout",
            "maltego", "metadata", "new", "package", "publish", "remove", "run", "search",
            "serial", "test", "tree", "update", "usb", "watch",
        ],
        "android" => &[
            "devices", "install", "logcat", "pull", "push", "reboot", "shell", "switch", "tools",
            "usb",
        ],
        "flash" => &[
            "boot",
            "devices",
            "heimdall",
            "info",
            "init_boot",
            "recovery",
            "system",
            "vendor_boot",
        ],
        "serial" => &["list", "open", "plink", "putty"],
        "adb" => &[
            "devices", "install", "logcat", "pull", "push", "reboot", "shell",
        ],
        "fastboot" => &["devices", "flash", "getvar", "reboot"],
        "heimdall" => &["detect", "flash", "print-pit"],
        "usb_modeswitch" => &["--help"],
        "rdza" => &[
            "apply",
            "audit",
            "autopsy",
            "autoremove",
            "backend",
            "build",
            "bundle",
            "check",
            "clean",
            "depends",
            "doctor",
            "download",
            "graph",
            "hold",
            "info",
            "install",
            "key",
            "list",
            "lock",
            "meth",
            "outdated",
            "pack",
            "pin",
            "policy",
            "purge",
            "rdepends",
            "remove",
            "repo",
            "run",
            "search",
            "show",
            "size",
            "snapshot",
            "sync",
            "translate",
            "tui",
            "unhold",
            "update",
            "upgrade",
            "verify",
            "why",
        ],
        "swapsrv" => &["get", "info", "list", "put", "serve"],
        "mouldc" => &["build", "check", "emit", "fmt", "run", "suggest"],
        "zlom" => &["backup", "cron", "doctor", "mux", "notify", "queue", "session", "sysmon", "watch"],
        "backup" => &["create", "delete", "list", "restore", "show", "verify"],
        "cron" => &[
            "add", "daemon", "disable", "enable", "list", "path", "remove", "run", "run-due",
            "show", "status",
        ],
        "queue" => &[
            "add", "cancel", "clear", "list", "path", "remove", "retry", "run", "show", "status",
            "worker",
        ],
        "notify" => &["log", "off", "on", "run", "send", "status", "test"],
        "session" => &["delete", "list", "mux", "restore", "save", "show"],
        "mux" => &[
            "attach",
            "clients",
            "clipboard",
            "detach",
            "kill",
            "layout",
            "list",
            "new",
            "new-window",
            "save-layout",
            "share",
            "unshare",
            "windows",
        ],
        "plugin" => &[
            "disable", "enable", "fetch", "info", "install", "list", "publish", "run", "search",
            "sign", "verify",
        ],
        "tor" => &["off", "on", "status"],
        "config" => &["edit", "init", "path"],
        "translate" => &["plan", "routes"],
        "man" => &[
            "--list",
            "cola",
            "mould2rust",
            "mouldc",
            "py2rust",
            "rdza",
            "rust2py",
            "swapsrv",
            "translate",
            "zlom",
        ],
        "docker" => &[
            "build", "exec", "images", "logs", "ps", "pull", "push", "run", "stop",
        ],
        "kubectl" => &["apply", "delete", "describe", "exec", "get", "logs"],
        "systemctl" => &["disable", "enable", "restart", "start", "status", "stop"],
        "apt" | "apt-get" | "pkg" => &[
            "autoremove",
            "install",
            "purge",
            "remove",
            "search",
            "show",
            "update",
            "upgrade",
        ],
        _ => &[],
    }
}

/// Flagi znanych komend (builtiny i narzędzia). Dla nieznanej komendy
/// zwracamy tylko --help/--version, gdy słowo zaczyna się od --.
pub fn flags(command: &str) -> &'static [&'static str] {
    match command {
        "doctor" => &["--fix", "--help", "--json"],
        "android" | "flash" | "serial" => &["--confirm", "--dry-run", "--help", "--serial", "-s"],
        "watch" => &[
            "--debounce",
            "--exec",
            "--help",
            "--interval",
            "--max-events",
            "--notify-on-error",
            "--polling",
            "--recursive",
            "--timeout",
            "-r",
        ],
        "session" => &["--help", "--mux"],
        "sysmon" => &[
            "--count",
            "--cpu-max",
            "--disk-max",
            "--help",
            "--interval",
            "--json",
            "--mem-max",
            "--top",
        ],
        "ls" => &[
            "-a", "-d", "-h", "-l", "-r", "-R", "-S", "-t", "--all", "--color", "--help",
        ],
        "cp" | "mv" => &["-f", "-i", "-n", "-r", "-u", "-v", "--help"],
        "rm" => &["-f", "-i", "-r", "-v", "--help"],
        "mkdir" => &["-p", "-v", "--help"],
        "grep" => &[
            "-c",
            "-E",
            "-F",
            "-i",
            "-l",
            "-n",
            "-r",
            "-v",
            "-w",
            "--color",
            "--help",
            "--include",
        ],
        "cat" => &["-A", "-b", "-E", "-n", "-s", "-T", "--help"],
        "echo" => &["-e", "-E", "-n"],
        "cd" => &["-L", "-P"],
        "pwd" => &["-L", "-P"],
        "jobs" => &["-l", "-p"],
        "kill" => &["-l", "-s", "-9", "-TERM", "-KILL", "-INT", "-STOP", "-CONT"],
        "read" => &["-a", "-d", "-p", "-r", "-s", "-t"],
        "declare" | "typeset" | "local" | "readonly" => {
            &["-a", "-A", "-f", "-i", "-n", "-p", "-r", "-x"]
        }
        "export" => &["-f", "-n", "-p"],
        "unset" => &["-f", "-n", "-v"],
        "history" => &["-c"],
        "printf" => &["-v"],
        "set" => &["-e", "-u", "-x", "-o", "+e", "+u", "+x", "--"],
        "test" | "[" => &[
            "-d", "-e", "-f", "-L", "-n", "-r", "-s", "-w", "-x", "-z", "-eq", "-ne", "-lt", "-le",
            "-gt", "-ge",
        ],
        "git" => &["-C", "-c", "--help", "--version"],
        "cargo" | "cola" => &[
            "--all-targets",
            "--features",
            "--help",
            "--locked",
            "--offline",
            "--path",
            "--release",
            "--target",
            "--version",
            "-p",
            "-q",
            "-v",
        ],
        "rdza" => &[
            "--allow-downgrade",
            "--dir",
            "--dry-run",
            "--force",
            "--help",
            "--json",
            "--keep-extension",
            "--no-recommends",
            "--prefix",
            "--reinstall",
            "--simulate",
            "--system",
            "--tor",
            "--version",
            "-s",
            "-y",
        ],
        "swapsrv" => &[
            "--abi",
            "--allow-upload",
            "--arch",
            "--bind",
            "--config",
            "--executable",
            "--force",
            "--help",
            "--keep-extension",
            "--kind",
            "--name",
            "--platform",
            "--root",
            "--rustc",
            "--signature",
            "--token",
            "--translate",
            "--version",
        ],
        "zlom" => &[
            "--clean-env",
            "--help",
            "--sandbox",
            "--timeout",
            "--unsafe",
            "--version",
            "-c",
        ],
        "translate" => &["--from", "--help", "--run", "--to", "--version", "-o"],
        "mouldc" => &[
            "--check",
            "--file",
            "--help",
            "--json",
            "--output",
            "--release",
            "--version",
            "-o",
        ],
        "tar" => &["-c", "-f", "-j", "-J", "-t", "-v", "-x", "-z"],
        "curl" => &[
            "-f", "-H", "-I", "-k", "-L", "-o", "-O", "-s", "-S", "-v", "-X", "--help",
        ],
        "ssh" => &["-i", "-l", "-p", "-v", "-X"],
        "find" => &[
            "-delete",
            "-exec",
            "-iname",
            "-maxdepth",
            "-name",
            "-print",
            "-type",
        ],
        _ => &["--help", "--version"],
    }
}

/// Flagi zależne od subkomendy (git commit --amend itd.); pusta lista,
/// gdy subkomenda nie ma własnych flag w tabeli.
pub fn subcommand_flags(command: &str, sub: &str) -> &'static [&'static str] {
    match (command, sub) {
        ("git", "commit") => &["-a", "-m", "--amend", "--no-edit", "--signoff"],
        ("git", "push") => &["-f", "-u", "--delete", "--force-with-lease", "--tags"],
        ("git", "pull") => &["--ff-only", "--no-rebase", "--rebase"],
        ("git", "checkout") | ("git", "switch") => &["-b", "-c", "-f"],
        ("git", "branch") => &["-a", "-d", "-D", "-m", "-v"],
        ("git", "log") => &["--graph", "--oneline", "--stat", "-n", "-p"],
        ("git", "status") => &["-b", "-s", "--porcelain", "--short"],
        ("git", "diff") => &["--cached", "--stat", "--staged"],
        ("git", "merge") => &["--abort", "--continue", "--no-ff", "--squash"],
        ("git", "clone") => &["--branch", "--depth", "--recurse-submodules"],
        ("rdza", "install") => &[
            "--allow-downgrade",
            "--keep-extension",
            "--meth",
            "--no-recommends",
            "--prefix",
            "--reinstall",
            "-s",
            "-y",
        ],
        ("rdza", "list") => &["--installed", "--upgradable"],
        ("rdza", "audit") => &["--json", "--licenses", "--network", "--run", "--strict"],
        ("rdza", "meth") | ("rdza", "autopsy") => &["--json"],
        ("cola", "build") => &["--apk", "--features", "--release", "--target", "-p"],
        ("cola", "apk") => &["build", "check", "install", "run"],
        ("cola", "flash") => &["--confirm", "--dry-run", "devices", "heimdall", "info"],
        ("cola", "android") => &["devices", "install", "logcat", "shell", "tools"],
        ("cola", "serial") => &["list", "open", "plink"],
        ("cola", "usb") => &["list", "switch"],
        ("swapsrv", "serve") => &["--allow-upload", "--bind", "--config", "--root", "--token"],
        ("swapsrv", "put") => &[
            "--abi",
            "--arch",
            "--executable",
            "--force",
            "--keep-extension",
            "--kind",
            "--name",
            "--platform",
            "--rustc",
            "--signature",
        ],
        ("swapsrv", "get") => &[
            "--executable",
            "--keep-extension",
            "--kind",
            "--platform",
            "--translate",
        ],
        ("swapsrv", "list") | ("swapsrv", "info") => &["--kind", "--platform"],
        ("plugin", "publish") | ("plugin", "fetch") => &[
            "--force",
            "--native-so",
            "--name",
            "--platform",
            "--version",
        ],
        ("plugin", "install") => &["--force", "--from-swapsrv", "--key", "--require-signature"],
        ("plugin", "sign") | ("plugin", "verify") => &["--key"],
        ("backup", "create") => &["--keep"],
        ("cron", "add") => &[
            "--cwd", "--disabled", "--every", "--name", "--no-notify", "--sandbox", "--schedule",
            "--script", "--timeout", "--unsafe",
        ],
        ("cron", "daemon") => &["--detach", "--interval", "--max-ticks", "--stop"],
        ("cron", "run-due") => &["--dry-run"],
        ("cron", "list") => &["--json"],
        ("queue", "add") => &[
            "--cwd", "--delay", "--name", "--no-notify", "--priority", "--retries",
            "--retry-delay", "--sandbox", "--script", "--timeout", "--unsafe",
        ],
        ("queue", "run") => &["--max", "--once"],
        ("queue", "worker") => &["--detach", "--interval", "--max-jobs", "--stop"],
        ("queue", "list") => &["--json"],
        ("queue", "clear") => &["--done", "--failed"],
        ("notify", "on") => &["--no-bell", "--no-desktop"],
        ("notify", "send") => &["--force"],
        ("backup", "restore") => &["--force"],
        ("plugin", "run") => &["--trust-native", "--trust-native-inprocess"],
        ("mouldc", "build") => &["--output", "--release", "-o"],
        ("mouldc", "emit") => &["--output", "-o"],
        ("mouldc", "fmt") => &["--check", "--output", "-o"],
        ("mouldc", "suggest") => &["--file", "--json"],
        _ => &[],
    }
}

/// Czy argument tej komendy/subkomendy to nazwa pakietu RDZA
/// (dopełniamy z zainstalowanych w ~/.rdza/status.rdza).
pub fn takes_package(command: &str, sub: Option<&str>) -> bool {
    command == "rdza"
        && matches!(
            sub,
            Some(
                "remove"
                    | "purge"
                    | "info"
                    | "show"
                    | "depends"
                    | "rdepends"
                    | "policy"
                    | "hold"
                    | "unhold"
                    | "pin"
                    | "why"
                    | "size"
                    | "verify"
                    | "run"
                    | "graph"
            )
        )
}

/// Nazwy zainstalowanych pakietów z tekstu status.rdza (bloki
/// `package { name = "..." }`); czysta funkcja na tekście.
pub fn package_names_from_status(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("name") {
            if let Some(value) = rest.trim_start().strip_prefix('=') {
                let value = value.trim().trim_matches('"');
                if !value.is_empty() {
                    names.push(value.to_string());
                }
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

/// Słowa z historii pasujące do prefiksu (argumenty, które już
/// wpisywałeś), od najnowszych, bez duplikatów.
pub fn history_words(history: &[String], prefix: &str) -> Vec<String> {
    if prefix.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for entry in history.iter().rev() {
        for word in entry.split_whitespace() {
            if word.len() > prefix.len()
                && word.starts_with(prefix)
                && !out.iter().any(|seen| seen == word)
            {
                out.push(word.to_string());
            }
        }
        if out.len() >= 20 {
            break;
        }
    }
    out
}

/// Słowa języka MOULD do podpowiedzi w kodzie .mould: słowa kluczowe,
/// typy, stdlib, capability i metody (jak `mouldc suggest`).
pub fn mould_words() -> &'static [&'static str] {
    &[
        "and",
        "break",
        "capabilities",
        "catch",
        "class",
        "continue",
        "else",
        "false",
        "finally",
        "fn",
        "for",
        "if",
        "in",
        "let",
        "manifest",
        "mould",
        "mut",
        "not",
        "or",
        "return",
        "self",
        "static",
        "throw",
        "true",
        "try",
        "var",
        "while",
        "bool",
        "dict",
        "float",
        "int",
        "list",
        "string",
        "void",
        "abs",
        "ceil",
        "env_get",
        "exec_cmd",
        "floor",
        "len",
        "max",
        "min",
        "net_fetch",
        "pow",
        "print",
        "range",
        "read_file",
        "round",
        "sqrt",
        "str",
        "write_file",
        "env",
        "exec",
        "fs_read",
        "fs_write",
        "network",
        "append",
        "contains",
        "ends_with",
        "filter",
        "first",
        "get",
        "has_key",
        "is_empty",
        "join",
        "keys",
        "last",
        "lower",
        "map",
        "pop",
        "push",
        "replace",
        "reverse",
        "sort",
        "split",
        "starts_with",
        "trim",
        "upper",
        "values",
    ]
}

/// Dopełnienie słowa kodu MOULD: prefiks z tabel, a gdy nic nie
/// pasuje, poprawka literówki did-you-mean.
pub fn mould_candidates(word: &str) -> Vec<String> {
    let mut out: Vec<String> = mould_words()
        .iter()
        .filter(|candidate| candidate.starts_with(word) && **candidate != word)
        .map(|candidate| candidate.to_string())
        .collect();
    if out.is_empty() && !word.is_empty() {
        if let Some(fix) = did_you_mean(word, mould_words()) {
            out.push(fix.to_string());
        }
    }
    out.sort();
    out.dedup();
    out
}

// ---------------------------------------------------------------------------
// Dopełnianie generowane ze stron man (man/*.1)
// ---------------------------------------------------------------------------
//
// Tabele powyżej są ręczne i zawsze działają (fallback). Na wierzch
// dokładamy to, co da się wyczytać ze stron roff man/*.1: nazwy
// komend (nazwa pliku), subkomendy i flagi ze SKŁADNI (SYNOPSIS)
// oraz flagi z OPCJI (OPTIONS). Heurystyka jest strojona pod strony
// ZLOM: pierwsze słowo po komendzie w składni to subkomenda
// (`zlom mux ...`, `rdza install|remove ...`), alternatywy po
// subkomendzie to jej podkomendy (`zlom mux new|attach|...`),
// słowa w nawiasach i placeholdery (plik, nazwa, [pakiety]) są
// pomijane. Strona, której nie da się sparsować, po prostu nic nie
// dokłada — ręczne tabele zostają.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Dopełnienia wyczytane ze stron man. Wszystkie listy posortowane
/// i bez duplikatów.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManCompletions {
    /// Nazwy komend (pliki `<komenda>.1`).
    pub commands: Vec<String>,
    /// Subkomendy per komenda.
    pub subcommands: HashMap<String, Vec<String>>,
    /// Flagi globalne per komenda (OPCJE + składnia bez subkomendy).
    pub flags: HashMap<String, Vec<String>>,
    /// Flagi per (komenda, subkomenda) ze składni.
    pub subcommand_flags: HashMap<(String, String), Vec<String>>,
    /// Podkomendy per (komenda, subkomenda): `zlom mux new|attach`.
    pub nested: HashMap<(String, String), Vec<String>>,
}

impl ManCompletions {
    fn merge(&mut self, other: ManCompletions) {
        fn extend_sorted(dst: &mut Vec<String>, src: Vec<String>) {
            dst.extend(src);
            dst.sort();
            dst.dedup();
        }
        extend_sorted(&mut self.commands, other.commands);
        for (key, values) in other.subcommands {
            extend_sorted(self.subcommands.entry(key).or_default(), values);
        }
        for (key, values) in other.flags {
            extend_sorted(self.flags.entry(key).or_default(), values);
        }
        for (key, values) in other.subcommand_flags {
            extend_sorted(self.subcommand_flags.entry(key).or_default(), values);
        }
        for (key, values) in other.nested {
            extend_sorted(self.nested.entry(key).or_default(), values);
        }
    }
}

/// Placeholdery składni, które nie są subkomendami.
const MAN_PLACEHOLDERS: &[&str] = &[
    "argument",
    "argumenty",
    "args",
    "cel",
    "command",
    "dir",
    "file",
    "katalog",
    "komenda",
    "name",
    "nazwa",
    "opcje",
    "options",
    "pattern",
    "plik",
    "program",
    "tekst",
    "text",
    "value",
    "wartość",
    "wzorzec",
];

fn valid_command_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
}

fn valid_subcommand(word: &str) -> bool {
    word.len() >= 2
        && word.len() <= 32
        && word.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && word
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
        && !MAN_PLACEHOLDERS.contains(&word)
}

/// Flagi z jednego tokenu składni/opcji: `[--release]`, `-o`,
/// `--sandbox[=full|limits]`, `--tor|--no-tor`, `-h,`. Połączone
/// krótkie flagi (`-rf`) rozwijamy na `-r`, `-f`.
fn flags_from_token(token: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in token.split(['|', ',']) {
        let part =
            part.trim_matches(|c| matches!(c, '[' | ']' | '(' | ')' | '<' | '>' | ';' | ':'));
        let part = part.split('=').next().unwrap_or("");
        let part = part.split('[').next().unwrap_or("");
        if part.len() < 2 || !part.starts_with('-') || part == "--" {
            continue;
        }
        let body = part.trim_start_matches('-');
        if body.is_empty()
            || !body
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            || !body
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric())
        {
            continue;
        }
        if !part.starts_with("--")
            && body.len() > 1
            && body.len() <= 4
            && body.chars().all(|c| c.is_ascii_lowercase())
        {
            // -rf -> -r, -f (ale -TERM i -9 zostają w całości).
            for c in body.chars() {
                out.push(format!("-{c}"));
            }
        } else {
            out.push(part.to_string());
        }
    }
    out
}

/// Słowa-alternatywy z tokenu `install|remove|update` (bez flag
/// i placeholderów); token w nawiasach kwadratowych to placeholder.
fn words_from_token(token: &str) -> Vec<String> {
    if token.starts_with('[') || token.starts_with('<') {
        return Vec::new();
    }
    token
        .split('|')
        .map(|part| {
            part.trim_matches(|c| matches!(c, '[' | ']' | '(' | ')' | '<' | '>' | ',' | ';' | ':'))
        })
        .filter(|part| valid_subcommand(part))
        .map(|part| part.to_string())
        .collect()
}

/// Czyści linię roff: zdejmuje makro (.B/.BI/.I...), sekwencje
/// \fB/\fI/\fR, zamienia \- na -. None dla linii samych makr.
fn clean_roff_line(line: &str) -> Option<String> {
    let line = line.trim_end();
    if line.starts_with(".\\\"") {
        return None; // komentarz roff
    }
    let rest = if let Some(rest) = line.strip_prefix('.') {
        // Makro: .B, .BI, .BR, .I, .IR, .RI niosą tekst; reszta
        // (.TP, .br, .PP, .RE...) to sama struktura.
        let (macro_name, text) = match rest.split_once(char::is_whitespace) {
            Some((name, text)) => (name, text),
            None => (rest, ""),
        };
        if matches!(macro_name, "B" | "BI" | "BR" | "I" | "IR" | "RI" | "RB") {
            text
        } else {
            return None;
        }
    } else {
        line
    };
    let mut out = String::new();
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('f') => {
                    // \fB, \fI, \fR, \f(XX: zmiana fontu, pomijamy.
                    if chars.peek() == Some(&'(') {
                        chars.next();
                        chars.next();
                        chars.next();
                    } else {
                        chars.next();
                    }
                }
                Some('-') => out.push('-'),
                Some('e') => out.push('\\'),
                Some('&') | Some('~') => out.push(' '),
                Some('(') => {
                    // \(em, \(aq i inne glify: pomijamy dwa znaki.
                    chars.next();
                    chars.next();
                    out.push(' ');
                }
                Some('"') => break, // komentarz do końca linii
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    let out = out.trim().to_string();
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

#[derive(PartialEq, Clone, Copy)]
enum ManSection {
    Name,
    Synopsis,
    Options,
    Other,
}

fn man_section(line: &str) -> Option<ManSection> {
    let heading = line
        .strip_prefix(".SH ")?
        .trim()
        .trim_matches('"')
        .to_uppercase();
    Some(match heading.as_str() {
        "NAME" | "NAZWA" => ManSection::Name,
        "SYNOPSIS" | "SKŁADNIA" | "SKLADNIA" => ManSection::Synopsis,
        "OPTIONS" | "OPCJE" => ManSection::Options,
        _ => ManSection::Other,
    })
}

/// Parsuje jedną stronę man. `name_hint` to nazwa z pliku
/// (`zlom.1` -> `zlom`); bez niej bierzemy nazwę z sekcji NAZWA.
/// Zwraca None, gdy nazwy komendy nie da się ustalić.
pub fn parse_man_page(name_hint: &str, text: &str) -> Option<ManCompletions> {
    let mut name = if valid_command_name(name_hint) {
        name_hint.to_string()
    } else {
        String::new()
    };
    let mut subcommands: Vec<String> = Vec::new();
    let mut flags: Vec<String> = Vec::new();
    let mut subcommand_flags: HashMap<(String, String), Vec<String>> = HashMap::new();
    let mut nested: HashMap<(String, String), Vec<String>> = HashMap::new();
    let mut section = ManSection::Other;

    for raw_line in text.lines() {
        if let Some(new_section) = man_section(raw_line) {
            section = new_section;
            continue;
        }
        let Some(line) = clean_roff_line(raw_line) else {
            continue;
        };
        match section {
            ManSection::Name => {
                if name.is_empty() {
                    if let Some(first) = line.split_whitespace().next() {
                        let first = first.trim_matches(|c| matches!(c, ',' | ';' | ':'));
                        if valid_command_name(first) {
                            name = first.to_string();
                        }
                    }
                }
            }
            ManSection::Options => {
                // Tylko nagłówki opcji (linia zaczyna się od flagi),
                // nie wzmianki o flagach w opisach.
                if line.starts_with('-') {
                    for token in line.split_whitespace() {
                        flags.extend(flags_from_token(token));
                    }
                }
            }
            ManSection::Synopsis => {
                let tokens: Vec<&str> = line.split_whitespace().collect();
                // Linia składni zaczyna się od nazwy komendy; linie
                // kontynuacji skanujemy tylko pod kątem flag.
                let starts_with_command = !name.is_empty()
                    && tokens.first().is_some_and(|first| {
                        first
                            .trim_matches(|c| matches!(c, '[' | ']' | ',' | ';'))
                            .split('|')
                            .any(|alt| alt == name)
                    });
                if !starts_with_command {
                    for token in &tokens {
                        flags.extend(flags_from_token(token));
                    }
                    continue;
                }
                let mut line_subs: Vec<String> = Vec::new();
                let mut line_flags: Vec<String> = Vec::new();
                let mut prev_was_flag = false;
                for (index, token) in tokens.iter().enumerate().skip(1) {
                    let token_flags = flags_from_token(token);
                    if !token_flags.is_empty() {
                        line_flags.extend(token_flags);
                        prev_was_flag = true;
                        continue;
                    }
                    // Słowo zaraz po fladze to jej argument, nie
                    // subkomenda (`--from język`, `-o plik`).
                    if prev_was_flag {
                        prev_was_flag = false;
                        continue;
                    }
                    let words = words_from_token(token);
                    if words.is_empty() {
                        continue;
                    }
                    if line_subs.is_empty() && index <= 2 {
                        // Pierwsze słowo/alternatywy po komendzie
                        // (ew. po jednej fladze): subkomendy.
                        line_subs = words;
                    } else if line_subs.len() == 1
                        && !nested.contains_key(&(name.clone(), line_subs[0].clone()))
                    {
                        // Alternatywy/słowo po jednej subkomendzie:
                        // jej podkomendy (`zlom mux new|attach`).
                        nested
                            .entry((name.clone(), line_subs[0].clone()))
                            .or_default()
                            .extend(words);
                    }
                    // Dalsze słowa to argumenty/placeholdery.
                }
                if line_subs.is_empty() {
                    flags.extend(line_flags);
                } else {
                    for sub in &line_subs {
                        if !subcommands.contains(sub) {
                            subcommands.push(sub.clone());
                        }
                        if !line_flags.is_empty() {
                            subcommand_flags
                                .entry((name.clone(), sub.clone()))
                                .or_default()
                                .extend(line_flags.iter().cloned());
                        }
                    }
                }
            }
            ManSection::Other => {}
        }
    }
    if name.is_empty() {
        return None;
    }
    let mut out = ManCompletions {
        commands: vec![name.clone()],
        ..ManCompletions::default()
    };
    subcommands.sort();
    subcommands.dedup();
    if !subcommands.is_empty() {
        out.subcommands.insert(name.clone(), subcommands);
    }
    flags.sort();
    flags.dedup();
    if !flags.is_empty() {
        out.flags.insert(name, flags);
    }
    for values in subcommand_flags.values_mut().chain(nested.values_mut()) {
        values.sort();
        values.dedup();
    }
    out.subcommand_flags = subcommand_flags;
    out.nested = nested;
    Some(out)
}

const MAX_MAN_FILES: usize = 1024;
const MAX_MAN_BYTES: u64 = 256 * 1024;

/// Wczytuje dopełnienia ze wszystkich `<komenda>.1` w katalogach
/// (w kolejności priorytetu: pierwsza strona o danej nazwie wygrywa,
/// jak w builtin `man`). Pliki .1.gz pomijamy (brak gzipa w powłoce),
/// za duże i nieczytelne też — ręczne tabele zostają fallbackiem.
pub fn load_man_completions(dirs: &[PathBuf]) -> ManCompletions {
    let mut out = ManCompletions::default();
    let mut seen: Vec<String> = Vec::new();
    let mut files = 0usize;
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .take(8192)
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| {
                path.extension().is_some_and(|ext| ext == "1")
                    && path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .is_some_and(valid_command_name)
            })
            .collect();
        paths.sort();
        for path in paths {
            if files >= MAX_MAN_FILES {
                return out;
            }
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("")
                .to_string();
            if seen.contains(&stem) {
                continue;
            }
            let Ok(metadata) = std::fs::metadata(&path) else {
                continue;
            };
            if !metadata.is_file() || metadata.len() > MAX_MAN_BYTES {
                continue;
            }
            let Ok(bytes) = crate::secure_io::read_capped(&path, MAX_MAN_BYTES) else {
                continue;
            };
            files += 1;
            seen.push(stem.clone());
            if let Some(page) = parse_man_page(&stem, &String::from_utf8_lossy(&bytes)) {
                out.merge(page);
            }
        }
    }
    out
}

/// Katalogi stron man w kolejności priorytetu (wspólne dla builtin
/// `man` i dopełniania): $ZLOM_MAN_DIR, ./man (repo), katalogi
/// względem binarki (man/, ../share/man/man1, ../../man,
/// ../../../man — układ repo i instalacji), ~/.local/share/man/man1,
/// $PREFIX/share/man/man1 (Termux).
pub fn man_dirs(
    zlom_man_dir: Option<&str>,
    home: Option<&str>,
    prefix: Option<&str>,
    exe: Option<&Path>,
) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut push = |dir: PathBuf| {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    };
    if let Some(dir) = zlom_man_dir.filter(|dir| !dir.is_empty()) {
        push(PathBuf::from(dir));
    }
    push(PathBuf::from("man"));
    if let Some(exe_dir) = exe.and_then(|exe| exe.parent()) {
        push(exe_dir.join("man"));
        push(exe_dir.join("../share/man/man1"));
        push(exe_dir.join("../../man"));
        push(exe_dir.join("../../../man"));
    }
    if let Some(home) = home.filter(|home| !home.is_empty()) {
        push(Path::new(home).join(".local/share/man/man1"));
    }
    if let Some(prefix) = prefix.filter(|prefix| !prefix.is_empty()) {
        push(Path::new(prefix).join("share/man/man1"));
    }
    dirs
}

/// Jak [`load_man_completions`], ale z cache'em procesu: edytor
/// buduje kontekst dopełniania przy każdym prompcie, a strony man
/// zmieniają się rzadko. Klucz to lista katalogów + odcisk listingów
/// (nazwy, rozmiary, mtime), więc edycja strony odświeża cache.
pub fn man_completions_cached(dirs: &[PathBuf]) -> ManCompletions {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    for dir in dirs {
        dir.hash(&mut hasher);
        if let Ok(entries) = std::fs::read_dir(dir) {
            let mut stamps: Vec<(String, u64, u128)> = entries
                .take(8192)
                .filter_map(|entry| entry.ok())
                .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "1"))
                .map(|entry| {
                    let metadata = entry.metadata().ok();
                    let modified = metadata
                        .as_ref()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos())
                        .unwrap_or(0);
                    (
                        entry.file_name().to_string_lossy().to_string(),
                        metadata.map(|m| m.len()).unwrap_or(0),
                        modified,
                    )
                })
                .collect();
            stamps.sort();
            stamps.hash(&mut hasher);
        }
    }
    let stamp = hasher.finish();
    static CACHE: std::sync::Mutex<Option<(Vec<PathBuf>, u64, ManCompletions)>> =
        std::sync::Mutex::new(None);
    if let Ok(cache) = CACHE.lock() {
        if let Some((cached_dirs, cached_stamp, completions)) = &*cache {
            if cached_dirs == dirs && *cached_stamp == stamp {
                return completions.clone();
            }
        }
    }
    let completions = load_man_completions(dirs);
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((dirs.to_vec(), stamp, completions.clone()));
    }
    completions
}

/// Kandydaci dopełnienia słowa `word` w kontekście komendy `command`
/// i opcjonalnej subkomendy: flagi, subkomendy, pakiety, historia.
/// Tylko ręczne tabele (fallback, gdy nie ma stron man).
#[allow(dead_code)] // API fallbacku; edytor używa wersji _with_man
pub fn argument_candidates(
    command: &str,
    sub: Option<&str>,
    word: &str,
    is_first_argument: bool,
    packages: &[String],
    history: &[String],
) -> Vec<String> {
    argument_candidates_with_man(
        command,
        sub,
        word,
        is_first_argument,
        packages,
        history,
        &ManCompletions::default(),
    )
}

/// Jak [`argument_candidates`], ale kandydaci z ręcznych tabel są
/// łączone (suma, dedup) z tymi wygenerowanymi ze stron man:
/// flagi/subkomendy/podkomendy z man/*.1 dokładają się do tabel,
/// a gdy man nic nie ma dla komendy, zachowanie jest jak dawniej.
pub fn argument_candidates_with_man(
    command: &str,
    sub: Option<&str>,
    word: &str,
    is_first_argument: bool,
    packages: &[String],
    history: &[String],
    man: &ManCompletions,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if word.starts_with('-') && word.len() > 1 {
        let mut table: Vec<String> = flags(command).iter().map(|f| f.to_string()).collect();
        if let Some(man_flags) = man.flags.get(command) {
            table.extend(man_flags.iter().cloned());
        }
        if let Some(sub) = sub {
            table.extend(subcommand_flags(command, sub).iter().map(|f| f.to_string()));
            if let Some(man_flags) = man
                .subcommand_flags
                .get(&(command.to_string(), sub.to_string()))
            {
                table.extend(man_flags.iter().cloned());
            }
        }
        for flag in table {
            if flag.starts_with(word) {
                out.push(flag);
            }
        }
    } else if is_first_argument
        && (!subcommands(command).is_empty() || man.subcommands.contains_key(command))
    {
        for sub in subcommands(command) {
            if sub.starts_with(word) {
                out.push(sub.to_string());
            }
        }
        if let Some(man_subs) = man.subcommands.get(command) {
            for sub in man_subs {
                if sub.starts_with(word) {
                    out.push(sub.clone());
                }
            }
        }
    } else if !is_first_argument && sub.is_some() && !word.starts_with('-') {
        // Podkomendy: z man (`zlom mux new|attach`) albo z ręcznej
        // tabeli, gdzie siedzą jako nieflagowe wpisy subcommand_flags
        // (`cola apk build|check|install|run`).
        if let Some(sub) = sub {
            if let Some(nested) = man.nested.get(&(command.to_string(), sub.to_string())) {
                for candidate in nested {
                    if candidate.starts_with(word) {
                        out.push(candidate.clone());
                    }
                }
            }
            for candidate in subcommand_flags(command, sub) {
                if !candidate.starts_with('-') && candidate.starts_with(word) {
                    out.push(candidate.to_string());
                }
            }
        }
        if out.is_empty() && command == "mouldc" && sub == Some("suggest") {
            out = mould_candidates(word);
        } else if out.is_empty() && takes_package(command, sub) {
            for package in packages {
                if package.starts_with(word) {
                    out.push(package.clone());
                }
            }
        }
    } else if command == "mouldc" && sub == Some("suggest") && !word.starts_with('-') {
        // Kod .mould: słowa kluczowe/stdlib/capability + literówki.
        out = mould_candidates(word);
    } else if takes_package(command, sub) {
        for package in packages {
            if package.starts_with(word) {
                out.push(package.clone());
            }
        }
    }
    if out.is_empty() {
        out = history_words(history, word);
    }
    out.sort();
    out.dedup();
    out
}

/// Duch inteligentny: gdy historia nie ma prefiksu całej linii,
/// dopełnij ostatnie słowo jedynym kandydatem z tabel (subkomenda,
/// flaga) albo popraw literówkę komendy. Zwraca brakującą końcówkę.
#[allow(dead_code)] // API fallbacku; edytor używa wersji _with_man
pub fn smart_ghost(line: &str, commands: &[String]) -> Option<String> {
    smart_ghost_with_man(line, commands, &ManCompletions::default())
}

/// Jak [`smart_ghost`], z kandydatami ze stron man na wierzchu
/// ręcznych tabel (też nazwy komend z man do literówek).
pub fn smart_ghost_with_man(
    line: &str,
    commands: &[String],
    man: &ManCompletions,
) -> Option<String> {
    let trimmed = line.trim_end();
    if trimmed.is_empty() || trimmed.len() != line.len() {
        return None;
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    let last = words.last()?;
    if words.len() == 1 {
        // Literówka komendy: duch pokazuje poprawkę jako zamianę,
        // ale przyjmowanie ducha dokleja tekst — więc tylko, gdy
        // poprawka zaczyna się od wpisanego prefiksu (dopełnienie).
        let mut all: Vec<String> = commands.to_vec();
        all.extend(man.commands.iter().cloned());
        all.sort();
        all.dedup();
        let candidates: Vec<&str> = all.iter().map(|c| c.as_str()).collect();
        if let Some(fix) = did_you_mean(last, &candidates) {
            if fix.starts_with(last) {
                return fix.strip_prefix(last).map(str::to_string);
            }
        }
        return None;
    }
    let command = words[0];
    let sub = if words.len() > 2 {
        Some(words[1])
    } else {
        None
    };
    let candidates =
        argument_candidates_with_man(command, sub, last, words.len() == 2, &[], &[], man);
    if candidates.len() == 1 && candidates[0].starts_with(last) {
        return Some(candidates[0][last.len()..].to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typo_distance_and_did_you_mean() {
        assert_eq!(edit_distance("git", "git"), 0);
        assert_eq!(edit_distance("gti", "git"), 1); // transpozycja
        assert_eq!(edit_distance("echo", "ehco"), 1);
        assert_eq!(edit_distance("status", "stats"), 1);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
        let commands = ["git", "echo", "cargo", "rdza", "cola", "ls", "cd"];
        assert_eq!(did_you_mean("gti", &commands), Some("git"));
        assert_eq!(did_you_mean("ehco", &commands), Some("echo"));
        assert_eq!(did_you_mean("cargoo", &commands), Some("cargo"));
        assert_eq!(did_you_mean("git", &commands), None);
        assert_eq!(did_you_mean("xyzqq", &commands), None);
        assert_eq!(did_you_mean("./gti", &commands), None);
    }

    #[test]
    fn flags_and_subcommands() {
        let out = argument_candidates("git", Some("commit"), "--am", false, &[], &[]);
        assert_eq!(out, vec!["--amend"]);
        let out = argument_candidates("git", None, "st", true, &[], &[]);
        assert_eq!(out, vec!["stash", "status"]);
        let out = argument_candidates("rdza", None, "inst", true, &[], &[]);
        assert_eq!(out, vec!["install"]);
        let out = argument_candidates("cola", Some("build"), "--rel", false, &[], &[]);
        assert_eq!(out, vec!["--release"]);
        let out = argument_candidates("ls", None, "-l", false, &[], &[]);
        assert!(out.contains(&"-l".to_string()));
        let out = argument_candidates("swapsrv", None, "pu", true, &[], &[]);
        assert_eq!(out, vec!["put"]);
    }

    #[test]
    fn packages_and_history_words() {
        let status = "package {\n name = \"zlom\"\n}\npackage {\n name = \"rdza\"\n}\n";
        assert_eq!(package_names_from_status(status), vec!["rdza", "zlom"]);
        let packages = vec!["rdza".to_string(), "zlom".to_string()];
        let out = argument_candidates("rdza", Some("remove"), "zl", false, &packages, &[]);
        assert_eq!(out, vec!["zlom"]);
        let history = vec![
            "cat raport.txt".to_string(),
            "cat raport-final.txt".to_string(),
        ];
        let out = history_words(&history, "raport");
        assert_eq!(out, vec!["raport-final.txt", "raport.txt"]);
    }

    #[test]
    fn mouldc_and_mould_code_suggestions() {
        let out = argument_candidates("mouldc", None, "su", true, &[], &[]);
        assert_eq!(out, vec!["suggest"]);
        let out = argument_candidates("mouldc", Some("fmt"), "--ch", false, &[], &[]);
        assert_eq!(out, vec!["--check"]);
        let out = argument_candidates("mouldc", Some("suggest"), "pr", false, &[], &[]);
        assert!(out.contains(&"print".to_string()));
        let out = argument_candidates("mouldc", Some("suggest"), "prnt", false, &[], &[]);
        assert_eq!(out, vec!["print"]); // literówka
        let out = argument_candidates("mouldc", Some("suggest"), "cap", false, &[], &[]);
        assert!(out.contains(&"capabilities".to_string()));
        let commands = vec!["mouldc".to_string()];
        assert_eq!(
            smart_ghost("mouldc sugges", &commands).as_deref(),
            Some("t")
        );
        assert_eq!(
            smart_ghost("mouldc fmt --chec", &commands).as_deref(),
            Some("k")
        );
    }

    #[test]
    fn smart_ghost_completes_subcommand_and_flag() {
        let commands = vec!["git".to_string(), "echo".to_string()];
        assert_eq!(smart_ghost("git statu", &commands).as_deref(), Some("s"));
        assert_eq!(
            smart_ghost("git commit --amen", &commands).as_deref(),
            Some("d")
        );
        assert_eq!(smart_ghost("git st", &commands), None); // stash/status
        assert_eq!(smart_ghost("git status ", &commands), None);
    }
    const ZLOM_MAN: &str = ".TH ZLOM 1 \"2026-12-30\" \"zlom 0.5.1\" \"ZLOM\"\n\
.SH NAZWA\n\
zlom \\- powłoka w stylu bash/sh\n\
.SH SKŁADNIA\n\
.B zlom\n\
.br\n\
.B zlom -c \\fIkomenda\\fR\n\
.br\n\
.B zlom mux new|attach|list|kill \\fInazwa\\fR\n\
.br\n\
.B zlom doctor|watch|session|sysmon\n\
.SH OPIS\n\
Opis z flagą \\-\\-nie-ma-jej w tekście.\n\
.SH OPCJE\n\
.TP\n\
.B \\-h, \\-\\-help\n\
krótka pomoc\n\
.TP\n\
.B \\-\\-sandbox[=full|limits|off]\n\
piaskownica\n\
.TP\n\
.B \\-\\-unsafe\n\
wyłącz strażnika\n";

    #[test]
    fn parse_man_page_zlom() {
        let page = parse_man_page("zlom", ZLOM_MAN).unwrap();
        assert_eq!(page.commands, vec!["zlom"]);
        let subs = &page.subcommands["zlom"];
        for expected in ["doctor", "mux", "session", "sysmon", "watch"] {
            assert!(subs.contains(&expected.to_string()), "subs={subs:?}");
        }
        assert_eq!(
            page.nested[&("zlom".to_string(), "mux".to_string())],
            vec!["attach", "kill", "list", "new"]
        );
        let flags = &page.flags["zlom"];
        for expected in ["-c", "-h", "--help", "--sandbox", "--unsafe"] {
            assert!(flags.contains(&expected.to_string()), "flags={flags:?}");
        }
        // Flaga wspomniana tylko w opisie nie trafia do dopełnień,
        // placeholder `komenda`/`nazwa` nie jest subkomendą.
        assert!(!flags.contains(&"--nie-ma-jej".to_string()));
        assert!(!subs.contains(&"komenda".to_string()));
        assert!(!subs.contains(&"nazwa".to_string()));
    }

    #[test]
    fn parse_man_page_subcommand_flags_and_alternatives() {
        let text = ".TH MOULDC 1\n.SH NAZWA\nmouldc \\- kompilator\n\
.SH SKŁADNIA\n\
.B mouldc build|run|check|emit \\fIplik.mould\\fR\n\
.br\n\
.B mouldc fmt \\fIplik.mould\\fR [--check]\n\
.br\n\
.B mouldc suggest [prefiks] [--file plik.mould]\n\
.SH OPCJE\n\
.TP\n\
.B \\-\\-tor|\\-\\-no\\-tor\n\
transport\n\
.TP\n\
.B \\-o PLIK\n\
wyjście\n";
        let page = parse_man_page("mouldc", text).unwrap();
        let subs = &page.subcommands["mouldc"];
        for expected in ["build", "check", "emit", "fmt", "run", "suggest"] {
            assert!(subs.contains(&expected.to_string()), "subs={subs:?}");
        }
        assert_eq!(
            page.subcommand_flags[&("mouldc".to_string(), "fmt".to_string())],
            vec!["--check"]
        );
        assert_eq!(
            page.subcommand_flags[&("mouldc".to_string(), "suggest".to_string())],
            vec!["--file"]
        );
        let flags = &page.flags["mouldc"];
        for expected in ["--no-tor", "--tor", "-o"] {
            assert!(flags.contains(&expected.to_string()), "flags={flags:?}");
        }
        assert!(!subs.contains(&"prefiks".to_string()));
        // Bez nazwy z pliku: sekcja NAZWA; śmieci: None.
        assert_eq!(parse_man_page("", text).unwrap().commands, vec!["mouldc"]);
        assert!(parse_man_page("", "zupełnie nie man").is_none());
        assert!(parse_man_page("zła nazwa!", text).is_some());
    }

    #[test]
    fn man_candidates_merge_with_builtin_tables() {
        let man = parse_man_page("zlom", ZLOM_MAN).unwrap();
        // Subkomenda tylko z man + tylko z tabeli, suma bez duplikatów.
        let out = argument_candidates_with_man("zlom", None, "m", true, &[], &[], &man);
        assert_eq!(out, vec!["mux"]);
        let out = argument_candidates_with_man("zlom", None, "b", true, &[], &[], &man);
        assert_eq!(out, vec!["backup"]); // tylko ręczna tabela
                                         // Flaga tylko z man.
        let out = argument_candidates_with_man("zlom", None, "--sand", false, &[], &[], &man);
        assert_eq!(out, vec!["--sandbox"]);
        // Podkomendy mux z man.
        let out = argument_candidates_with_man("zlom", Some("mux"), "att", false, &[], &[], &man);
        assert_eq!(out, vec!["attach"]);
        // Duch z man: jedyny kandydat.
        let commands = vec!["zlom".to_string()];
        assert_eq!(
            smart_ghost_with_man("zlom mux attac", &commands, &man).as_deref(),
            Some("h")
        );
        // Pusty man = stare zachowanie (fallback tabel).
        let empty = ManCompletions::default();
        assert_eq!(
            argument_candidates_with_man("git", None, "st", true, &[], &[], &empty),
            argument_candidates("git", None, "st", true, &[], &[])
        );
    }

    #[test]
    fn load_man_completions_from_dir_and_cache() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("zlom-man-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("zlom.1"), ZLOM_MAN).unwrap();
        std::fs::write(dir.join("nie-man.txt"), "zlom --zla").unwrap();
        std::fs::write(dir.join("pusta.1"), "nic").unwrap();
        let dirs = vec![dir.clone(), dir.join("brak")];
        let man = load_man_completions(&dirs);
        assert!(man.commands.contains(&"zlom".to_string()));
        assert!(man.commands.contains(&"pusta".to_string()));
        assert_eq!(man_completions_cached(&dirs), man);
        // Edycja strony odświeża cache (rozmiar/mtime w odciśku).
        std::fs::write(
            dir.join("zlom.1"),
            format!("{ZLOM_MAN}.TP\n.B \\-\\-nowa-flaga\nopis\n"),
        )
        .unwrap();
        let refreshed = man_completions_cached(&dirs);
        assert!(refreshed.flags["zlom"].contains(&"--nowa-flaga".to_string()));
        // Priorytet katalogów: ZLOM_MAN_DIR przed ./man.
        let dirs = man_dirs(
            Some("/tmp/wlasne-man"),
            Some("/home/u"),
            Some("/prefix"),
            Some(Path::new("/repo/Programs/zlom/target/debug/zlom")),
        );
        assert_eq!(dirs[0], PathBuf::from("/tmp/wlasne-man"));
        assert_eq!(dirs[1], PathBuf::from("man"));
        assert!(dirs.contains(&PathBuf::from("/home/u/.local/share/man/man1")));
        assert!(dirs.contains(&PathBuf::from("/prefix/share/man/man1")));
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn repo_man_pages_parse() {
        // Prawdziwe strony repo (man/*.1): parser ma z nich wyciągnąć
        // komendy, subkomendy i flagi używane przez dopełnianie.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../man");
        let man = load_man_completions(&[dir]);
        assert!(man.commands.len() >= 62, "commands={:?}", man.commands);
        for command in [
            "zlom",
            "rdza",
            "cola",
            "swapsrv",
            "translate",
            "mouldc",
            "py2rust",
        ] {
            assert!(
                man.commands.contains(&command.to_string()),
                "brak {command}"
            );
        }
        let cola_subs = &man.subcommands["cola"];
        for sub in ["apk", "build", "chimera", "doctor", "doc", "maltego"] {
            assert!(
                cola_subs.contains(&sub.to_string()),
                "cola subs={cola_subs:?}"
            );
        }
        assert_eq!(
            man.nested[&("cola".to_string(), "apk".to_string())],
            vec!["build", "check", "install", "run"]
        );
        assert!(man.nested[&("rdza".to_string(), "repo".to_string())].contains(&"list".to_string()));
        assert!(
            man.nested[&("swapsrv".to_string(), "replicate".to_string())]
                .contains(&"sync".to_string())
        );
        let translate_flags = &man.flags["translate"];
        for flag in ["--from", "--run", "--to", "-o"] {
            assert!(
                translate_flags.contains(&flag.to_string()),
                "translate flags={translate_flags:?}"
            );
        }
        assert!(man.flags["zlom"].contains(&"--sandbox".to_string()));
        assert!(man.flags["rdza"].contains(&"--no-tor".to_string()));
    }
}
