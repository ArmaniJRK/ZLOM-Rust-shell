use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Backend {
    Cola,
    Cargo,
    Cmake,
    Make,
    Node,
    Python,
    Gradle,
    Script,
}

impl Backend {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Cola => "cola",
            Self::Cargo => "cargo",
            Self::Cmake => "cmake",
            Self::Make => "make",
            Self::Node => "npm",
            Self::Python => "python",
            Self::Gradle => "gradle",
            Self::Script => "script",
        }
    }
}

fn configured_backend(root: &Path) -> Option<String> {
    let manifest = fs::read_to_string(root.join("rdza.rdza")).ok()?;
    let document = crate::format::parse(&manifest).ok()?;
    document
        .block("build")?
        .get_str("system")
        .map(str::to_owned)
}

pub(crate) fn detect_backend(root: &Path, requested: Option<&str>) -> Result<Backend, String> {
    let choice = requested
        .map(str::to_owned)
        .or_else(|| configured_backend(root));
    if let Some(name) = choice {
        return match name.as_str() {
            "auto" => detect_backend(root, None),
            // Jeden backend: COLA (działa jak dawna OdRdza).
            "cola" => if crate::cola::descriptor_path(root).is_some() {
                Ok(Backend::Cola)
            } else {
                Err("COLA backend selected but its descriptor Cola.rdza is missing".into())
            },
            "cargo" => Ok(Backend::Cargo),
            "cmake" => Ok(Backend::Cmake),
            "make" => Ok(Backend::Make),
            "npm" | "node" => Ok(Backend::Node),
            "python" => Ok(Backend::Python),
            "gradle" | "kotlin" => Ok(Backend::Gradle),
            "script" => if root.join("build.sh").is_file() { Ok(Backend::Script) } else { Err("script backend selected but build.sh is missing".into()) },
            other => Err(format!("unknown build system '{other}' (supported: auto, cola, cargo, cmake, make, npm, python, gradle, script)")),
        };
    }
    if crate::cola::descriptor_path(root).is_some() {
        return Ok(Backend::Cola);
    }
    if root.join("Cargo.toml").is_file() {
        return Ok(Backend::Cargo);
    }
    if root.join("CMakeLists.txt").is_file() {
        return Ok(Backend::Cmake);
    }
    if root.join("Makefile").is_file()
        || root.join("makefile").is_file()
        || root.join("GNUmakefile").is_file()
    {
        return Ok(Backend::Make);
    }
    if root.join("build.sh").is_file() {
        return Ok(Backend::Script);
    }
    if root.join("package.json").is_file() {
        return Ok(Backend::Node);
    }
    if root.join("settings.gradle").is_file()
        || root.join("settings.gradle.kts").is_file()
        || root.join("build.gradle").is_file()
        || root.join("build.gradle.kts").is_file()
        || root.join("gradlew").is_file()
    {
        return Ok(Backend::Gradle);
    }
    if root.join("pyproject.toml").is_file()
        || root.join("setup.py").is_file()
        || root.join("requirements.txt").is_file()
    {
        return Ok(Backend::Python);
    }
    Err(
        "cannot detect build system; add a build block with system = \"...\" to rdza.rdza or pass --system"
            .into(),
    )
}

pub(crate) fn execute(program: &str, args: &[String], cwd: &Path) -> Result<(), String> {
    eprintln!(
        "rdza-build: {} {}",
        program,
        crate::sandbox::redact_args(args).join(" ")
    );
    let mode = crate::sandbox::resolve_mode(None)?;
    let spec =
        crate::sandbox::SandboxSpec::new(mode, cwd, Some(std::time::Duration::from_secs(3600)));
    let status = crate::sandbox::run(
        &spec,
        Path::new(program),
        args,
        cwd,
        &[],
        &format!("build step '{program}'"),
    )?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} failed with {status}"))
    }
}

