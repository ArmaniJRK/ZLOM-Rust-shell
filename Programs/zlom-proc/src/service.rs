//! Kontrola usług: wykrywanie menedżera usług i budowanie poleceń.
//! Domyślnie usługi użytkownika (`systemctl --user`); usługi systemowe
//! wymagają jawnego --system i potwierdzenia przy akcjach zmieniających.
//! Bez systemd zostaje SysV (`service <nazwa> <akcja>`), a gdy nie ma
//! żadnego, mówimy to wprost zamiast udawać. Budowanie polecenia jest
//! czystą funkcją — --dry-run pokazuje dokładnie to, co by się wykonało.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceManager {
    Systemd,
    SysV,
    None,
}

impl ServiceManager {
    pub fn name(&self) -> &'static str {
        match self {
            ServiceManager::Systemd => "systemd",
            ServiceManager::SysV => "sysv (service)",
            ServiceManager::None => "brak",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    User,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    List,
    Status,
    Start,
    Stop,
    Restart,
    Enable,
    Disable,
    IsActive,
}

impl Action {
    pub fn parse(text: &str) -> Result<Action, String> {
        match text {
            "list" => Ok(Action::List),
            "status" => Ok(Action::Status),
            "start" => Ok(Action::Start),
            "stop" => Ok(Action::Stop),
            "restart" => Ok(Action::Restart),
            "enable" => Ok(Action::Enable),
            "disable" => Ok(Action::Disable),
            "is-active" => Ok(Action::IsActive),
            other => Err(format!(
                "nieznana akcja usługi {other} (list|status|start|stop|restart|enable|disable|is-active)"
            )),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Action::List => "list",
            Action::Status => "status",
            Action::Start => "start",
            Action::Stop => "stop",
            Action::Restart => "restart",
            Action::Enable => "enable",
            Action::Disable => "disable",
            Action::IsActive => "is-active",
        }
    }

    /// Czy akcja zmienia stan usługi (wymaga potwierdzenia dla
    /// zakresu systemowego).
    pub fn is_mutating(&self) -> bool {
        matches!(
            self,
            Action::Start | Action::Stop | Action::Restart | Action::Enable | Action::Disable
        )
    }

    pub fn needs_unit(&self) -> bool {
        !matches!(self, Action::List)
    }
}

/// Czysta decyzja wykrywania: systemd tylko, gdy działa jako PID 1
/// (istnieje /run/systemd/system) i jest systemctl; sam binarny
/// systemctl bez działającego systemd (kontener, Termux) nie wystarczy.
pub fn detect_from(
    systemd_runtime: bool,
    has_systemctl: bool,
    has_service_cmd: bool,
    has_initd: bool,
) -> ServiceManager {
    if systemd_runtime && has_systemctl {
        ServiceManager::Systemd
    } else if has_service_cmd || has_initd {
        ServiceManager::SysV
    } else {
        ServiceManager::None
    }
}

fn on_path(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        let candidate = dir.join(program);
        candidate.is_file() && is_executable(&candidate)
    })
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(_path: &Path) -> bool {
    false
}

pub fn detect() -> ServiceManager {
    detect_from(
        Path::new("/run/systemd/system").is_dir(),
        on_path("systemctl"),
        on_path("service"),
        Path::new("/etc/init.d").is_dir(),
    )
}

