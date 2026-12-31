//! Motywy promptu i prawy prompt (RPROMPT).
//!
//! - `ZLOM_THEME=plain|color|minimal|atom` (domyślnie `plain` — dotychczasowy
//!   wygląd `zlom:~/katalog$ `; nieznana wartość = plain),
//! - prawy prompt: godzina `HH:MM` (czas lokalny) i gałąź gita,
//!   wyłączany przez `ZLOM_NO_RPROMPT=1`,
//! - gałąź czytamy z `.git/HEAD`, idąc w górę katalogów — bez
//!   uruchamiania `git` (szybko i działa też bez gita w PATH).
//!   Obsługujemy też `.git` jako plik (`gitdir: ...`, worktree/submoduł).
//!   Odłączony HEAD (hash) pokazujemy jako skrócony hash.
//!
//! Prompt jest rysowany przez edytor (editor.rs); szerokość liczymy
//! po odrzuceniu sekwencji ANSI (editor::visible_width).

use crate::shell::Shell;
use crate::theme::{atom, color_mode, paint, ColorMode};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Theme {
    Plain,
    Color,
    Minimal,
    /// Atom One Dark: prompt, składnia, mux i TUI (theme.rs).
    Atom,
}

impl Theme {
    pub fn from_name(name: Option<&str>) -> Theme {
        match name.map(|n| n.trim().to_ascii_lowercase()).as_deref() {
            Some("color") => Theme::Color,
            Some("minimal") => Theme::Minimal,
            Some("atom") | Some("one-dark") | Some("onedark") => Theme::Atom,
            _ => Theme::Plain,
        }
    }

    pub fn from_shell(shell: &Shell) -> Theme {
        Theme::from_name(shell.get_var("ZLOM_THEME"))
    }
}

/// Skraca katalog domowy do `~` (jak dotychczasowy prompt).
/// Nazwa katalogu/gałęzi z ESC nie może wstrzykiwać sekwencji
/// terminala do promptu.
pub fn sanitize_prompt_text(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

pub fn shorten_home(cwd: &str, home: Option<&str>) -> String {
    match home {
        Some(home) if cwd == home => "~".to_string(),
        Some(home) if cwd.starts_with(&format!("{home}/")) => {
            format!("~{}", &cwd[home.len()..])
        }
        _ => cwd.to_string(),
    }
}

/// Ostatni składnik ścieżki (dla motywu minimal); `~` i `/` bez zmian.
pub fn basename(path: &str) -> &str {
    if path == "~" || path == "/" {
        return path;
    }
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
}

/// Lewy prompt dla motywu. `cwd_shown` już po skróceniu `~`.
/// Status != 0 pokazujemy we wszystkich motywach (`[kod]`).
#[allow(dead_code)]
pub fn format_prompt(theme: Theme, cwd_shown: &str, last_status: i32) -> String {
    format_prompt_mode(theme, cwd_shown, last_status, ColorMode::Ansi256)
}

/// Jak format_prompt, z głębią koloru (atom: truecolor albo 256;
/// ColorMode::None = bez kolorów mimo motywu atom).
pub fn format_prompt_mode(
    theme: Theme,
    cwd_shown: &str,
    last_status: i32,
    mode: ColorMode,
) -> String {
    match theme {
        Theme::Plain => {
            if last_status != 0 {
                format!("zlom:{cwd_shown} [{last_status}]$ ")
            } else {
                format!("zlom:{cwd_shown}$ ")
            }
        }
        Theme::Minimal => {
            let dir = basename(cwd_shown);
            if last_status != 0 {
                format!("[{last_status}] {dir} $ ")
            } else {
                format!("{dir} $ ")
            }
        }
        Theme::Color => {
            // Pogrubiony cyjan `zlom`, niebieski katalog, czerwony
            // status, zielony `$`. Gałąź gita jest w prawym prompcie.
            let status = if last_status != 0 {
                format!(" \x1b[31m[{last_status}]\x1b[0m")
            } else {
                String::new()
            };
            format!("\x1b[1;36mzlom\x1b[0m:\x1b[34m{cwd_shown}\x1b[0m{status} \x1b[32m$\x1b[0m ")
        }
        Theme::Atom => {
            // One Dark: fioletowe zlom, niebieski katalog, czerwony
            // status, zielony $; NO_COLOR daje czysty tekst.
            let status = if last_status != 0 {
                format!(
                    " {}",
                    paint(mode, atom::RED, "1", &format!("[{last_status}]"))
                )
            } else {
                String::new()
            };
            format!(
                "{}:{}{} {} ",
                paint(mode, atom::PURPLE, "1", "zlom"),
                paint(mode, atom::BLUE, "", cwd_shown),
                status,
                paint(mode, atom::GREEN, "1", "$")
            )
        }
    }
}

/// Parsuje treść `.git/HEAD`: `ref: refs/heads/nazwa` -> `nazwa`
/// (ukośniki w nazwie gałęzi zachowane), goły hash -> 7 znaków.
pub fn branch_from_head(head: &str) -> Option<String> {
    let head = head.trim();
    if let Some(reference) = head.strip_prefix("ref:") {
        let reference = reference.trim();
        let branch = reference.strip_prefix("refs/heads/").unwrap_or(reference);
        if branch.is_empty() {
            None
        } else {
            // Nazwa gałęzi trafia do terminala: bez znaków sterujących,
            // ograniczona długość (wrogi .git/HEAD).
            Some(
                crate::secure_io::sanitize_one_line(branch)
                    .chars()
                    .take(256)
                    .collect(),
            )
        }
    } else if head.len() >= 7 && head.chars().all(|c| c.is_ascii_hexdigit()) {
        // Odłączony HEAD: skrócony hash, jak `git status` w skrócie.
        Some(head[..7].to_string())
    } else {
        None
    }
}

/// Gałąź gita dla katalogu `start` (idziemy w górę do korzenia).
/// Brak repozytorium / nieczytelny HEAD = None, nigdy błąd.
fn read_small_regular(path: &Path) -> Option<String> {
    // Tylko zwykły plik i limit 4 KiB: FIFO/symlink do /dev/zero
    // w .git nie zawiesi promptu.
    if !std::fs::metadata(path)
        .map(|m| m.is_file())
        .unwrap_or(false)
    {
        return None;
    }
    crate::secure_io::read_capped_string(path, 4096).ok()
}

pub fn git_branch_in(start: &Path) -> Option<String> {
    let mut dir: Option<&Path> = Some(start);
    while let Some(current) = dir {
        let dot_git = current.join(".git");
        if dot_git.is_dir() {
            if let Some(head) = read_small_regular(&dot_git.join("HEAD")) {
                return branch_from_head(&head);
            }
            return None;
        }
        if dot_git.is_file() {
            // Worktree/submoduł: plik z linią `gitdir: <ścieżka>`.
            let content = read_small_regular(&dot_git)?;
            let gitdir = content.trim().strip_prefix("gitdir:")?.trim();
            let gitdir_path = if Path::new(gitdir).is_absolute() {
                PathBuf::from(gitdir)
            } else {
                current.join(gitdir)
            };
            let head = read_small_regular(&gitdir_path.join("HEAD"))?;
            return branch_from_head(&head);
        }
        dir = current.parent();
    }
    None
}

/// Prawy prompt: `HH:MM` + opcjonalnie ` (gałąź)`.
/// `disabled` (ZLOM_NO_RPROMPT=1) -> None.
pub fn format_rprompt(
    theme: Theme,
    hhmm: &str,
    branch: Option<&str>,
    disabled: bool,
) -> Option<String> {
    if disabled {
        return None;
    }
    let text = match branch {
        Some(branch) => format!("{hhmm} ({branch})"),
        None => hhmm.to_string(),
    };
    match theme {
        Theme::Color => Some(format!("\x1b[2;35m{text}\x1b[0m")),
        // Atom: komentarzowy szary kursywą, jak komentarze One Dark.
        Theme::Atom => Some(paint(ColorMode::Ansi256, atom::COMMENT, "3", &text)),
        _ => Some(text),
    }
}

fn current_cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("?"))
}

