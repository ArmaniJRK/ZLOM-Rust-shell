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

/// Czy cel jest korzeniem, domem użytkownika albo globem korzenia
/// po ekspansji (`/*` rozwija się do listy wpisów z `/`).
fn is_catastrophic_target(target: &str, home: Option<&str>) -> bool {
    if target == "/" || target == "/*" || target == "~" || target == "~/" {
        return true;
    }
    if let Some(home) = home {
        let home = home.trim_end_matches('/');
        if !home.is_empty() && target.trim_end_matches('/') == home {
            return true;
        }
    }
    false
}

/// Flagi rm/chmod: rekurencja i wymuszenie w dowolnej formie
/// (-rf, -fr, -r -f, --recursive, --force).
fn has_flag(args: &[String], short: char, long: &str) -> bool {
    args.iter().any(|a| {
        a == long
            || (a.starts_with('-')
                && !a.starts_with("--")
                && a.len() > 1
                && a[1..].chars().any(|c| c == short))
    })
}

fn non_flag_args<'a>(args: &'a [String]) -> Vec<&'a str> {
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
    // Przekierowanie na surowe urządzenie dyskowe: > /dev/sda, /dev/nvme0n1.
    for target in redirect_targets {
        if is_block_device(target) {
            return Some(format!("przekierowanie na urządzenie dyskowe {target}"));
        }
    }
    let name = basename(words.first().map(|s| s.as_str()).unwrap_or(""));
    let args = if words.len() > 1 { &words[1..] } else { &[] };

    if name.starts_with("mkfs") {
        return Some(format!("{name}: formatowanie systemu plików"));
    }

    match name {
        "rm" => {
            let recursive = has_flag(args, 'r', "--recursive") || has_flag(args, 'R', "--recursive");
            let force = has_flag(args, 'f', "--force");
            if recursive && force {
                let targets = non_flag_args(args);
                for target in &targets {
                    if is_catastrophic_target(target, home) {
                        return Some(format!("rm -rf {target}: kasowanie całego drzewa"));
                    }
                    // rm -rf . w katalogu domowym albo korzeniu.
                    if (*target == "." || *target == "./")
                        && (cwd == Some("/") || (home.is_some() && cwd == home))
                    {
                        return Some("rm -rf . w katalogu domowym/korzeniu".to_string());
                    }
                }
                // `rm -rf /*` po ekspansji globu: wiele celów będących
                // bezpośrednimi dziećmi korzenia (/bin, /etc, /usr...).
                let root_children = targets
                    .iter()
                    .filter(|t| {
                        t.starts_with('/')
                            && t.len() > 1
                            && !t[1..].contains('/')
                    })
                    .count();
                if root_children >= 4 && root_children == targets.len() {
                    return Some("rm -rf /*: kasowanie zawartości korzenia".to_string());
                }
            }
        }
        "dd" => {
            for arg in args {
                if let Some(out) = arg.strip_prefix("of=") {
                    if out.starts_with("/dev/")
                        && !matches!(out, "/dev/null" | "/dev/stdout" | "/dev/stderr")
                    {
                        return Some(format!("dd of={out}: zapis na surowe urządzenie"));
                    }
                }
            }
        }
        "chmod" => {
            let recursive = has_flag(args, 'R', "--recursive");
            let targets = non_flag_args(args);
            let mode777 = targets
                .first()
                .map(|m| matches!(*m, "777" | "0777" | "a+rwx" | "ugo+rwx"))
                .unwrap_or(false);
            if recursive && mode777 {
                for target in targets.iter().skip(1) {
                    if is_catastrophic_target(target, home) {
                        return Some(format!("chmod -R 777 {target}"));
                    }
                }
            }
        }
        _ => {}
    }
    None
}

/// /dev/sdX, /dev/nvmeXnY, /dev/hdX, /dev/vdX, /dev/mmcblkN — dyski,
/// nie /dev/null, /dev/stdout, /dev/fd/N, /dev/tty.
pub fn is_block_device(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/dev/") else {
        return false;
    };
    if rest.contains('/') {
        return false;
    }
    for prefix in ["sd", "hd", "vd", "xvd", "nvme", "mmcblk", "loop"] {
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

/// Bomba forkowa w tekście segmentu: `:(){ :|:& };:` i warianty
/// z inną nazwą funkcji. Sprawdzamy przed parsowaniem, bo definicja
/// funkcji sama w sobie jest legalna — niebezpieczne jest wywołanie.
pub fn is_fork_bomb(text: &str) -> bool {
    // Usuń cytowane fragmenty: echo ':(){ :|:& };:' to nie bomba.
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
    // Klasyk: :(){:|:&};:
    if compact.contains(":(){:|:&};:") || compact.contains(":(){:|:&}:") {
        return true;
    }
    // Ogólny kształt: nazwa(){nazwa|nazwa&};nazwa
    if let Some(open) = compact.find("(){") {
        let name = &compact[..open];
        let name = name
            .rsplit(|c| matches!(c, ';' | '&' | '|' | '(' | '{'))
            .next()
            .unwrap_or(name);
        if !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
        {
            let body = format!("{name}|{name}&");
            if compact[open..].contains(&body) {
                return true;
            }
        }
    }
    false
}

/// PATH z pustym wpisem albo `.` = bieżący katalog w ścieżce
/// wyszukiwania komend (klasyczne ryzyko: cudzy ./ls w katalogu).
pub fn path_has_unsafe_entry(path: &str) -> bool {
    path.split(':').any(|entry| entry.is_empty() || entry == ".")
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
        assert!(dangerous_pattern(&words(&["rm", "-rf", "."]), &[], home, Some("/tmp/x")).is_none());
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
        assert!(dangerous_pattern(&words(&["dd", "if=/dev/zero", "of=plik"]), &[], home, None).is_none());
        assert!(dangerous_pattern(&words(&["dd", "of=/dev/null"]), &[], home, None).is_none());
        assert!(dangerous_pattern(&words(&["chmod", "-R", "777", "/"]), &[], home, None).is_some());
        assert!(dangerous_pattern(&words(&["chmod", "-R", "755", "/etc"]), &[], home, None).is_none());
        assert!(dangerous_pattern(&words(&["chmod", "777", "plik"]), &[], home, None).is_none());
        // Przekierowanie na dysk.
        assert!(dangerous_pattern(&words(&["echo", "x"]), &words(&["/dev/nvme0n1"]), home, None).is_some());
        assert!(dangerous_pattern(&words(&["echo", "x"]), &words(&["/dev/null"]), home, None).is_none());
        assert!(dangerous_pattern(&words(&["echo", "x"]), &words(&["/dev/stdout"]), home, None).is_none());
        assert!(dangerous_pattern(&words(&["echo", "x"]), &words(&["wynik.txt"]), home, None).is_none());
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
        assert_eq!(guard_decision(false, true, false, false), GuardDecision::Allow);
        assert_eq!(guard_decision(true, true, true, false), GuardDecision::Allow);
        assert_eq!(guard_decision(true, true, false, true), GuardDecision::Confirm);
        assert_eq!(guard_decision(true, false, false, false), GuardDecision::Warn);
        assert_eq!(guard_decision(true, false, false, true), GuardDecision::Refuse);
        assert!(answer_is_yes("y"));
        assert!(answer_is_yes(" Tak "));
        assert!(!answer_is_yes("n"));
        assert!(!answer_is_yes(""));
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
