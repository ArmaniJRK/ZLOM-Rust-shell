//! Warstwa bezpieczeństwa ZLOM-a: strażnik katastrofalnych komend,
//! sprawdzanie PATH i zaufania do ~/.zlomrc.
//!
//! Uczciwy limit: to pas bezpieczeństwa, nie piaskownica. Strażnik
//! patrzy tylko na prostą komendę po ekspansji (nazwa + argumenty +
//! przekierowania); nie widzi wnętrza skryptów, funkcji wywoływanych
//! przez inne programy ani tego, co zrobi uruchomiony program.
//! Powłoka nie potrafi odizolować programów, które uruchamia.
//!
//! Zachowanie:
//! - interaktywnie (terminal): pytanie tak/nie przed wykonaniem;
//! - nieinteraktywnie: ostrzeżenie na stderr i wykonanie dalej,
//!   chyba że ZLOM_STRICT=1 — wtedy odmowa;
//! - ZLOM_UNSAFE=1 albo flaga --unsafe wyłącza strażnika całkowicie.

/// Decyzja strażnika dla wykrytego wzorca.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GuardDecision {
    Allow,
    /// Ostrzeż na stderr, wykonaj.
    Warn,
    /// Zapytaj użytkownika na terminalu.
    Confirm,
    /// Odmów wykonania.
    Refuse,
}

/// Czysta logika decyzji (testowalna bez terminala).
pub fn guard_decision(
    dangerous: bool,
    interactive_tty: bool,
    unsafe_mode: bool,
    strict_mode: bool,
) -> GuardDecision {
    if !dangerous || unsafe_mode {
        GuardDecision::Allow
    } else if interactive_tty {
        GuardDecision::Confirm
    } else if strict_mode {
        GuardDecision::Refuse
    } else {
        GuardDecision::Warn
    }
}

/// Czy odpowiedź użytkownika oznacza zgodę.
pub fn answer_is_yes(answer: &str) -> bool {
    matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes" | "t" | "tak"
    )
}

