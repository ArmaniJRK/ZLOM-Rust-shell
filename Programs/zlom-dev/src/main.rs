//! zlom-dev — centrum deweloperskie ZLOM (CLI).
//! Logika w bibliotece `zlom_dev`; tu tylko dispatch i wyjście.

use std::path::PathBuf;
use std::process::ExitCode;
use zlom_dev::project::{detect, Project};
use zlom_dev::runner::{run_tool, ToolResult};
use zlom_dev::{choose_builder, mould_core, tool_json, Cli, Status, HELP, RUST_ACTIONS, VERSION};
use zlom_dev::{cola_args, doctor, doctor_json, git_args, parse_cli, project_json, rdza_args};

fn print_tool(result: &ToolResult, json: bool) -> u8 {
    if json {
        println!("{}", tool_json(result));
    } else {
        print!("{}", result.stdout);
        if !result.stdout.is_empty() && !result.stdout.ends_with('\n') {
            println!();
        }
        eprint!("{}", result.stderr);
        if result.truncated {
            eprintln!("zlom-dev: wyjście narzędzia przycięte do limitu");
        }
    }
    match result.code {
        Some(0) => 0,
        Some(code) if (1..=125).contains(&code) => code as u8,
        _ => 1,
    }
}

fn run_and_print(tool: &str, args: &[String], project: &Project, json: bool) -> u8 {
    match run_tool(tool, args, &project.root, None) {
        Ok(result) => print_tool(&result, json),
        Err(e) => {
            if json {
                println!(
                    "{{\"tool\":{},\"success\":false,\"error\":{}}}",
                    format!("\"{}\"", zlom_dev::escape_json(tool)),
                    format!("\"{}\"", zlom_dev::escape_json(&e))
                );
            } else {
                eprintln!("zlom-dev: {e}");
            }
            1
        }
    }
}

fn usage_error(msg: &str, json: bool) -> u8 {
    if json {
        println!(
            "{{\"success\":false,\"error\":{}}}",
            format!("\"{}\"", zlom_dev::escape_json(msg))
        );
    } else {
        eprintln!("zlom-dev: {msg}");
    }
    2
}

fn print_info(project: &Project, json: bool) -> u8 {
    if json {
        println!("{}", project_json(project));
        return 0;
    }
    println!("root: {}", project.root.display());
    println!("kind: {}", project.kind);
    println!(
        "package: {} {}",
        project.name.as_deref().unwrap_or("-"),
        project.version.as_deref().unwrap_or("-")
    );
    if project.workspace {
        println!("workspace: yes");
    }
    for m in &project.manifests {
        println!(
            "manifest: {} ({} {})",
            m.file,
            m.name.as_deref().unwrap_or("-"),
            m.version.as_deref().unwrap_or("-")
        );
    }
    if project.manifests.is_empty() {
        println!("manifest: brak (Cargo.toml/Cargo.rdza/Cola.rdza)");
    }
    println!(
        "layout: main={} lib={} readme={} readme.en={} changelog={} man={} git={}",
        project.has_main,
        project.has_lib,
        project.has_readme,
        project.has_readme_en,
        project.has_changelog,
        project.has_man,
        project.has_git
    );
    if !project.lockfiles.is_empty() {
        println!("lockfiles: {}", project.lockfiles.join(", "));
    }
    0
}

fn print_doctor(project: &Project, json: bool) -> u8 {
    let checks = doctor(project);
    let fails = checks.iter().filter(|c| c.status == Status::Fail).count();
    if json {
        println!("{}", doctor_json(project, &checks));
    } else {
        for c in &checks {
            println!("[{}] {}: {}", c.status.as_str(), c.name, c.detail);
        }
        let warns = checks.iter().filter(|c| c.status == Status::Warn).count();
        println!("doctor: fail={fails} warn={warns}");
    }
    if fails > 0 {
        1
    } else {
        0
    }
}

