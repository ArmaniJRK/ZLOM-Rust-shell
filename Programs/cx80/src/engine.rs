//! Silnik CX80: 11 rdzeni języków nad wspólnym AST/IR.
//!
//! `Engine` jest punktem osadzania CX80 w innych programach: trzyma
//! rejestr 11 rdzeni (`cores`: 8 z Translations plus go/java/php), parsuje składnię pomieszaną i składnię
//! pojedynczego rdzenia, emituje/tłumaczy rdzeń -> IR -> rdzeń,
//! prowadzi pipeline etapów (parse -> check -> emit/build) z raportem
//! i hookami zdarzeń, a check pakietu idzie przez strażnika zlom-ai
//! jak dotychczas. CLI `cx80` działa przez ten silnik, nie obok niego.
//!
//! Uczciwie: rdzenie to frontendy/backendy nad wspólnym IR podzbioru
//! Translations, nie pełne natywne runtime'y/VM każdego języka.
//! Wykonanie to kompilacja wspólnego AST do Rusta i rustc.

use std::path::{Path, PathBuf};

use translations::Language;

use crate::cores::{self, CoreCheck, CoreLanguage, LanguageCore};
use crate::syntax::{self, Program};
use crate::{BuildOutput, Package, Report, Verdict};

/// Etap pipeline'u silnika.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Parse,
    Check,
    Emit,
    Build,
    Run,
    Guard,
}

impl Stage {
    pub fn label(&self) -> &'static str {
        match self {
            Stage::Parse => "parse",
            Stage::Check => "check",
            Stage::Emit => "emit",
            Stage::Build => "build",
            Stage::Run => "run",
            Stage::Guard => "guard",
        }
    }
}

/// Zdarzenie silnika dla hooków osadzania.
#[derive(Debug, Clone)]
pub struct EngineEvent {
    pub stage: Stage,
    pub ok: bool,
    pub detail: String,
}

/// Raport jednego etapu pipeline'u.
#[derive(Debug, Clone)]
pub struct StageReport {
    pub stage: Stage,
    pub ok: bool,
    pub detail: String,
}

/// Raport pipeline'u parse -> check -> emit dla źródła.
#[derive(Debug, Clone)]
pub struct PipelineReport {
    pub stages: Vec<StageReport>,
    pub program: Option<Program>,
    pub output: Option<String>,
}

impl PipelineReport {
    pub fn ok(&self) -> bool {
        self.stages.iter().all(|s| s.ok)
    }
}

/// Wynik self-testu jednego rdzenia (`cx80 engine test`).
#[derive(Debug, Clone)]
pub struct CoreTestResult {
    pub label: &'static str,
    pub language: CoreLanguage,
    pub parse_ok: bool,
    /// Emit do pozostałych 10 rdzeni + reparse: ile przeszło.
    pub emit_reparse_ok: usize,
    pub emit_reparse_total: usize,
    pub failures: Vec<String>,
    /// Program dowodowy rdzenia zbudowany i uruchomiony: stdout.
    pub proof_stdout: Option<String>,
    pub proof_ok: bool,
}

impl CoreTestResult {
    pub fn ok(&self) -> bool {
        self.parse_ok
            && self.emit_reparse_ok == self.emit_reparse_total
            && self.proof_ok
            && self.failures.is_empty()
    }
}

/// Raport self-testu silnika: wszystkie rdzenie.
#[derive(Debug, Clone)]
pub struct EngineTestReport {
    pub cores: Vec<CoreTestResult>,
}

impl EngineTestReport {
    pub fn ok(&self) -> bool {
        self.cores.len() == 11 && self.cores.iter().all(|c| c.ok())
    }

    pub fn to_text(&self) -> String {
        let mut s = String::new();
        s.push_str(&format!(
            "CX80 silnik: self-test {} rdzeni\n",
            self.cores.len()
        ));
        for core in &self.cores {
            s.push_str(&format!(
                "  {:8} parse {} | emit+reparse {}/{} | dowód 42 {} {}\n",
                core.label,
                if core.parse_ok { "OK" } else { "FAIL" },
                core.emit_reparse_ok,
                core.emit_reparse_total,
                if core.proof_ok { "OK" } else { "FAIL" },
                if core.ok() { "" } else { "<-- FAIL" },
            ));
            for failure in &core.failures {
                s.push_str(&format!("    {failure}\n"));
            }
        }
        s.push_str(&format!(
            "werdykt silnika: {}\n",
            if self.ok() { "OK" } else { "FAIL" }
        ));
        s
    }