pub(crate) fn build_with(backend: Backend, root: &Path, extra: &[String]) -> Result<(), String> {
    match backend {
        Backend::Cola => crate::cola::build(root, extra),
        Backend::Cargo => {
            let mut args = vec!["build".to_string(), "--release".to_string()];
            args.extend_from_slice(extra);
            execute("cargo", &args, root)
        }
        Backend::Cmake => {
            let dir = root.join("build");
            execute(
                "cmake",
                &[
                    "-S".into(),
                    ".".into(),
                    "-B".into(),
                    "build".into(),
                    "-DCMAKE_BUILD_TYPE=Release".into(),
                ],
                root,
            )?;
            let mut args = vec![
                "--build".into(),
                dir.to_string_lossy().into_owned(),
                "--config".into(),
                "Release".into(),
            ];
            args.extend_from_slice(extra);
            execute("cmake", &args, root)
        }
        Backend::Make => {
            let mut args = vec!["-j".into()];
            args.extend_from_slice(extra);
            execute("make", &args, root)
        }
        Backend::Node => {
            let mut args = vec!["run".into(), "build".into()];
            if !extra.is_empty() {
                args.push("--".into());
                args.extend_from_slice(extra);
            }
            execute("npm", &args, root)
        }
        Backend::Python => {
            if root.join("pyproject.toml").is_file() || root.join("setup.py").is_file() {
                let mut args = vec!["-m".into(), "build".into()];
                args.extend_from_slice(extra);
                execute("python", &args, root)
            } else {
                execute(
                    "python",
                    &["-m".into(), "compileall".into(), ".".into()],
                    root,
                )
            }
        }
        Backend::Gradle => {
            let wrapper = root.join("gradlew");
            let program = if wrapper.is_file() {
                "./gradlew"
            } else {
                "gradle"
            };
            let mut args = vec!["build".into()];
            args.extend_from_slice(extra);
            execute(program, &args, root)
        }
        Backend::Script => {
            let mut args = vec!["build.sh".to_string()];
            args.extend_from_slice(extra);
            execute("sh", &args, root)
        }
    }
}

pub(crate) fn clean_with(backend: Backend, root: &Path) -> Result<(), String> {
    match backend {
        Backend::Cola => crate::cola::clean(root),
        Backend::Cargo => execute("cargo", &["clean".into()], root),
        Backend::Cmake => {
            let build_dir = root.join("build");
            if build_dir.exists() {
                execute(
                    "cmake",
                    &[
                        "--build".into(),
                        "build".into(),
                        "--target".into(),
                        "clean".into(),
                    ],
                    root,
                )
            } else {
                Ok(())
            }
        }
        Backend::Make => execute("make", &["clean".into()], root),
        Backend::Node => {
            for name in ["dist", "build"] {
                let path = root.join(name);
                if path.exists() {
                    fs::remove_dir_all(&path)
                        .map_err(|e| format!("remove {}: {e}", path.display()))?;
                }
            }
            Ok(())
        }
        Backend::Python => {
            for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name == "build"
                    || name == "dist"
                    || name == "__pycache__"
                    || name.ends_with(".egg-info")
                {
                    let path = entry.path();
                    if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                        fs::remove_dir_all(&path)
                    } else {
                        fs::remove_file(&path)
                    }
                    .map_err(|e| format!("remove {}: {e}", path.display()))?;
                }
            }
            Ok(())
        }
        Backend::Gradle => {
            let wrapper = root.join("gradlew");
            execute(
                if wrapper.is_file() {
                    "./gradlew"
                } else {
                    "gradle"
                },
                &["clean".into()],
                root,
            )
        }
        Backend::Script => {
            if root.join("clean.sh").is_file() {
                execute("sh", &["clean.sh".into()], root)
            } else {
                Ok(())
            }
        }
    }
}

pub(crate) fn project_root(
    args: &[String],
) -> Result<(PathBuf, Option<String>, Vec<String>), String> {
    let mut root = env::current_dir().map_err(|e| e.to_string())?;
    let mut system = None;
    let mut extra = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if let Some(value) = arg.strip_prefix("--sandbox=") {
            let mode = crate::sandbox::parse_mode(value)?;
            env::set_var("RDZA_SANDBOX", mode.as_str());
            env::set_var("RDZA_SANDBOX_CLI", "1");
        } else if arg == "--sandbox" {
            let value = iter.next().ok_or("--sandbox requires full|limits|off")?;
            let mode = crate::sandbox::parse_mode(value)?;
            env::set_var("RDZA_SANDBOX", mode.as_str());
            env::set_var("RDZA_SANDBOX_CLI", "1");
        } else if arg == "--system" {
            system = Some(
                iter.next()
                    .ok_or("--system requires a backend name")?
                    .clone(),
            );
        } else if arg == "--dir" {
            root = PathBuf::from(iter.next().ok_or("--dir requires a directory")?);
        } else {
            extra.push(arg.clone());
        }
    }
    if !root.is_dir() {
        return Err(format!(
            "project directory does not exist: {}",
            root.display()
        ));
    }
    Ok((root, system, extra))
}

pub fn build(args: &[String]) -> Result<(), String> {
    let (root, system, extra) = project_root(args)?;
    let backend = detect_backend(&root, system.as_deref())?;
    eprintln!("rdza-build: backend {}", backend.name());
    build_with(backend, &root, &extra)
}