fn run(cli: Cli) -> u8 {
    let json = cli.json;
    if cli.cmd.is_empty() {
        println!("{HELP}");
        return 0;
    }
    let cmd = cli.cmd[0].as_str();
    let rest = &cli.cmd[1..];
    match cmd {
        "-h" | "--help" | "help" => {
            println!("{HELP}");
            return 0;
        }
        "-V" | "--version" | "version" => {
            if json {
                println!("{{\"name\":\"zlom-dev\",\"version\":\"{VERSION}\"}}");
            } else {
                println!("zlom-dev {VERSION}");
            }
            return 0;
        }
        _ => {}
    }
    let start = cli
        .dir
        .clone()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let project = detect(&start);
    match cmd {
        "info" | "detect" => {
            if !rest.is_empty() {
                return usage_error("usage: zlom-dev info [--dir KATALOG]", json);
            }
            print_info(&project, json)
        }
        "doctor" => {
            if !rest.is_empty() {
                return usage_error("usage: zlom-dev doctor [--dir KATALOG]", json);
            }
            print_doctor(&project, json)
        }
        "git" => match git_args(rest) {
            Ok(args) => run_and_print("git", &args, &project, json),
            Err(e) => usage_error(&e, json),
        },
        "rdza" => match rdza_args(rest) {
            Ok(args) => run_and_print("rdza", &args, &project, json),
            Err(e) => usage_error(&e, json),
        },
        "cola" => match cola_args(rest) {
            Ok(args) => run_and_print("cola", &args, &project, json),
            Err(e) => usage_error(&e, json),
        },
        action if RUST_ACTIONS.contains(&action) => {
            let builder = match choose_builder() {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("zlom-dev: {e}");
                    return 1;
                }
            };
            if builder == "cargo" && project.kind == "cola-native" && !json {
                eprintln!(
                    "zlom-dev: brak cola, próbuję cargo (projekt Cola.rdza może wymagać coli)"
                );
            }
            let mut args = vec![action.to_string()];
            args.extend(rest.iter().cloned());
            run_and_print(builder, &args, &project, json)
        }
        "mould" => {
            // mould info --json: strukturalnie, reszta tekstowo
            if json && rest.len() == 2 && rest[0] == "info" {
                return match mould_core::check_file(std::path::Path::new(&rest[1])) {
                    Ok(info) => {
                        let caps: Vec<String> = info
                            .capabilities
                            .iter()
                            .map(|c| format!("\"{}\"", zlom_dev::escape_json(c)))
                            .collect();
                        let shapes: Vec<String> = info
                            .shapes
                            .iter()
                            .map(|c| format!("\"{}\"", zlom_dev::escape_json(c)))
                            .collect();
                        println!(
                            "{{\"file\":{},\"manifest\":{},\"version\":{},\"capabilities\":[{}],\"shapes\":[{}]}}",
                            format!("\"{}\"", zlom_dev::escape_json(&rest[1])),
                            info.manifest_name
                                .as_deref()
                                .map(|n| format!("\"{}\"", zlom_dev::escape_json(n)))
                                .unwrap_or_else(|| "null".into()),
                            info.manifest_version
                                .as_deref()
                                .map(|n| format!("\"{}\"", zlom_dev::escape_json(n)))
                                .unwrap_or_else(|| "null".into()),
                            caps.join(","),
                            shapes.join(",")
                        );
                        0
                    }
                    Err(e) => usage_error(&e, json),
                };
            }
            match mould_core::mould_command(rest) {
                Ok(out) => {
                    if json {
                        println!(
                            "{{\"success\":true,\"output\":{}}}",
                            format!("\"{}\"", zlom_dev::escape_json(&out))
                        );
                    } else {
                        print!("{out}");
                        if !out.is_empty() && !out.ends_with('\n') {
                            println!();
                        }
                    }
                    0
                }
                Err(e) => usage_error(&e, json),
            }
        }
        other => usage_error(
            &format!("nieznana komenda {other}; zobacz zlom-dev --help"),
            json,
        ),
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    zlom_dev::swapsrv_autostart::ensure_for_args(&argv, "zlom-dev");
    let code = match parse_cli(&argv) {
        Ok(cli) => run(cli),
        Err(e) => usage_error(&e, argv.iter().any(|a| a == "--json")),
    };
    ExitCode::from(code)
}
