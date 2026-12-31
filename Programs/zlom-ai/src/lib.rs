//! ZLOM-AI — offline'owy, lokalny asystent środowiska ZLOM.
//!
//! Rdzeń Rust: lokalna baza wiedzy i reguły (PL/EN), `ask`/`chat`,
//! `explain command`, `suggest`, `doctor`, historia lokalna 0600.
//! Domyślnie zero sieci i zero telemetrii. Sieć pojawia się tylko,
//! gdy użytkownik jawnie skonfiguruje ollamę — i wtedy wyłącznie
//! loopback (127.0.0.1 / localhost / ::1), walidowane przed połączeniem.
//! Opcjonalny lokalny plik modelu jest walidowany i raportowany przez
//! `doctor`; silnik inferencji nie jest wbudowany (zero zależności),
//! więc plik modelu obsługuje lokalna ollama, nie ten program.
//!
//! Rdzeń MOULD obok (`mould_core`, wzorzec swapsrv): parser/kompilator
//! języka MOULD + Translations, komenda `zlom-ai mould check|info|emit|run`.

pub mod audit;
pub mod auditd;
pub mod clamav;
pub mod config;
pub mod doctor;
pub mod explain;
pub mod fixer;
pub mod history;
pub mod knowledge;
pub mod learning;
pub mod meth;
pub mod mould_core;
pub mod ollama;
pub mod opendkim;
pub mod suggest;
pub mod swapsrv_autostart;
pub mod tester;
pub mod wazuh;

pub use config::{
    check_model_file, default_history_path, validate_ollama_url, Config, Lang, ModelInfo,
    OllamaEndpoint,
};
pub use doctor::{doctor, format_doctor, Check, Status};
pub use explain::{explain_command, Explanation};
pub use history::HistoryEntry;
pub use knowledge::{ask, entries, load_knowledge_file, normalize, Answer, ExtraEntry, Source};
pub use suggest::suggest;