fn basename(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Leksykalna normalizacja ścieżki bez dotykania dysku: `//`, `/./`,
/// `/home/../` -> `/`. Symlinków nie rozwiązujemy (strażnik nie może
/// zależeć od stanu FS ani wyścigów; to pas bezpieczeństwa, nie ACL).
fn normalize_path(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().map(|p| *p != "..").unwrap_or(false) {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

const SYSTEM_TREES: &[&str] = &[
    "/", "/home", "/etc", "/usr", "/var", "/bin", "/sbin", "/lib", "/lib64", "/boot", "/root",
    "/sys", "/proc", "/dev", "/opt", "/srv",
];

/// Czy cel jest korzeniem, drzewem systemowym, domem użytkownika
/// albo globem takiego drzewa (`/*`, `/etc/*`, `~/../*`).
fn is_catastrophic_target(target: &str, home: Option<&str>, cwd: Option<&str>) -> bool {
    if let Some(prefix) = target.strip_suffix("/*") {
        let prefix = if prefix.is_empty() { "/" } else { prefix };
        if is_catastrophic_target(prefix, home, cwd) {
            return true;
        }
    }
    if target == "~" || target == "~/" {
        return true;
    }
    if let Some(rest) = target.strip_prefix("~/") {
        if let Some(home) = home {
            return is_catastrophic_target(&format!("{home}/{rest}"), Some(home), cwd);
        }
    }
    let resolved = if target.starts_with('/') {
        normalize_path(target)
    } else if let Some(cwd) = cwd {
        normalize_path(&format!("{cwd}/{target}"))
    } else {
        normalize_path(target)
    };
    if SYSTEM_TREES.contains(&resolved.as_str()) {
        return true;
    }
    if let Some(home) = home {
        let home = normalize_path(home);
        if resolved == home {
            return true;
        }
        if let Some(parent) = home
            .rsplit_once('/')
            .map(|(p, _)| if p.is_empty() { "/" } else { p })
        {
            if resolved == parent && parent != "/" {
                return true;
            }
        }
    }
    false
}

/// Flagi rm/chmod (-rf, -fr, -r -f, --recursive, --force); stop na `--`.
fn has_flag(args: &[String], short: char, long: &str) -> bool {
    for a in args {
        if a == "--" {
            break;
        }
        if a == long || a.starts_with(&format!("{long}=")) {
            return true;
        }
        if a.starts_with('-')
            && !a.starts_with("--")
            && a.len() > 1
            && a[1..].chars().any(|c| c == short)
        {
            return true;
        }
    }
    false
}

fn non_flag_args(args: &[String]) -> Vec<&str> {
    let mut out = Vec::new();
    let mut after_dashdash = false;
    for arg in args {
        if after_dashdash {
            out.push(arg.as_str());
        } else if arg == "--" {
            after_dashdash = true;
        } else if !arg.starts_with('-') || arg == "-" {
            out.push(arg.as_str());
        }
    }
    out
}

/// Zdejmuje znane wrappery, żeby `sudo rm -rf /`, `env X=1 rm ...`,
/// `exec rm ...`, `command rm ...`, `nice -n 5 rm ...` nie omijały
/// strażnika. Nieznana flaga wrappera z wartością może sprawić, że
/// komendy nie rozpoznamy (udokumentowany limit, nie fałszywy alarm).
fn unwrap_wrappers(words: &[String]) -> &[String] {
    let mut rest = words;
    loop {
        let Some(first) = rest.first() else {
            return rest;
        };
        let name = basename(first);
        let args = &rest[1..];
        let skip = match name {
            "command" | "builtin" | "exec" | "time" | "nohup" => {
                let mut i = 0;
                while i < args.len() {
                    match args[i].as_str() {
                        "-v" | "-V" if name == "command" => return rest,
                        "-a" if name == "exec" => i += 2,
                        "-p" | "--" => i += 1,
                        _ => break,
                    }
                }
                i
            }
            "sudo" | "doas" => {
                let mut i = 0;
                while i < args.len() {
                    let a = &args[i];
                    if a == "--" {
                        i += 1;
                        break;
                    } else if matches!(
                        a.as_str(),
                        "-u" | "-g" | "-h" | "-p" | "-C" | "-T" | "-t" | "-U"
                    ) || a.starts_with("--user")
                        || a.starts_with("--group")
                    {
                        i += if a.contains('=') { 1 } else { 2 };
                    } else if a.starts_with('-') && a.len() > 1 {
                        i += 1;
                    } else {
                        break;
                    }
                }
                i
            }
            "env" => {
                let mut i = 0;
                while i < args.len() {
                    let a = &args[i];
                    if a == "--" {
                        i += 1;
                        break;
                    } else if matches!(
                        a.as_str(),
                        "-u" | "--unset" | "-C" | "--chdir" | "-S" | "--split-string"
                    ) {
                        i += 2;
                    } else if (a.starts_with('-') && a.len() > 1)
                        || (a.contains('=')
                            && a.split('=').next().is_some_and(|n| {
                                !n.is_empty()
                                    && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                            }))
                    {
                        i += 1;
                    } else {
                        break;
                    }
                }
                i
            }
            "nice" => {
                let mut i = 0;
                while i < args.len() {
                    if args[i] == "-n" || args[i] == "--adjustment" {
                        i += 2;
                    } else if args[i].starts_with('-') && args[i].len() > 1 {
                        i += 1;
                    } else {
                        break;
                    }
                }
                i
            }
            "stdbuf" | "ionice" => {
                let mut i = 0;
                while i < args.len() && args[i].starts_with('-') && args[i].len() > 1 {
                    i += 1;
                }
                i
            }
            "xargs" => {
                let mut i = 0;
                while i < args.len() {
                    let a = &args[i];
                    if matches!(
                        a.as_str(),
                        "-I" | "-i"
                            | "-L"
                            | "-n"
                            | "-P"
                            | "-s"
                            | "-E"
                            | "-d"
                            | "-a"
                            | "--replace"
                            | "--max-lines"
                            | "--max-args"
                            | "--max-procs"
                            | "--max-chars"
                            | "--eof"
                            | "--delimiter"
                            | "--arg-file"
                    ) {
                        i += 2;
                    } else if a.starts_with('-') && a.len() > 1 {
                        i += 1;
                    } else {
                        break;
                    }
                }
                i
            }
            _ => return rest,
        };
        if skip >= args.len() {
            return rest;
        }
        rest = &args[skip..];
    }
}

/// Wykrywa katastrofalny wzorzec w prostej komendzie po ekspansji.
/// `words[0]` to nazwa komendy, `redirect_targets` to cele
/// przekierowań wyjścia (>, >>). Zwraca opis zagrożenia.
/// Mała lista, minimalne fałszywe alarmy: `rm -rf ./build` przechodzi.
pub fn dangerous_pattern(
    words: &[String],
    redirect_targets: &[String],
    home: Option<&str>,
    cwd: Option<&str>,
) -> Option<String> {
    for target in redirect_targets {
        if is_block_device(target) {
            return Some(format!("przekierowanie na urządzenie dyskowe {target}"));
        }
    }
    let words = unwrap_wrappers(words);
    let name = basename(words.first().map(|s| s.as_str()).unwrap_or(""));
    let args = if words.len() > 1 { &words[1..] } else { &[] };

    if name.starts_with("mkfs") || matches!(name, "wipefs" | "blkdiscard") {
        return Some(format!("{name}: formatowanie/kasowanie systemu plików"));
    }

    match name {
        "rm" => {
            let recursive =
                has_flag(args, 'r', "--recursive") || has_flag(args, 'R', "--recursive");
            if recursive {
                let targets = non_flag_args(args);
                for target in &targets {
                    if is_catastrophic_target(target, home, cwd) {
                        return Some(format!("rm -r {target}: kasowanie całego drzewa"));
                    }
                }
                let root_children = targets
                    .iter()
                    .filter(|t| {
                        let n = normalize_path(t);
                        n.starts_with('/') && n.len() > 1 && !n[1..].contains('/')
                    })
                    .count();
                if root_children >= 4 {
                    return Some("rm -rf /*: kasowanie zawartości korzenia".to_string());
                }
                if targets.is_empty() && has_flag(args, 'f', "--force") {
                    return Some("rm -rf bez celu (np. przez xargs): cele ze stdin".to_string());
                }
            }
        }
        "dd" => {
            for arg in args {
                if let Some(out) = arg.strip_prefix("of=") {
                    if is_block_device(out) {
                        return Some(format!("dd of={out}: zapis na surowe urządzenie"));
                    }
                }
            }
        }
        "chmod" | "chown" | "chgrp" => {
            if has_flag(args, 'R', "--recursive") {
                let targets = non_flag_args(args);
                for target in targets.iter().skip(1) {
                    if is_catastrophic_target(target, home, cwd) {
                        return Some(format!(
                            "{name} -R {target}: rekurencyjna zmiana całego drzewa"
                        ));
                    }
                }
            }
        }
        "cp" | "mv" | "tee" | "install" | "shred" => {
            let targets = non_flag_args(args);
            let check: Vec<&&str> = if matches!(name, "tee" | "shred") {
                targets.iter().collect()
            } else {
                targets.last().into_iter().collect()
            };
            for target in check {
                if is_block_device(target) {
                    return Some(format!("{name} {target}: zapis na surowe urządzenie"));
                }
            }
        }
        "find" => {
            let targets = non_flag_args(args);
            let destructive = args.iter().any(|a| a == "-delete")
                || args
                    .windows(2)
                    .any(|w| (w[0] == "-exec" || w[0] == "-execdir") && basename(&w[1]) == "rm");
            if destructive {
                for target in &targets {
                    if is_catastrophic_target(target, home, cwd) {
                        return Some(format!(
                            "find {target} -delete/-exec rm: kasowanie całego drzewa"
                        ));
                    }
                }
            }
        }
        "fdisk" | "sfdisk" | "cfdisk" | "parted" | "sgdisk" => {
            for target in non_flag_args(args) {
                if is_block_device(target) {
                    return Some(format!("{name} {target}: edycja tablicy partycji"));
                }
            }
        }
        _ => {}
    }
    None
}

/// Urządzenie blokowe pod /dev: sd/hd/vd/xvd/nvme/mmcblk/loop/dm/md/
/// nbd/ram/zram/sr oraz /dev/disk/*, /dev/mapper/*, /dev/block/*
/// (Android), /dev/root. Nie /dev/null, /dev/stdout, /dev/fd/N,
/// /dev/tty, /dev/pts/*, /dev/zero, /dev/full.
pub fn is_block_device(path: &str) -> bool {
    let normalized = normalize_path(path);
    let Some(rest) = normalized.strip_prefix("/dev/") else {
        return false;
    };
    if matches!(
        rest,
        "null"
            | "zero"
            | "full"
            | "random"
            | "urandom"
            | "tty"
            | "stdin"
            | "stdout"
            | "stderr"
            | "console"
            | "ptmx"
    ) || rest.starts_with("pts/")
        || rest.starts_with("fd/")
        || rest.starts_with("shm/")
    {
        return false;
    }
    if rest.starts_with("disk/")
        || rest.starts_with("mapper/")
        || rest.starts_with("block/")
        || rest == "root"
    {
        return true;
    }
    if rest.contains('/') {
        return false;
    }
    for prefix in [
        "sd", "hd", "vd", "xvd", "nvme", "mmcblk", "loop", "dm-", "md", "nbd", "ram", "zram", "sr",
        "fd",
    ] {
        if let Some(tail) = rest.strip_prefix(prefix) {
            if !tail.is_empty()
                && tail
                    .chars()
                    .next()
                    .map(|c| c.is_ascii_alphanumeric())
                    .unwrap_or(false)
            {
                return true;
            }
        }
    }
    false
}

/// Bomba forkowa w tekście segmentu: `:(){ :|:& };:` i warianty.
/// Sprawdzamy przed parsowaniem; sama definicja o kształcie bomby
/// też budzi strażnika (jak dotąd).
pub fn is_fork_bomb(text: &str) -> bool {
    let mut unquoted = String::new();
    let mut quote: Option<char> = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    let _ = chars.next();
                }
            }
            None => {
                if c == '\'' || c == '"' {
                    quote = Some(c);
                } else {
                    unquoted.push(c);
                }
            }
        }
    }
    let compact: String = unquoted.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.contains(":(){:|:&};:") || compact.contains(":(){:|:&}:") {
        return true;
    }
    if let Some(open) = compact.find("(){") {
        let name = &compact[..open];
        let name = name
            .rsplit([';', '&', '|', '(', '{'])
            .next()
            .unwrap_or(name);
        if !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
        {
            let body = &compact[open + 3..];
            let body = body.split('}').next().unwrap_or(body);
            let mut calls = 0usize;
            let mut search = body;
            while let Some(pos) = search.find(name) {
                let after = search[pos + name.len()..].chars().next();
                let before_ok = pos == 0
                    || matches!(
                        search[..pos].chars().last(),
                        Some('|' | '&' | ';' | '(' | '{')
                    );
                if before_ok && matches!(after, None | Some('|' | '&' | ';' | ')')) {
                    calls += 1;
                }
                search = &search[pos + name.len()..];
            }
            if calls >= 2 && body.contains('&') {
                return true;
            }
            if calls >= 1 && body.contains(&format!("{name}|{name}")) {
                return true;
            }
        }
    }
    (compact.contains("whiletrue;do") || compact.contains("while:;do")) && compact.contains("&done")
}

