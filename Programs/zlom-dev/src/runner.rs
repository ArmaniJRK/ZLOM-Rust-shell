//! Uruchamianie narzędzi zewnętrznych (git/cola/cargo/rdza):
//! wyszukiwanie w PATH, nadpisanie env ZLOM_DEV_<NARZĘDZIE>,
//! przechwycenie wyjścia z limitem, opcjonalny timeout.
//! Puste ZLOM_DEV_COLA= wyłącza narzędzie (jakby go nie było) —
//! przydaje się w testach i przy wymuszaniu cargo zamiast coli.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const MAX_OUTPUT: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct ToolResult {
    pub tool: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

impl ToolResult {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join(name);
        if is_executable(&cand) {
            return Some(cand);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{name}.exe"));
            if is_executable(&exe) {
                return Some(exe);
            }
        }
    }
    None
}

/// Znajduje narzędzie: ZLOM_DEV_GIT / _COLA / _CARGO / _RDZA / ...
/// (ścieżka albo nazwa w PATH; pusta wartość = wyłączone),
/// inaczej PATH.
pub fn find_tool(name: &str) -> Option<PathBuf> {
    let env_key = format!("ZLOM_DEV_{}", name.to_ascii_uppercase().replace('-', "_"));
    if let Ok(value) = std::env::var(&env_key) {
        let value = value.trim();
        if value.is_empty() {
            return None;
        }
        let p = PathBuf::from(value);
        if value.contains('/') || value.contains('\\') {
            return if is_executable(&p) { Some(p) } else { None };
        }
        return in_path(value);
    }
    in_path(name)
}

pub fn tool_available(name: &str) -> bool {
    find_tool(name).is_some()
}

/// Uruchamia narzędzie w `dir`, przechwytuje stdout/stderr
/// (limit MAX_OUTPUT na strumień, reszta drenowana i oznaczana
/// jako truncated), stdin zamknięty. `timeout` None = bez limitu
/// (build/test), Some dla sond wersji w doctorze.
pub fn run_tool(
    name: &str,
    args: &[String],
    dir: &Path,
    timeout: Option<Duration>,
) -> Result<ToolResult, String> {
    let program = find_tool(name).ok_or_else(|| {
        format!(
            "brak narzędzia `{name}` w PATH (albo wyłączone przez ZLOM_DEV_{})",
            name.to_ascii_uppercase().replace('-', "_")
        )
    })?;
    run_program(name, &program, args, dir, timeout)
}

pub fn run_program(
    name: &str,
    program: &Path,
    args: &[String],
    dir: &Path,
    timeout: Option<Duration>,
) -> Result<ToolResult, String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{name} ({}): {e}", program.display()))?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = out_pipe.as_mut() {
            let _ = pipe.take((MAX_OUTPUT + 1) as u64).read_to_end(&mut buf);
            // drenuj resztę, żeby dziecko nie zablokowało się na pipe
            let mut sink = [0u8; 8192];
            while let Ok(n) = pipe.read(&mut sink) {
                if n == 0 {
                    break;
                }
            }
        }
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = err_pipe.as_mut() {
            let _ = pipe.take((MAX_OUTPUT + 1) as u64).read_to_end(&mut buf);
            let mut sink = [0u8; 8192];
            while let Ok(n) = pipe.read(&mut sink) {
                if n == 0 {
                    break;
                }
            }
        }
        buf
    });
    let deadline = timeout.map(|t| Instant::now() + t);
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None => {
                if let Some(d) = deadline {
                    if Instant::now() > d {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(format!(
                            "{name}: przekroczony limit czasu {} s",
                            timeout.map(|t| t.as_secs()).unwrap_or(0)
                        ));
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    };
    let stdout = out_thread.join().unwrap_or_default();
    let stderr = err_thread.join().unwrap_or_default();
    let truncated = stdout.len() > MAX_OUTPUT || stderr.len() > MAX_OUTPUT;
    Ok(ToolResult {
        tool: name.to_string(),
        program: program.to_path_buf(),
        args: args.to_vec(),
        code: status.code(),
        stdout: String::from_utf8_lossy(&stdout[..stdout.len().min(MAX_OUTPUT)]).into_owned(),
        stderr: String::from_utf8_lossy(&stderr[..stderr.len().min(MAX_OUTPUT)]).into_owned(),
        truncated,
    })
}

/// Pierwsza linia `--version` narzędzia (doctor), None gdy brak/błąd.
pub fn tool_version(name: &str, dir: &Path) -> Option<String> {
    let result = run_tool(
        name,
        &["--version".to_string()],
        dir,
        Some(Duration::from_secs(5)),
    )
    .ok()?;
    let text = if result.stdout.trim().is_empty() {
        &result.stderr
    } else {
        &result.stdout
    };
    text.lines().next().map(|l| l.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_env_disables_tool() {
        std::env::set_var("ZLOM_DEV_NOPE_TOOL_X", "");
        assert!(find_tool("nope-tool-x").is_none());
        std::env::remove_var("ZLOM_DEV_NOPE_TOOL_X");
        std::env::set_var("ZLOM_DEV_NOPE_TOOL_X", "/nonexistent/nope");
        assert!(find_tool("nope-tool-x").is_none());
        std::env::remove_var("ZLOM_DEV_NOPE_TOOL_X");
    }
}