/// Lewy prompt REPL-a (motyw + cwd + status z powłoki).
pub fn left_prompt(shell: &Shell) -> String {
    let cwd = current_cwd().to_string_lossy().to_string();
    let shown = sanitize_prompt_text(&shorten_home(&cwd, shell.get_var("HOME")));
    // PS1 z config.rdza (shell.prompt) albo ustawione ręcznie:
    // \w = katalog (~), \W = ostatni składnik, \$ = $, \\ = \.
    if let Some(ps1) = shell.get_var("PS1") {
        if !ps1.is_empty() {
            return ps1
                .replace("\\w", &shown)
                .replace("\\W", basename(&shown))
                .replace("\\$", "$")
                .replace("\\\\", "\\");
        }
    }
    let mode = color_mode(
        shell.get_var("COLORTERM"),
        shell.get_var("TERM"),
        shell.get_var("NO_COLOR"),
        shell.get_var("ZLOM_NO_COLOR"),
    );
    format_prompt_mode(Theme::from_shell(shell), &shown, shell.last_status, mode)
}

/// Prawy prompt REPL-a albo None, gdy wyłączony ZLOM_NO_RPROMPT=1.
pub fn right_prompt(shell: &Shell) -> Option<String> {
    let disabled = shell.get_var("ZLOM_NO_RPROMPT") == Some("1");
    if disabled {
        return None;
    }
    let (_, _, _, hour, minute, _) = crate::sys::now_local();
    let hhmm = format!("{hour:02}:{minute:02}");
    let branch = git_branch_in(&current_cwd());
    format_rprompt(
        Theme::from_shell(shell),
        &hhmm,
        branch.as_deref().map(sanitize_prompt_text).as_deref(),
        disabled,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_selection() {
        assert_eq!(Theme::from_name(None), Theme::Plain);
        assert_eq!(Theme::from_name(Some("plain")), Theme::Plain);
        assert_eq!(Theme::from_name(Some("color")), Theme::Color);
        assert_eq!(Theme::from_name(Some(" COLOR ")), Theme::Color);
        assert_eq!(Theme::from_name(Some("minimal")), Theme::Minimal);
        assert_eq!(Theme::from_name(Some("nieznany")), Theme::Plain);
        assert_eq!(Theme::from_name(Some("atom")), Theme::Atom);
        assert_eq!(Theme::from_name(Some(" One-Dark ")), Theme::Atom);
    }

    #[test]
    fn prompt_formats() {
        assert_eq!(format_prompt(Theme::Plain, "~/x", 0), "zlom:~/x$ ");
        assert_eq!(format_prompt(Theme::Plain, "~/x", 3), "zlom:~/x [3]$ ");
        assert_eq!(
            format_prompt(Theme::Minimal, "~/projekty/zlom", 0),
            "zlom $ "
        );
        assert_eq!(format_prompt(Theme::Minimal, "~", 1), "[1] ~ $ ");
        assert_eq!(format_prompt(Theme::Minimal, "/", 0), "/ $ ");
        let color = format_prompt(Theme::Color, "~/x", 2);
        assert!(color.contains("\x1b[1;36mzlom\x1b[0m"), "{color:?}");
        assert!(color.contains("\x1b[34m~/x\x1b[0m"), "{color:?}");
        assert!(color.contains("[2]"), "{color:?}");
        assert!(color.ends_with("$ \x1b[0m ") || color.contains("\x1b[32m$\x1b[0m "));
    }

    #[test]
    fn shorten_home_cases() {
        assert_eq!(shorten_home("/home/a", Some("/home/a")), "~");
        assert_eq!(shorten_home("/home/a/x", Some("/home/a")), "~/x");
        assert_eq!(shorten_home("/home/ab", Some("/home/a")), "/home/ab");
        assert_eq!(shorten_home("/tmp", None), "/tmp");
    }

    #[test]
    fn branch_parsing() {
        assert_eq!(
            branch_from_head("ref: refs/heads/main\n").as_deref(),
            Some("main")
        );
        assert_eq!(
            branch_from_head("ref: refs/heads/feature/nowa-rzecz\n").as_deref(),
            Some("feature/nowa-rzecz")
        );
        assert_eq!(
            branch_from_head("0123456789abcdef0123456789abcdef01234567\n").as_deref(),
            Some("0123456")
        );
        assert_eq!(branch_from_head(""), None);
        assert_eq!(branch_from_head("ref: refs/heads/"), None);
        assert_eq!(branch_from_head("śmieci"), None);
    }

    #[test]
    fn git_branch_walks_up_and_worktree() {
        let base = std::env::temp_dir().join(format!("zlom-prompt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        let nested = repo.join("a/b/c");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/robocza\n").unwrap();
        assert_eq!(git_branch_in(&nested).as_deref(), Some("robocza"));
        assert_eq!(git_branch_in(&repo).as_deref(), Some("robocza"));

        // Worktree: .git jako plik z gitdir (ścieżka względna).
        let work = base.join("work");
        let real_gitdir = base.join("prawdziwy-gitdir");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&real_gitdir).unwrap();
        std::fs::write(work.join(".git"), "gitdir: ../prawdziwy-gitdir\n").unwrap();
        std::fs::write(real_gitdir.join("HEAD"), "ref: refs/heads/wt\n").unwrap();
        assert_eq!(git_branch_in(&work).as_deref(), Some("wt"));

        // Poza repozytorium: None (tempdir może leżeć w repo — sprawdzamy
        // tylko, że nie panikuje; dokładny None testuje parsowanie wyżej).
        let _ = git_branch_in(&base);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn rprompt_format_and_disable() {
        assert_eq!(
            format_rprompt(Theme::Plain, "09:41", Some("main"), false).as_deref(),
            Some("09:41 (main)")
        );
        assert_eq!(
            format_rprompt(Theme::Plain, "09:41", None, false).as_deref(),
            Some("09:41")
        );
        assert_eq!(
            format_rprompt(Theme::Plain, "09:41", Some("main"), true),
            None
        );
        let atom_prompt = format_prompt_mode(Theme::Atom, "~/x", 2, ColorMode::TrueColor);
        assert!(atom_prompt.contains("38;2;198;120;221"), "{atom_prompt:?}");
        assert!(atom_prompt.contains("38;2;97;175;239"), "{atom_prompt:?}");
        assert!(atom_prompt.contains("[2]"), "{atom_prompt:?}");
        let atom_256 = format_prompt_mode(Theme::Atom, "~/x", 0, ColorMode::Ansi256);
        assert!(atom_256.contains("38;5;"), "{atom_256:?}");
        assert_eq!(
            format_prompt_mode(Theme::Atom, "~/x", 0, ColorMode::None),
            "zlom:~/x $ "
        );
        let color = format_rprompt(Theme::Color, "09:41", Some("main"), false).unwrap();
        assert!(color.contains("09:41 (main)"), "{color:?}");
        assert!(color.starts_with("\x1b["));
    }
}