/// PATH z pustym wpisem albo `.` = bieżący katalog w ścieżce
/// wyszukiwania komend (klasyczne ryzyko: cudzy ./ls w katalogu).
pub fn path_has_unsafe_entry(path: &str) -> bool {
    // Pusty wpis, `.` i każdy wpis względny zależą od bieżącego katalogu.
    // Separator i bezwzględność zależą od platformy (os.rs):
    // unix `:` + `/...`, Windows `;` + `C:\...`.
    crate::os::split_path_list(path)
        .iter()
        .any(|entry| entry.is_empty() || !crate::os::path_entry_is_absolute(entry))
}

/// Czy ~/.zlomrc wolno wykonać: właściciel = bieżący uid i brak
/// zapisu dla grupy/innych. Czysta logika (testowalna).
pub fn rc_trusted(owner_uid: u32, mode: u32, current_uid: u32) -> bool {
    owner_uid == current_uid && mode & 0o022 == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn rm_catastrophic() {
        let home = Some("/home/armani");
        for cmd in [
            vec!["rm", "-rf", "/"],
            vec!["rm", "-fr", "/*"],
            vec!["rm", "-r", "-f", "~"],
            vec!["rm", "--recursive", "--force", "/home/armani"],
            vec!["rm", "-rf", "/home/armani/"],
        ] {
            assert!(
                dangerous_pattern(&words(&cmd), &[], home, Some("/tmp")).is_some(),
                "{cmd:?}"
            );
        }
        // Glob /* po ekspansji.
        let expanded = words(&["rm", "-rf", "/bin", "/etc", "/usr", "/var", "/home"]);
        assert!(dangerous_pattern(&expanded, &[], home, Some("/tmp")).is_some());
        // rm -rf . tylko w domu/korzeniu.
        assert!(dangerous_pattern(&words(&["rm", "-rf", "."]), &[], home, home).is_some());
        assert!(dangerous_pattern(&words(&["rm", "-rf", "."]), &[], home, Some("/")).is_some());
        assert!(
            dangerous_pattern(&words(&["rm", "-rf", "."]), &[], home, Some("/tmp/x")).is_none()
        );
    }

    #[test]
    fn rm_normal_passes() {
        let home = Some("/home/armani");
        for cmd in [
            vec!["rm", "-rf", "./build"],
            vec!["rm", "-rf", "target"],
            vec!["rm", "-rf", "/tmp/zlom-test"],
            vec!["rm", "-f", "/"],
            vec!["rm", "-r", "katalog"],
            vec!["rm", "plik.txt"],
            vec!["ls", "-la", "/"],
        ] {
            assert!(
                dangerous_pattern(&words(&cmd), &[], home, Some("/home/armani")).is_none(),
                "{cmd:?}"
            );
        }
    }

    #[test]
    fn mkfs_dd_chmod_redirect() {
        let home = Some("/home/armani");
        assert!(dangerous_pattern(&words(&["mkfs.ext4", "/dev/sda1"]), &[], home, None).is_some());
        assert!(dangerous_pattern(&words(&["/sbin/mkfs", "/dev/sda"]), &[], home, None).is_some());
        assert!(dangerous_pattern(
            &words(&["dd", "if=obraz.img", "of=/dev/sda", "bs=4M"]),
            &[],
            home,
            None
        )
        .is_some());
        assert!(
            dangerous_pattern(&words(&["dd", "if=/dev/zero", "of=plik"]), &[], home, None)
                .is_none()
        );
        assert!(dangerous_pattern(&words(&["dd", "of=/dev/null"]), &[], home, None).is_none());
        assert!(dangerous_pattern(&words(&["chmod", "-R", "777", "/"]), &[], home, None).is_some());
        assert!(
            dangerous_pattern(&words(&["chmod", "-R", "755", "/etc"]), &[], home, None).is_some()
        );
        assert!(dangerous_pattern(
            &words(&["chmod", "-R", "755", "./projekt"]),
            &[],
            home,
            None
        )
        .is_none());
        assert!(dangerous_pattern(&words(&["chmod", "777", "plik"]), &[], home, None).is_none());
        // Przekierowanie na dysk.
        assert!(dangerous_pattern(
            &words(&["echo", "x"]),
            &words(&["/dev/nvme0n1"]),
            home,
            None
        )
        .is_some());
        assert!(
            dangerous_pattern(&words(&["echo", "x"]), &words(&["/dev/null"]), home, None).is_none()
        );
        assert!(
            dangerous_pattern(&words(&["echo", "x"]), &words(&["/dev/stdout"]), home, None)
                .is_none()
        );
        assert!(
            dangerous_pattern(&words(&["echo", "x"]), &words(&["wynik.txt"]), home, None).is_none()
        );
    }

    #[test]
    fn fork_bomb_detection() {
        assert!(is_fork_bomb(":(){ :|:& };:"));
        assert!(is_fork_bomb(":() { : | : & } ; :"));
        assert!(is_fork_bomb("bomba(){ bomba|bomba& }; bomba"));
        assert!(!is_fork_bomb("f(){ echo hi; }; f"));
        assert!(!is_fork_bomb("echo ':(){ :|:& };:'"));
    }

    #[test]
    fn decision_matrix() {
        assert_eq!(
            guard_decision(false, true, false, false),
            GuardDecision::Allow
        );
        assert_eq!(
            guard_decision(true, true, true, false),
            GuardDecision::Allow
        );
        assert_eq!(
            guard_decision(true, true, false, true),
            GuardDecision::Confirm
        );
        assert_eq!(
            guard_decision(true, false, false, false),
            GuardDecision::Warn
        );
        assert_eq!(
            guard_decision(true, false, false, true),
            GuardDecision::Refuse
        );
        assert!(answer_is_yes("y"));
        assert!(answer_is_yes(" Tak "));
        assert!(!answer_is_yes("n"));
        assert!(!answer_is_yes(""));
    }

    #[test]
    fn guard_bypass_wrappers_and_normalization() {
        let home = Some("/home/armani");
        for cmd in [
            vec!["sudo", "rm", "-rf", "/"],
            vec!["sudo", "-u", "root", "rm", "-rf", "/etc"],
            vec!["env", "X=1", "rm", "-rf", "/"],
            vec!["exec", "rm", "-rf", "/"],
            vec!["command", "rm", "-rf", "/home"],
            vec!["time", "rm", "-rf", "//"],
            vec!["nice", "-n", "5", "rm", "-rf", "/./"],
            vec!["rm", "-r", "/home/armani"],
            vec!["rm", "-rf", "/home/../"],
            vec!["rm", "-rf", ".."],
            vec!["rm", "-rf", "/etc/*"],
            vec!["dd", "of=/dev/disk/by-id/ata-x"],
            vec!["dd", "of=/dev/mapper/vg-root"],
            vec!["cp", "obraz.img", "/dev/sda"],
            vec!["tee", "/dev/nvme0n1"],
            vec!["find", "/", "-delete"],
            vec!["chown", "-R", "user", "/usr"],
            vec!["xargs", "rm", "-rf"],
        ] {
            assert!(
                dangerous_pattern(&words(&cmd), &[], home, Some("/home/armani/projekt")).is_some(),
                "{cmd:?}"
            );
        }
        assert!(
            dangerous_pattern(&words(&["rm", "-rf", ".."]), &[], home, Some("/tmp/x/y")).is_none()
        );
        for cmd in [
            vec!["sudo", "ls", "/"],
            vec!["env", "X=1", "echo", "hi"],
            vec!["rm", "-rf", "./build"],
            vec!["cp", "a", "b"],
            vec!["find", ".", "-delete"],
        ] {
            assert!(
                dangerous_pattern(&words(&cmd), &[], home, Some("/tmp")).is_none(),
                "{cmd:?}"
            );
        }
        assert!(is_block_device("/dev/disk/by-path/x"));
        assert!(is_block_device("/dev/block/mmcblk0"));
        assert!(!is_block_device("/dev/pts/0"));
        assert!(!is_block_device("/dev/zero"));
        assert!(is_fork_bomb("f(){ f&f; }; f"));
        assert!(is_fork_bomb("while true; do sleep 1 & done"));
        assert!(!is_fork_bomb("f(){ echo hi; }; f"));
        assert!(path_has_unsafe_entry("bin:/usr/bin"));
    }

    #[test]
    fn path_and_rc_checks() {
        assert!(path_has_unsafe_entry("/usr/bin::/bin"));
        assert!(path_has_unsafe_entry(".:/usr/bin"));
        assert!(path_has_unsafe_entry("/usr/bin:"));
        assert!(!path_has_unsafe_entry("/usr/bin:/bin"));
        assert!(rc_trusted(1000, 0o644, 1000));
        assert!(rc_trusted(1000, 0o600, 1000));
        assert!(!rc_trusted(0, 0o644, 1000));
        assert!(!rc_trusted(1000, 0o664, 1000));
        assert!(!rc_trusted(1000, 0o646, 1000));
    }
}