/// Nazwa jednostki: litery, cyfry i . _ - @ : ; bez ścieżek, bez
/// wiodącej kropki/myślnika (myślnik byłby flagą dla systemctl).
pub fn validate_unit(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 128 {
        return Err(format!("zła nazwa usługi {name:?}"));
    }
    if name.starts_with('-') || name.starts_with('.') || name.contains("..") {
        return Err(format!("zła nazwa usługi {name:?}"));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@' | ':'))
    {
        return Err(format!(
            "zła nazwa usługi {name:?} (dozwolone: litery, cyfry, . _ - @ :)"
        ));
    }
    Ok(())
}

/// Buduje dokładne argv polecenia usługi. Dla SysV zakres użytkownika
/// nie istnieje — błąd zamiast cichego przejścia na systemowy, a
/// enable/disable/is-active nie mają odpowiednika w `service`.
pub fn build_command(
    manager: ServiceManager,
    scope: Scope,
    action: Action,
    unit: Option<&str>,
) -> Result<Vec<String>, String> {
    if action.needs_unit() {
        let unit = unit.ok_or_else(|| format!("service {} wymaga nazwy usługi", action.name()))?;
        validate_unit(unit)?;
    }
    match manager {
        ServiceManager::None => Err(
            "nie wykryto menedżera usług (brak działającego systemd i polecenia service); na Androidzie/Termuxie usług systemowych nie ma — użyj start/stop procesów"
                .into(),
        ),
        ServiceManager::Systemd => {
            let mut cmd = vec!["systemctl".to_string()];
            if scope == Scope::User {
                cmd.push("--user".into());
            }
            match action {
                Action::List => {
                    cmd.push("list-units".into());
                    cmd.push("--type=service".into());
                    cmd.push("--all".into());
                    cmd.push("--no-pager".into());
                }
                _ => {
                    cmd.push(action.name().into());
                    if action == Action::Status {
                        cmd.push("--no-pager".into());
                    }
                    cmd.push(unit.unwrap().to_string());
                }
            }
            Ok(cmd)
        }
        ServiceManager::SysV => {
            if scope == Scope::User {
                return Err(
                    "SysV (service) nie ma usług użytkownika; dodaj --system, jeśli naprawdę chodzi o usługę systemową"
                        .into(),
                );
            }
            match action {
                Action::List => Ok(vec!["service".into(), "--status-all".into()]),
                Action::Status | Action::Start | Action::Stop | Action::Restart => {
                    let name = unit
                        .unwrap()
                        .strip_suffix(".service")
                        .unwrap_or_else(|| unit.unwrap());
                    Ok(vec![
                        "service".into(),
                        name.to_string(),
                        action.name().into(),
                    ])
                }
                _ => Err(format!(
                    "SysV (service) nie obsługuje akcji {}",
                    action.name()
                )),
            }
        }
    }
}

/// Cytowanie argv do pokazania człowiekowi (--dry-run).
pub fn shell_join(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| {
            if !arg.is_empty()
                && arg.chars().all(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(c, '-' | '_' | '.' | '/' | ':' | '=' | '@')
                })
            {
                arg.clone()
            } else {
                format!("'{}'", arg.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_rules() {
        assert_eq!(
            detect_from(true, true, false, false),
            ServiceManager::Systemd
        );
        // systemctl bez działającego systemd to nie systemd
        assert_eq!(detect_from(false, true, true, false), ServiceManager::SysV);
        assert_eq!(detect_from(false, false, false, true), ServiceManager::SysV);
        assert_eq!(
            detect_from(false, false, false, false),
            ServiceManager::None
        );
    }

    #[test]
    fn systemd_user_and_system_commands() {
        assert_eq!(
            build_command(
                ServiceManager::Systemd,
                Scope::User,
                Action::Start,
                Some("syncthing")
            )
            .unwrap(),
            vec!["systemctl", "--user", "start", "syncthing"]
        );
        assert_eq!(
            build_command(
                ServiceManager::Systemd,
                Scope::System,
                Action::Status,
                Some("ssh.service")
            )
            .unwrap(),
            vec!["systemctl", "status", "--no-pager", "ssh.service"]
        );
        assert_eq!(
            build_command(ServiceManager::Systemd, Scope::User, Action::List, None).unwrap(),
            vec![
                "systemctl",
                "--user",
                "list-units",
                "--type=service",
                "--all",
                "--no-pager"
            ]
        );
    }

    #[test]
    fn sysv_limits_are_explicit() {
        assert_eq!(
            build_command(
                ServiceManager::SysV,
                Scope::System,
                Action::Restart,
                Some("cron.service")
            )
            .unwrap(),
            vec!["service", "cron", "restart"]
        );
        // zakres użytkownika nie przechodzi po cichu na systemowy
        assert!(build_command(
            ServiceManager::SysV,
            Scope::User,
            Action::Start,
            Some("cron")
        )
        .is_err());
        assert!(build_command(
            ServiceManager::SysV,
            Scope::System,
            Action::Enable,
            Some("cron")
        )
        .is_err());
        assert!(build_command(ServiceManager::None, Scope::User, Action::List, None).is_err());
    }

    #[test]
    fn unit_validation() {
        assert!(validate_unit("syncthing.service").is_ok());
        assert!(validate_unit("getty@tty1.service").is_ok());
        assert!(validate_unit("-rf").is_err());
        assert!(validate_unit("../etc/passwd").is_err());
        assert!(validate_unit("a b").is_err());
        assert!(validate_unit("").is_err());
        assert!(build_command(ServiceManager::Systemd, Scope::User, Action::Start, None).is_err());
    }
}