    pub fn to_json(&self) -> String {
        let mut s = String::from("{\n  \"engine\": \"cx80\",\n  \"cores\": [");
        for (i, core) in self.cores.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!(
                "\n    {{\"core\": \"{}\", \"parse_ok\": {}, \"emit_reparse_ok\": {}, \"emit_reparse_total\": {}, \"proof_ok\": {}, \"ok\": {}}}",
                core.label,
                core.parse_ok,
                core.emit_reparse_ok,
                core.emit_reparse_total,
                core.proof_ok,
                core.ok()
            ));
        }
        s.push_str(&format!("\n  ],\n  \"ok\": {}\n}}\n", self.ok()));
        s
    }
}

type Hook = Box<dyn Fn(&EngineEvent) + Send + Sync>;

/// Silnik CX80 z rejestrem 11 rdzeni języków.
pub struct Engine {
    cores: Vec<&'static dyn LanguageCore>,
    hooks: Vec<Hook>,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Self {
        Engine {
            cores: cores::all_cores(),
            hooks: Vec::new(),
        }
    }

    /// Hook zdarzeń etapów i werdyktu strażnika (osadzanie).
    pub fn on_event<F>(&mut self, hook: F)
    where
        F: Fn(&EngineEvent) + Send + Sync + 'static,
    {
        self.hooks.push(Box::new(hook));
    }

    fn emit_event(&self, stage: Stage, ok: bool, detail: impl Into<String>) {
        let event = EngineEvent {
            stage,
            ok,
            detail: detail.into(),
        };
        for hook in &self.hooks {
            hook(&event);
        }
    }

    /// Rejestr silnika: 11 rdzeni.
    pub fn cores(&self) -> &[&'static dyn LanguageCore] {
        &self.cores
    }

