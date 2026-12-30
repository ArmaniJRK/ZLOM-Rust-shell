//! Inteligentne podpowiedzi terminala: rozpoznawanie literówek
//! (odległość edycyjna Damerau–Levenshteina), flagi i subkomendy
//! znanych narzędzi, argumenty z historii i pakiety RDZA.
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
        "cargo" | "cola" => &[
            "add", "apk", "bench", "build", "check", "chimera", "clean", "clippy", "doc", "fetch",
            "fmt", "init", "install", "login", "logout", "maltego", "metadata", "new", "package",
            "publish", "remove", "run", "search", "test", "tree", "update",
        ],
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
        "zlom" => &["backup", "doctor", "mux", "session", "sysmon", "watch"],
        "backup" => &["create", "delete", "list", "restore", "show", "verify"],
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
        "watch" => &[
            "--debounce",
            "--exec",
            "--help",
            "--interval",
            "--max-events",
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

/// Kandydaci dopełnienia słowa `word` w kontekście komendy `command`
/// i opcjonalnej subkomendy: flagi, subkomendy, pakiety, historia.
pub fn argument_candidates(
    command: &str,
    sub: Option<&str>,
    word: &str,
    is_first_argument: bool,
    packages: &[String],
    history: &[String],
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if word.starts_with('-') && word.len() > 1 {
        let mut table: Vec<&str> = flags(command).to_vec();
        if let Some(sub) = sub {
            table.extend(subcommand_flags(command, sub));
        }
        for flag in table {
            if flag.starts_with(word) {
                out.push(flag.to_string());
            }
        }
    } else if is_first_argument && !subcommands(command).is_empty() {
        for sub in subcommands(command) {
            if sub.starts_with(word) {
                out.push(sub.to_string());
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
pub fn smart_ghost(line: &str, commands: &[String]) -> Option<String> {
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
        let candidates: Vec<&str> = commands.iter().map(|c| c.as_str()).collect();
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
    let candidates = argument_candidates(command, sub, last, words.len() == 2, &[], &[]);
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
}