pub fn clean(args: &[String]) -> Result<(), String> {
    let (root, system, _) = project_root(args)?;
    let backend = detect_backend(&root, system.as_deref())?;
    eprintln!("rdza-build: cleaning with {}", backend.name());
    clean_with(backend, &root)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn python_clean_removes_egg_info_and_build_artifacts() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("demo.egg-info")).unwrap();
        fs::create_dir(d.path().join("__pycache__")).unwrap();
        fs::create_dir(d.path().join("build")).unwrap();
        clean_with(Backend::Python, d.path()).unwrap();
        assert!(!d.path().join("demo.egg-info").exists());
        assert!(!d.path().join("__pycache__").exists());
        assert!(!d.path().join("build").exists());
    }

    #[test]
    fn detects_common_build_descriptors() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("CMakeLists.txt"), "project(test)").unwrap();
        assert_eq!(detect_backend(d.path(), None).unwrap(), Backend::Cmake);
        fs::remove_file(d.path().join("CMakeLists.txt")).unwrap();
        fs::write(d.path().join("Makefile"), "all:").unwrap();
        assert_eq!(detect_backend(d.path(), None).unwrap(), Backend::Make);
    }
    #[test]
    fn explicit_backend_overrides_detection() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("Makefile"), "all:").unwrap();
        assert_eq!(
            detect_backend(d.path(), Some("cargo")).unwrap(),
            Backend::Cargo
        );
    }
    #[test]
    fn detects_cola_descriptor_before_cargo() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("Cargo.toml"), "[package]").unwrap();
        fs::write(
            d.path().join("OdRdza.rdza"),
            r#"build {
    step {
        program = "cargo"
    }
}"#,
        )
        .unwrap();
        assert_eq!(detect_backend(d.path(), None).unwrap(), Backend::Cola);
    }
    #[test]
    fn detects_legacy_descriptor_names() {
        for name in ["OdRdza.rdz", "OdRdza.rsni"] {
            let d = tempfile::tempdir().unwrap();
            fs::write(d.path().join("Cargo.toml"), "[package]").unwrap();
            fs::write(
                d.path().join(name),
                r#"build {
    step {
        program = "cargo"
    }
}"#,
            )
            .unwrap();
            assert_eq!(detect_backend(d.path(), None).unwrap(), Backend::Cola);
            assert_eq!(
                crate::descriptor::descriptor_path(d.path())
                    .unwrap()
                    .file_name()
                    .unwrap(),
                name
            );
        }
    }

    #[test]
    fn cola_descriptor_has_priority_over_legacy() {
        let d = tempfile::tempdir().unwrap();
        for name in ["Cola.rdza", "OdRdza.rdza", "OdRdza.rdz", "OdRdza.rsni"] {
            fs::write(d.path().join(name), "build {\\n}\\n").unwrap();
        }
        assert_eq!(
            crate::descriptor::descriptor_path(d.path())
                .unwrap()
                .file_name()
                .unwrap(),
            "Cola.rdza"
        );
    }

    #[test]
    fn backend_can_come_from_rdza_manifest() {
        let d = tempfile::tempdir().unwrap();
        fs::write(
            d.path().join("rdza.rdza"),
            "package {\n    name = \"demo\"\n    version = \"0.1.0\"\n}\nbuild {\n    system = \"make\"\n}\n",
        )
        .unwrap();
        assert_eq!(detect_backend(d.path(), None).unwrap(), Backend::Make);
    }

    #[test]
    fn cola_is_the_one_descriptor_backend() {
        let d = tempfile::tempdir().unwrap();
        fs::write(
            d.path().join("Cola.rdza"),
            "build {
}
",
        )
        .unwrap();
        assert_eq!(detect_backend(d.path(), None).unwrap(), Backend::Cola);
        assert_eq!(Backend::Cola.name(), "cola");
        assert_eq!(
            detect_backend(d.path(), Some("cola")).unwrap(),
            Backend::Cola
        );
        assert!(detect_backend(d.path(), Some("odrdza")).is_err());
    }

    #[test]
    fn rejects_unknown_backend() {
        let d = tempfile::tempdir().unwrap();
        assert!(detect_backend(d.path(), Some("unknown")).is_err());
    }

    #[test]
    fn detects_script_backend_by_build_sh() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("build.sh"), "echo hi\n").unwrap();
        assert_eq!(detect_backend(d.path(), None).unwrap(), Backend::Script);
        assert_eq!(
            detect_backend(d.path(), Some("script")).unwrap(),
            Backend::Script
        );
    }
}