    pub fn core(&self, language: CoreLanguage) -> &'static dyn LanguageCore {
        cores::core_for_language(language)
    }

    pub fn core_named(&self, name: &str) -> Option<&'static dyn LanguageCore> {
        cores::core_for_name(name)
    }

    /// Wykrywanie składni źródła: scoring rdzeni malejąco.
    pub fn detect(&self, source: &str) -> Vec<(&'static dyn LanguageCore, i32)> {
        cores::detect_cores(source)
    }

    /// Parsuje składnię pomieszaną (wszystkie rdzenie naraz, jedna
    /// przestrzeń nazw) do wspólnego AST/IR.
    pub fn parse_mixed(&self, source: &str, src_name: &str) -> Result<Program, String> {
        let result = syntax::parse_program(source, src_name, None).and_then(|mut program| {
            syntax::resolve_and_validate(&mut program)?;
            Ok(program)
        });
        self.emit_event(
            Stage::Parse,
            result.is_ok(),
            match &result {
                Ok(p) => format!(
                    "parse pomieszany {src_name}: {} funkcji, {} instrukcji",
                    p.functions.len(),
                    p.body.len()
                ),
                Err(e) => format!("parse pomieszany {src_name}: {e}"),
            },
        );
        result
    }

    /// Parsuje fragment składni jednego rdzenia do wspólnego AST/IR.
    pub fn parse_as(
        &self,
        language: CoreLanguage,
        source: &str,
        src_name: &str,
    ) -> Result<Program, String> {
        let core = self.core(language);
        let result = core.parse(source, src_name);
        self.emit_event(
            Stage::Parse,
            result.is_ok(),
            format!("parse rdzeń {} {src_name}", core.label()),
        );
        result
    }

    /// Check fragmentu jednym rdzeniem (bez wykonywania kodu).
    pub fn check_as(&self, language: CoreLanguage, source: &str, src_name: &str) -> CoreCheck {
        let check = self.core(language).check(source, src_name);
        self.emit_event(
            Stage::Check,
            check.ok,
            format!(
                "check rdzeń {} {src_name}: {}",
                check.label,
                if check.ok { "OK" } else { "FAIL" }
            ),
        );
        check
    }

    /// Emituje wspólne AST czystą składnią rdzenia docelowego.
    pub fn emit(&self, language: CoreLanguage, program: &Program) -> Result<String, String> {
        let core = self.core(language);
        let result = core.emit(program);
        self.emit_event(
            Stage::Emit,
            result.is_ok(),
            format!("emit rdzeń {}", core.label()),
        );
        result
    }

    /// Tłumaczenie rdzeń -> wspólne IR -> rdzeń.
    pub fn translate(
        &self,
        from: CoreLanguage,
        to: CoreLanguage,
        source: &str,
    ) -> Result<String, String> {
        let program = self.parse_as(from, source, "translate")?;
        self.emit(to, &program)
    }

    /// Pipeline źródła: parse (pomieszany) -> check (kontrolne
    /// tłumaczenie na Rust) -> emit do języka docelowego, z raportem
    /// etapów i hookami. Bez celu emit jest pomijany.
    pub fn pipeline(&self, source: &str, target: Option<CoreLanguage>) -> PipelineReport {
        let mut stages: Vec<StageReport> = Vec::new();
        let program = match self.parse_mixed(source, "pipeline.cx80") {
            Ok(program) => {
                stages.push(StageReport {
                    stage: Stage::Parse,
                    ok: true,
                    detail: format!(
                        "{} funkcji, {} instrukcji, składnie: {}",
                        program.functions.len(),
                        program.body.len(),
                        syntax::syntax_summary(&program.map)
                            .iter()
                            .map(|(o, n)| format!("{o} x{n}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                });
                program
            }
            Err(e) => {
                stages.push(StageReport {
                    stage: Stage::Parse,
                    ok: false,
                    detail: e,
                });
                return PipelineReport {
                    stages,
                    program: None,
                    output: None,
                };
            }
        };
        let canonical = syntax::to_canonical_python(&program);
        let check_result = translations::translate(&canonical, Language::Python, Language::Rust);
        let check_ok = check_result.is_ok();
        stages.push(StageReport {
            stage: Stage::Check,
            ok: check_ok,
            detail: match &check_result {
                Ok(_) => "wspólne IR tłumaczy się na Rust przez Translations".to_string(),
                Err(e) => format!("IR poza podzbiorem: {e}"),
            },
        });
        self.emit_event(Stage::Check, check_ok, "pipeline check");
        if !check_ok {
            return PipelineReport {
                stages,
                program: Some(program),
                output: None,
            };
        }
        let output = match target {
            Some(language) => match self.emit(language, &program) {
                Ok(text) => {
                    stages.push(StageReport {
                        stage: Stage::Emit,
                        ok: true,
                        detail: format!("emit rdzeń {}", self.core(language).label()),
                    });
                    Some(text)
                }
                Err(e) => {
                    stages.push(StageReport {
                        stage: Stage::Emit,
                        ok: false,
                        detail: e,
                    });
                    None
                }
            },
            None => None,
        };
        PipelineReport {
            stages,
            program: Some(program),
            output,
        }
    }

    /// Wczytuje pakiet CX80 (katalog Cx80.rdza albo plik .cx80).
    pub fn load_package(&self, path: &Path) -> Result<Package, String> {
        crate::load_package(path)
    }

    /// Check pakietu przez strażnika zlom-ai (jak dotychczas);
    /// werdykt idzie też do hooków silnika.
    pub fn check_package(&self, path: &Path, require_ai: bool) -> Report {
        let report = crate::check_package(path, require_ai);
        self.emit_event(
            Stage::Guard,
            report.verdict != Verdict::Block,
            format!(
                "strażnik zlom-ai: {} {}",
                report.package,
                report.verdict.label()
            ),
        );
        report
    }

    pub fn check_loaded(&self, pkg: &Package, require_ai: bool) -> Report {
        let report = crate::check_loaded(pkg, require_ai);
        self.emit_event(
            Stage::Guard,
            report.verdict != Verdict::Block,
            format!(
                "strażnik zlom-ai: {} {}",
                report.package,
                report.verdict.label()
            ),
        );
        report
    }

    /// Emit całego pakietu składnią rdzenia docelowego.
    pub fn emit_package(&self, pkg: &Package, target: CoreLanguage) -> Result<String, String> {
        let program = pkg.program()?;
        let body = self.emit(target, program)?;
        // nagłówek pakietu zamiast generycznego nagłówka rdzenia
        let comment = match target {
            CoreLanguage::Python | CoreLanguage::Ruby | CoreLanguage::Mould => "#",
            _ => "//",
        };
        if target == CoreLanguage::Php {
            // <?php musi zostać pierwszą linią pliku
            let mut lines = body.lines();
            let first = lines.next().unwrap_or("<?php");
            let rest = lines.skip(1).collect::<Vec<_>>().join("\n");
            return Ok(format!(
                "{first}\n// CX80 emit: program '{}' przetłumaczony z pomieszanej składni x11 na php (silnik, rdzeń php)\n{rest}\n",
                pkg.name
            ));
        }
        let stripped = body.lines().skip(1).collect::<Vec<_>>().join("\n");
        Ok(format!(
            "{comment} CX80 emit: program '{}' przetłumaczony z pomieszanej składni x11 na {} (silnik, rdzeń {})\n{stripped}\n",
            pkg.name,
            crate::lang_label(target),
            self.core(target).label()
        ))
    }

    /// Build pakietu: jeden binarny program przez silnik.
    pub fn build_package(
        &self,
        pkg: &Package,
        out_dir: Option<&Path>,
    ) -> Result<BuildOutput, String> {
        let result = crate::build_package(pkg, out_dir);
        self.emit_event(
            Stage::Build,
            result.is_ok(),
            format!("build pakietu {}", pkg.name),
        );
        result
    }

    pub fn run_binary(&self, binary: &Path, args: &[String]) -> Result<i32, String> {
        let result = crate::run_binary(binary, args);
        self.emit_event(
            Stage::Run,
            matches!(result, Ok(0)),
            format!("run {}", binary.display()),
        );
        result
    }

    /// Self-test silnika: każdy rdzeń parsuje swój snippet, emituje
    /// do pozostałych 10 rdzeni i reparse'uje emit (110 kierunków),
    /// a program
    /// dowodowy każdego rdzenia po zbudowaniu wypisuje 42.
    pub fn self_test(&self) -> EngineTestReport {
        let mut results: Vec<CoreTestResult> = Vec::new();
        for core in self.cores() {
            let mut failures: Vec<String> = Vec::new();
            let parsed = core.parse(core.snippet(), "snippet");
            let parse_ok = parsed.is_ok();
            if let Err(e) = &parsed {
                failures.push(format!("parse snippetu: {e}"));
            }
            let mut emit_reparse_ok = 0usize;
            let mut emit_reparse_total = 0usize;
            if let Ok(program) = &parsed {
                for target in self.cores() {
                    if target.label() == core.label() {
                        continue;
                    }
                    emit_reparse_total += 1;
                    match target.emit(program) {
                        Ok(text) => match target.parse(&text, "emit") {
                            Ok(_) => emit_reparse_ok += 1,
                            Err(e) => failures.push(format!(
                                "emit {} -> {} reparse: {e}",
                                core.label(),
                                target.label()
                            )),
                        },
                        Err(e) => failures.push(format!(
                            "emit {} -> {}: {e}",
                            core.label(),
                            target.label()
                        )),
                    }
                }
            }
            let (proof_stdout, proof_ok) = match self.build_and_run_source(
                &format!("cx80-dowod-{}", core.label()),
                core.snippet(),
                Some(core.language()),
            ) {
                Ok(stdout) => {
                    let ok = stdout.lines().any(|l| l.trim() == "42");
                    if !ok {
                        failures.push(format!(
                            "program dowodowy {} nie wypisał 42: {stdout:?}",
                            core.label()
                        ));
                    }
                    (Some(stdout), ok)
                }
                Err(e) => {
                    failures.push(format!("program dowodowy {}: {e}", core.label()));
                    (None, false)
                }
            };
            results.push(CoreTestResult {
                label: core.label(),
                language: core.language(),
                parse_ok,
                emit_reparse_ok,
                emit_reparse_total,
                failures,
                proof_stdout,
                proof_ok,
            });
        }
        let report = EngineTestReport { cores: results };
        self.emit_event(
            Stage::Check,
            report.ok(),
            format!("self-test silnika: {} rdzeni", report.cores.len()),
        );
        report
    }

    /// Buduje źródło (pomieszane albo jednego rdzenia) do binarki
    /// w katalogu tymczasowym i uruchamia; zwraca stdout.
    pub fn build_and_run_source(
        &self,
        name: &str,
        source: &str,
        language: Option<CoreLanguage>,
    ) -> Result<String, String> {
        let program = match language {
            Some(lang) => self.parse_as(lang, source, "dowod")?,
            None => self.parse_mixed(source, "dowod.cx80")?,
        };
        let dir = std::env::temp_dir().join(format!(
            "cx80-engine-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let result = (|| {
            let pkg = Package {
                name: name.to_string(),
                version: crate::VERSION.to_string(),
                capabilities: Vec::new(),
                guard_ai: crate::GuardAi::Optional,
                strict: false,
                modules: vec![crate::Module {
                    name: name.to_string(),
                    language,
                    label: language
                        .map(|l| self.core(l).label().to_string())
                        .unwrap_or_else(|| "cx80".to_string()),
                    file: None,
                    source: source.to_string(),
                }],
                root: dir.clone(),
                mixed_file: None,
                program: Ok(program),
            };
            let built = self.build_package(&pkg, Some(&dir.join("build")))?;
            let output = std::process::Command::new(&built.binary)
                .stdin(std::process::Stdio::null())
                .output()
                .map_err(|e| format!("run {}: {e}", built.binary.display()))?;
            if !output.status.success() {
                return Err(format!(
                    "program dowodowy wyszedł z kodem {:?}: {}",
                    output.status.code(),
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        })();
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    /// Katalog buildów silnika (informacyjnie dla CLI/docs).
    pub fn build_dir_for(&self, pkg: &Package) -> PathBuf {
        pkg.root.join("build")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn engine_registry_and_translate_all_directions() {
        let engine = Engine::new();
        assert_eq!(engine.cores().len(), 11);
        let mut ok = 0;
        for from in engine.cores() {
            for to in engine.cores() {
                if from.label() == to.label() {
                    continue;
                }
                let text = engine
                    .translate(from.language(), to.language(), from.snippet())
                    .unwrap_or_else(|e| {
                        panic!("translate {} -> {}: {e}", from.label(), to.label())
                    });
                engine
                    .parse_as(to.language(), &text, "emit")
                    .unwrap_or_else(|e| {
                        panic!("reparse {} -> {}: {e}\n{text}", from.label(), to.label())
                    });
                ok += 1;
            }
        }
        assert_eq!(ok, 110);
    }

    #[test]
    fn engine_mixed_pipeline_and_hooks() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let mut engine = Engine::new();
        engine.on_event(move |event| {
            sink.lock()
                .unwrap()
                .push(format!("{}:{}", event.stage.label(), event.ok));
        });
        let report = engine.pipeline(crate::PRZYKLAD_CX80, Some(CoreLanguage::Python));
        assert!(report.ok(), "{:?}", report.stages);
        assert!(report.output.unwrap().contains("dodaj"));
        let seen = events.lock().unwrap().clone();
        assert!(seen.iter().any(|e| e.starts_with("parse:")), "{seen:?}");
        assert!(seen.iter().any(|e| e.starts_with("check:")), "{seen:?}");
        assert!(seen.iter().any(|e| e.starts_with("emit:")), "{seen:?}");
    }

    #[test]
    fn engine_detect_and_core_named() {
        let engine = Engine::new();
        assert_eq!(engine.core_named("js").unwrap().label(), "node");
        assert_eq!(engine.core_named("c++").unwrap().label(), "cpp");
        let detected = engine.detect("console.log(42)\n");
        assert_eq!(detected[0].0.label(), "node");
    }
}
