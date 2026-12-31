//! Stan powłoki: zmienne (skalarne i tablice), funkcje, aliasy, historia,
//! zadania w tle, parametry pozycyjne, ramki wywołań (local), przepływ
//! sterowania (break/continue/return) i migawki stanu dla podpowłok.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::parser::CommandNode;
use crate::sys::{self, WaitEvent};

/// Stan zadania (job control): działa, zatrzymane (Ctrl-Z / SIGSTOP),
/// zakończone z kodem. Przejścia: Running -> Stopped -> Running (bg/fg),
/// Running/Stopped -> Done.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JobState {
    Running,
    Stopped(i32),
    Done(i32),
}

impl JobState {
    pub fn label(&self) -> String {
        match self {
            JobState::Running => "Running".to_string(),
            JobState::Stopped(sig) => format!("Stopped (sygnał {sig})"),
            JobState::Done(code) => format!("Done ({code})"),
        }
    }
}

pub struct Job {
    pub id: usize,
    /// Pid lidera grupy procesów zadania (dla potoku: pierwszy element).
    pub pid: u32,
    /// Grupa procesów zadania; sygnały %id idą do całej grupy (-pgid),
    /// gdy pgid różni się od grupy powłoki.
    pub pgid: i32,
    /// Wszystkie pidy potoku w kolejności; status zadania to status
    /// ostatniego elementu.
    pub pids: Vec<u32>,
    /// Pidy, na które jeszcze nie odebrano zakończenia waitpid-em.
    pub remaining: Vec<u32>,
    pub command: String,
    pub state: JobState,
    /// Czy powiadomienie o bieżącym stanie już pokazano (przed promptem).
    pub notified: bool,
    /// Status ostatniego elementu, gdy już znany.
    pub last_status: Option<i32>,
}

impl Job {
    /// Cel kill dla %id: cała grupa, jeśli zadanie ma własną.
    pub fn signal_target(&self, shell_pgid: i32) -> i32 {
        if self.pgid > 0 && self.pgid != shell_pgid {
            -self.pgid
        } else {
            self.pid as i32
        }
    }
}

/// Tablica powłoki: rzadka mapa indeks -> wartość (`arr[5]=x` bez 0..4).
pub type Array = BTreeMap<usize, String>;

/// Tablica asocjacyjna (`declare -A`): klucz tekstowy -> wartość.
/// BTreeMap = deterministyczna kolejność kluczy przy `${map[@]}` /
/// `${!map[@]}` (bash kolejności nie gwarantuje).
pub type Assoc = BTreeMap<String, String>;

/// Zapisany stan zmiennej, do przywrócenia po `local`/przypisaniu tymczasowym.
#[derive(Clone, Default)]
pub struct SavedVar {
    pub scalar: Option<String>,
    pub array: Option<Array>,
    pub assoc: Option<Assoc>,
    /// Cel namerefa (`declare -n ref=cel`), jeśli zmienna nim jest.
    pub nameref: Option<String>,
    pub exported: bool,
    pub readonly: bool,
}

/// Ramka wywołania funkcji albo `source` z argumentami.
/// Lokalne zmienne żyją w globalnych mapach (zakres dynamiczny jak w bashu),
/// a ramka pamięta wartości sprzed deklaracji `local`, żeby je przywrócić.
pub struct Frame {
    pub positional: Vec<String>,
    pub locals: BTreeMap<String, SavedVar>,
    /// Czy ramka jest funkcją (wtedy działa `local` i `return`),
    /// czy tylko `source` z argumentami (działa `return`, nie `local`).
    pub is_function: bool,
    pub name: String,
}

/// Przepływ sterowania ustawiany przez break/continue/return.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Flow {
    None,
    Break(usize),
    Continue(usize),
    Return(i32),
}

/// Akcja trapa dla sygnału (klucz w `Shell::traps`: numer sygnału,
/// 0 = EXIT, -1 = ERR).
#[derive(Debug, Clone, PartialEq)]
pub enum TrapAction {
    /// `trap 'komenda' SYGNAŁ` — wykonać komendę po sygnale.
    Command(String),
    /// `trap '' SYGNAŁ` — sygnał ignorowany (też w podpowłokach
    /// i procesach potomnych, jak w bashu).
    Ignore,
    /// Trap odziedziczony po wejściu do podpowłoki: bash resetuje go
    /// do zachowania domyślnego (sygnał działa domyślnie, EXIT nie
    /// wykonuje się), ale `trap` nadal go pokazuje na liście.
    Inherited(String),
}

pub const TRAP_EXIT: i32 = 0;
pub const TRAP_ERR: i32 = -1;

pub struct Shell {
    pub vars: BTreeMap<String, String>,
    pub arrays: BTreeMap<String, Array>,
    /// Tablice asocjacyjne `declare -A nazwa`.
    pub assoc: BTreeMap<String, Assoc>,
    /// Namerefy `declare -n ref=cel` (cel: nazwa albo nazwa[indeks/klucz]).
    pub namerefs: BTreeMap<String, String>,
    /// Aktywne coproce: nazwa -> (pid, fd do czytania, fd do pisania).
    /// Fd są otwarte w procesie powłoki; `${NAZWA[0]}`/`${NAZWA[1]}`
    /// to te same numery w tablicy NAZWA, a `NAZWA_PID` to pid.
    pub coprocs: BTreeMap<String, (u32, i32, i32)>,
    pub exported: BTreeSet<String>,
    pub readonly: BTreeSet<String>,
    pub aliases: BTreeMap<String, String>,
    pub functions: BTreeMap<String, Rc<CommandNode>>,
    pub history: Vec<String>,
    pub jobs: Vec<Job>,
    pub last_status: i32,
    pub should_exit: Option<i32>,
    pub interactive: bool,
    /// `$0` — nazwa skryptu / powłoki.
    pub arg0: String,
    /// Parametry pozycyjne poziomu skryptu (`$1`... poza funkcją).
    pub positional: Vec<String>,
    pub frames: Vec<Frame>,
    pub flow: Flow,
    /// Głębokość pętli (dla break/continue) i warunków (dla `set -e`).
    pub loop_depth: usize,
    pub condition_depth: usize,
    /// Błąd ekspansji (np. dzielenie przez zero w $(( )), `${x:?}`).
    /// Ekspansja nie zwraca Result, więc wykonawca sprawdza to pole.
    pub expand_error: Option<String>,
    /// Status ostatniego podstawienia komendy `$(...)` (dla `x=$(...)`).
    pub last_cmdsub_status: Option<i32>,
    pub last_bg_pid: Option<u32>,
    pub dir_stack: Vec<String>,
    pub xtrace: bool,
    pub errexit: bool,
    pub nounset: bool,
    pub pipefail: bool,
    /// Otwarte fd podstawień procesów <(...) / >(...), zamykane po komendzie.
    pub procsub_fds: Vec<i32>,
    /// Job control aktywne (interaktywny terminal): własne grupy
    /// procesów dla zadań pierwszoplanowych i tcsetpgrp.
    pub job_control: bool,
    pub shell_pgid: i32,
    /// ZLOM_UNSAFE=1 / --unsafe: wyłącz strażnika destrukcyjnych komend.
    pub unsafe_mode: bool,
    /// ZLOM_STRICT=1: strażnik odmawia też w trybie nieinteraktywnym.
    pub strict_mode: bool,
    /// Trapy: numer sygnału -> akcja (0 = EXIT, -1 = ERR).
    pub traps: BTreeMap<i32, TrapAction>,
    /// Strażnik rekurencji: treść trapa nie wywołuje kolejnego trapa.
    pub in_trap: bool,
    /// Głębokość podpowłok w tym samym procesie (`(...)`, `$(...)`,
    /// element potoku). Sygnał z trapem zresetowanym w podpowłoce
    /// kończy tylko ją (status 128+sygnał), nie całą powłokę.
    pub subshell_depth: usize,
    /// Pid powłoki głównej (`$$` — w podpowłokach i zadaniach w tle
    /// bash pokazuje pid rodzica, nie podpowłoki).
    pub pid: i32,
    /// Sygnał wysłany przez `kill $BASHPID` do bieżącej podpowłoki
    /// (emulacja w tym samym procesie): tylko taki sygnał z trapem
    /// zresetowanym kończy podpowłokę; sygnał do procesu głównego
    /// czeka na trap rodzica.
    pub subshell_signal: Option<i32>,
    /// Bieżąca grupa procesów potoku pierwszoplanowego/tła (0 = brak).
    pub pipeline_pgid: i32,
    pub pipeline_depth: usize,
    pub pipeline_background: bool,
    /// Głębokość dynamicznego rozwijania aliasu (ochrona przed cyklem).
    pub alias_depth: usize,
    /// Zagnieżdżenie `source` (cykl a->b->a nie może zabić stosu).
    pub source_depth: usize,
    /// Zagnieżdżenie podstawiania komend `$(...)`.
    pub cmdsub_depth: usize,
    /// Bieżący segment miał błąd składni: `run_source` przerywa
    /// dalsze segmenty tego źródła (jak bash nieinteraktywny).
    /// Zagnieżdżone `run_source` (eval/trap/cmdsub) zapisuje i
    /// przywraca flagę, więc błąd w środku nie zabija zewnętrznego.
    pub syntax_error: bool,
    /// Start powłoki / ostatnie przypisanie SECONDS (dynamiczna $SECONDS).
    pub started: std::time::Instant,
    pub seconds_base: i64,
    /// Stan generatora $RANDOM (xorshift64; przypisanie = ziarno).
    pub random_state: u64,
    /// Linia bieżącego segmentu źródła (dynamiczna $LINENO; wewnątrz
    /// funkcji to linia wywołania segmentu, nie definicji — limit).
    pub current_line: usize,
    next_job_id: usize,
}

impl Shell {
    pub fn new(interactive: bool) -> Self {
        let mut shell = Shell {
            vars: BTreeMap::new(),
            arrays: BTreeMap::new(),
            assoc: BTreeMap::new(),
            namerefs: BTreeMap::new(),
            coprocs: BTreeMap::new(),
            exported: BTreeSet::new(),
            readonly: BTreeSet::new(),
            aliases: BTreeMap::new(),
            functions: BTreeMap::new(),
            history: Vec::new(),
            jobs: Vec::new(),
            last_status: 0,
            should_exit: None,
            interactive,
            arg0: "zlom".to_string(),
            positional: Vec::new(),
            frames: Vec::new(),
            flow: Flow::None,
            loop_depth: 0,
            condition_depth: 0,
            expand_error: None,
            last_cmdsub_status: None,
            last_bg_pid: None,
            dir_stack: Vec::new(),
            xtrace: false,
            errexit: false,
            nounset: false,
            pipefail: false,
            procsub_fds: Vec::new(),
            job_control: false,
            shell_pgid: sys::getpgrp(),
            unsafe_mode: false,
            strict_mode: false,
            traps: BTreeMap::new(),
            in_trap: false,
            subshell_depth: 0,
            pid: sys::getpid(),
            subshell_signal: None,
            pipeline_pgid: 0,
            pipeline_depth: 0,
            pipeline_background: false,
            alias_depth: 0,
            source_depth: 0,
            cmdsub_depth: 0,
            syntax_error: false,
            started: std::time::Instant::now(),
            seconds_base: 0,
            random_state: {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos() as u64)
                    .unwrap_or(0x9E37_79B9_7F4A_7C15);
                (nanos ^ ((sys::getpid() as u64) << 32) ^ 0x2545_F491_4F6C_DD1D) | 1
            },
            current_line: 1,
            next_job_id: 1,
        };
        // Środowisko procesu staje się wyeksportowanymi zmiennymi powłoki.
        // vars_os + lossy: nie-UTF8 środowisko nie może panikować.
        for (key, value) in std::env::vars_os() {
            let key = key.to_string_lossy().into_owned();
            let value = value.to_string_lossy().into_owned();
            shell.exported.insert(key.clone());
            shell.vars.insert(key, value);
        }
        if let Ok(cwd) = std::env::current_dir() {
            shell.set_var("PWD", &cwd.to_string_lossy(), true);
        }
        // Windows nie ustawia HOME (jest USERPROFILE): uzupełnij
        // HOME z warstwy os, żeby ~/.zlomrc, historia, config
        // i ekspansja ~ działały tak samo jak na unixie.
        if shell.get_var("HOME").is_none() {
            if let Some(home) = crate::os::home_dir() {
                shell.set_var("HOME", &home.to_string_lossy(), true);
            }
        }
        let bashpid = shell.pid.to_string();
        shell.set_var("BASHPID", &bashpid, false);
        // Zmienne jak w bashu: UID/EUID/PPID tylko do odczytu,
        // HOSTNAME ze środowiska albo gethostname, ZLOM_VERSION.
        shell.vars.insert("UID".into(), sys::getuid().to_string());
        shell.vars.insert("EUID".into(), sys::geteuid().to_string());
        shell.vars.insert("PPID".into(), sys::getppid().to_string());
        for name in ["UID", "EUID", "PPID"] {
            shell.readonly.insert(name.to_string());
        }
        if shell.get_var("HOSTNAME").is_none() {
            let host = sys::hostname();
            if !host.is_empty() {
                shell.vars.insert("HOSTNAME".into(), host);
            }
        }
        shell
            .vars
            .insert("ZLOM_VERSION".into(), env!("CARGO_PKG_VERSION").to_string());
        shell.unsafe_mode = shell.get_var("ZLOM_UNSAFE") == Some("1");
        shell.strict_mode = shell.get_var("ZLOM_STRICT") == Some("1");
        shell
    }

    /// Rozwiązuje łańcuch namerefów: `ref` -> cel (sama nazwa, bez
    /// indeksu). Cykl (`a->b->a`) zwraca ostatnią nazwę przed powtórką,
    /// żeby odczyt/zapis nie zapętliły się; bash zgłasza wtedy błąd
    /// przy użyciu, my dajemy pustą wartość / zapis w to miejsce.
    pub fn resolve_name(&self, name: &str) -> String {
        let mut current = name.to_string();
        let mut seen: Vec<String> = vec![current.clone()];
        while let Some(target) = self.namerefs.get(&current) {
            let (target_name, _) = parse_nameref_target(target);
            if seen.contains(&target_name) {
                break;
            }
            seen.push(target_name.clone());
            current = target_name;
        }
        current
    }

    /// Czy łańcuch namerefów od `name` zapętla się (a->b->a).
    pub fn nameref_cycle(&self, name: &str) -> bool {
        let mut seen: Vec<String> = Vec::new();
        let mut current = name.to_string();
        while let Some(target) = self.namerefs.get(&current) {
            if seen.contains(&current) {
                return true;
            }
            seen.push(current.clone());
            current = parse_nameref_target(target).0;
        }
        false
    }

    /// Czy nazwa (po rozwiązaniu namerefa) jest tablicą asocjacyjną.
    pub fn is_assoc(&self, name: &str) -> bool {
        self.assoc.contains_key(&self.resolve_name(name))
    }

    /// Wartość skalarna: dla tablicy jest to element [0], jak w bashu;
    /// dla tablicy asocjacyjnej element o kluczu "0"; nameref czyta cel
    /// (też cel z indeksem, np. `declare -n ref=arr[1]`).
    pub fn get_var(&self, name: &str) -> Option<&str> {
        if self.nameref_cycle(name) {
            return None;
        }
        if let Some(target) = self.namerefs.get(name) {
            if target.is_empty() {
                return None;
            }
            let (target_name, subscript) = parse_nameref_target(target);
            if target_name == name {
                return None;
            }
            if let Some(subscript) = subscript {
                // Cel z indeksem: wartość trzymamy w osobnym miejscu,
                // więc zwracamy referencję do elementu celu.
                let resolved = self.resolve_name(&target_name);
                if let Some(map) = self.assoc.get(&resolved) {
                    return map.get(&subscript).map(|s| s.as_str());
                }
                if let Ok(index) = subscript.parse::<usize>() {
                    if let Some(array) = self.arrays.get(&resolved) {
                        return array.get(&index).map(|s| s.as_str());
                    }
                    if index == 0 {
                        return self.vars.get(&resolved).map(|s| s.as_str());
                    }
                }
                return None;
            }
            let resolved = self.resolve_name(name);
            if resolved == name {
                return None;
            }
            return self.get_var(&resolved);
        }
        if let Some(map) = self.assoc.get(name) {
            return map.get("0").map(|s| s.as_str());
        }
        if let Some(array) = self.arrays.get(name) {
            return array.get(&0).map(|s| s.as_str());
        }
        self.vars.get(name).map(|s| s.as_str())
    }

    pub fn is_set(&self, name: &str) -> bool {
        if self.nameref_cycle(name) {
            return false;
        }
        if self.namerefs.contains_key(name) {
            // Nameref jest ustawiony, gdy cel istnieje (jak `[[ -v ref ]]`
            // w bashu dla nieustawionego celu daje fałsz).
            let resolved = self.resolve_name(name);
            if resolved == name {
                return false;
            }
            return self.is_set(&resolved);
        }
        self.assoc.contains_key(name)
            || self.arrays.contains_key(name)
            || self.vars.contains_key(name)
            || matches!(
                name,
                "RANDOM" | "SECONDS" | "EPOCHSECONDS" | "EPOCHREALTIME" | "LINENO"
            )
            || (name == "FUNCNAME" && self.frames.iter().any(|f| f.is_function))
    }

    /// Dynamiczne zmienne jak w bashu: każdy odczyt liczy wartość
    /// od nowa. None = zwykła zmienna (czytaj z `vars`).
    /// Przypisanie: RANDOM = ziarno, SECONDS = baza; EPOCH*/LINENO
    /// przypisanie nie przykrywa (jak w bashu). FUNCNAME tylko
    /// wewnątrz funkcji (poza nią zwykła zmienna / pusta).
    pub fn dynamic_var(&mut self, name: &str) -> Option<String> {
        match name {
            "RANDOM" => {
                // xorshift64*, wynik 0..32767 jak bash (15 bitów).
                let mut x = self.random_state;
                x ^= x >> 12;
                x ^= x << 25;
                x ^= x >> 27;
                self.random_state = x;
                Some(((x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 49) & 0x7fff).to_string())
            }
            "SECONDS" => {
                Some((self.seconds_base + self.started.elapsed().as_secs() as i64).to_string())
            }
            "EPOCHSECONDS" => Some(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs().to_string())
                    .unwrap_or_else(|_| "0".into()),
            ),
            "EPOCHREALTIME" => Some(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| format!("{}.{:06}", d.as_secs(), d.subsec_micros()))
                    .unwrap_or_else(|_| "0.000000".into()),
            ),
            "LINENO" => Some(self.current_line.to_string()),
            "FUNCNAME" => self
                .frames
                .iter()
                .rev()
                .find(|f| f.is_function)
                .map(|f| f.name.clone()),
            _ => None,
        }
    }

    /// Ustawia zmienną skalarną. Jeśli istnieje tablica o tej nazwie,
    /// ustawia jej element [0] (reszta tablicy zostaje), jak w bashu;
    /// dla tablicy asocjacyjnej klucz "0". Zapis przez nameref trafia
    /// do celu.
    pub fn set_var(&mut self, name: &str, value: &str, export: bool) {
        if self.nameref_cycle(name) {
            return;
        }
        if let Some(target) = self.namerefs.get(name).cloned() {
            if target.is_empty() {
                return;
            }
            let (target_name, subscript) = parse_nameref_target(&target);
            if target_name == name {
                return;
            }
            match subscript {
                Some(subscript) => {
                    let resolved = self.resolve_name(&target_name);
                    if self.assoc.contains_key(&resolved) {
                        self.set_assoc_elem(&resolved, &subscript, value);
                    } else if let Ok(index) = subscript.parse::<usize>() {
                        self.set_array_elem(&resolved, index, value);
                    }
                }
                None => {
                    let resolved = self.resolve_name(name);
                    if resolved != name {
                        self.set_var(&resolved, value, export);
                    }
                }
            }
            if export {
                self.exported.insert(name.to_string());
            }
            return;
        }
        // Przypisanie do zmiennych dynamicznych: RANDOM ziarno,
        // SECONDS nowa baza. Wartość też ląduje w vars (widoczna
        // np. w `set`), ale odczyt zawsze liczy dynamic_var.
        match name {
            "RANDOM" => {
                if let Ok(seed) = value.trim().parse::<i64>() {
                    self.random_state =
                        ((seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x2545_F491) | 1;
                }
            }
            "SECONDS" => {
                if let Ok(base) = value.trim().parse::<i64>() {
                    self.seconds_base = base;
                    self.started = std::time::Instant::now();
                }
            }
            _ => {}
        }
        if let Some(map) = self.assoc.get_mut(name) {
            map.insert("0".to_string(), value.to_string());
        } else if let Some(array) = self.arrays.get_mut(name) {
            array.insert(0, value.to_string());
        } else {
            self.vars.insert(name.to_string(), value.to_string());
        }
        if export {
            self.exported.insert(name.to_string());
        }
    }

    pub fn set_array(&mut self, name: &str, values: Vec<String>) {
        if self.nameref_cycle(name) {
            return;
        }
        if self.namerefs.contains_key(name) {
            let resolved = self.resolve_name(name);
            if resolved != name {
                self.set_array(&resolved, values);
                return;
            }
        }
        self.vars.remove(name);
        self.assoc.remove(name);
        let array: Array = values.into_iter().enumerate().collect();
        self.arrays.insert(name.to_string(), array);
    }

    pub fn set_array_elem(&mut self, name: &str, index: usize, value: &str) {
        if self.nameref_cycle(name) {
            return;
        }
        if self.namerefs.contains_key(name) {
            let resolved = self.resolve_name(name);
            if resolved != name {
                self.set_array_elem(&resolved, index, value);
                return;
            }
        }
        // Skalar zamienia się w tablicę z elementem [0], jak w bashu.
        if !self.arrays.contains_key(name) {
            let mut array = Array::new();
            if let Some(old) = self.vars.remove(name) {
                array.insert(0, old);
            }
            self.arrays.insert(name.to_string(), array);
        }
        if let Some(array) = self.arrays.get_mut(name) {
            array.insert(index, value.to_string());
        }
    }

    /// Element tablicy asocjacyjnej; tworzy mapę, gdy jeszcze jej nie ma
    /// (wołający zwykle robi wcześniej `declare -A`).
    pub fn set_assoc_elem(&mut self, name: &str, key: &str, value: &str) {
        let resolved = self.resolve_name(name);
        self.vars.remove(&resolved);
        self.arrays.remove(&resolved);
        self.assoc
            .entry(resolved)
            .or_default()
            .insert(key.to_string(), value.to_string());
    }

    /// Usuwa zmienną we wszystkich postaciach (skalar/tablica/assoc/
    /// nameref). Uwaga: builtin `unset ref` bez `-n` usuwa CEL namerefa
    /// (obsługuje to cmd_unset), a `unset -n ref` sam nameref.
    pub fn unset_var(&mut self, name: &str) {
        self.vars.remove(name);
        self.arrays.remove(name);
        self.assoc.remove(name);
        self.namerefs.remove(name);
        self.exported.remove(name);
        self.readonly.remove(name);
    }

    pub fn save_var(&self, name: &str) -> SavedVar {
        SavedVar {
            scalar: self.vars.get(name).cloned(),
            array: self.arrays.get(name).cloned(),
            assoc: self.assoc.get(name).cloned(),
            nameref: self.namerefs.get(name).cloned(),
            exported: self.exported.contains(name),
            readonly: self.readonly.contains(name),
        }
    }

    pub fn restore_var(&mut self, name: &str, saved: SavedVar) {
        match saved.scalar {
            Some(value) => {
                self.vars.insert(name.to_string(), value);
            }
            None => {
                self.vars.remove(name);
            }
        }
        match saved.array {
            Some(array) => {
                self.arrays.insert(name.to_string(), array);
            }
            None => {
                self.arrays.remove(name);
            }
        }
        match saved.assoc {
            Some(map) => {
                self.assoc.insert(name.to_string(), map);
            }
            None => {
                self.assoc.remove(name);
            }
        }
        match saved.nameref {
            Some(target) => {
                self.namerefs.insert(name.to_string(), target);
            }
            None => {
                self.namerefs.remove(name);
            }
        }
        if saved.exported {
            self.exported.insert(name.to_string());
        } else {
            self.exported.remove(name);
        }
        if saved.readonly {
            self.readonly.insert(name.to_string());
        } else {
            self.readonly.remove(name);
        }
    }

    /// Środowisko dla procesu potomnego: tylko wyeksportowane zmienne
    /// skalarne (tablic nie da się wyeksportować, jak w bashu; nameref
    /// eksportuje wartość celu pod nazwą namerefa).
    pub fn child_env(&self) -> Vec<(String, String)> {
        self.exported
            .iter()
            .filter_map(|name| self.get_var(name).map(|v| (name.clone(), v.to_string())))
            .collect()
    }

    /// Bieżące parametry pozycyjne: ramki funkcji/source albo skryptu.
    pub fn positional(&self) -> &[String] {
        match self.frames.last() {
            Some(frame) => &frame.positional,
            None => &self.positional,
        }
    }

    pub fn positional_mut(&mut self) -> &mut Vec<String> {
        match self.frames.last_mut() {
            Some(frame) => &mut frame.positional,
            None => &mut self.positional,
        }
    }

    pub fn in_function(&self) -> bool {
        self.frames.iter().any(|f| f.is_function)
    }

    pub fn function_depth(&self) -> usize {
        self.frames.iter().filter(|f| f.is_function).count()
    }

    pub fn add_job(&mut self, pids: Vec<u32>, pgid: i32, command: String) -> usize {
        let id = self.next_job_id;
        self.next_job_id += 1;
        let pid = pids.first().copied().unwrap_or(0);
        self.last_bg_pid = Some(pid);
        self.jobs.push(Job {
            id,
            pid,
            pgid,
            remaining: pids.clone(),
            pids,
            command,
            state: JobState::Running,
            notified: true,
            last_status: None,
        });
        id
    }

    /// Zadanie zatrzymane na pierwszym planie (Ctrl-Z) wraca na listę.
    pub fn add_stopped_job(
        &mut self,
        pids: Vec<u32>,
        remaining: Vec<u32>,
        pgid: i32,
        command: String,
        signal: i32,
    ) -> usize {
        let id = self.add_job(pids, pgid, command);
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
            job.remaining = remaining;
            job.state = JobState::Stopped(signal);
            job.notified = true;
        }
        id
    }

    /// Odświeża stany zadań przez waitpid(WNOHANG|WUNTRACED|WCONTINUED).
    /// Zwraca powiadomienia o nowych stanach Stopped/Done (każde raz);
    /// zadania Done usuwa po powiadomieniu.
    pub fn poll_jobs(&mut self) -> Vec<String> {
        let lang = crate::i18n::language_from(self.get_var("ZLOM_LANG"), self.get_var("LANG"));
        let mut notes = Vec::new();
        for job in self.jobs.iter_mut() {
            if matches!(job.state, JobState::Done(_)) {
                continue;
            }
            let mut still: Vec<u32> = Vec::new();
            for pid in job.remaining.drain(..) {
                match sys::waitpid_event(pid, sys::WNOHANG | sys::WUNTRACED | sys::WCONTINUED) {
                    Some(WaitEvent::Exited(code)) => {
                        if job.pids.last() == Some(&pid) || job.last_status.is_none() {
                            job.last_status = Some(code);
                        }
                    }
                    Some(WaitEvent::Stopped(sig)) => {
                        if job.state != JobState::Stopped(sig) {
                            job.state = JobState::Stopped(sig);
                            job.notified = false;
                        }
                        still.push(pid);
                    }
                    Some(WaitEvent::Continued) => {
                        if matches!(job.state, JobState::Stopped(_)) {
                            job.state = JobState::Running;
                            job.notified = true;
                        }
                        still.push(pid);
                    }
                    Some(WaitEvent::Interrupted(_)) => {
                        // WNOHANG nie zwraca Interrupted; na wszelki wypadek
                        // zadanie nadal działa.
                        still.push(pid);
                    }
                    None => {
                        // Brak zdarzenia albo ECHILD (już odebrane):
                        // sprawdź, czy proces jeszcze istnieje.
                        if sys::kill(pid as i32, 0).is_err() {
                            if job.last_status.is_none() {
                                job.last_status = Some(127);
                            }
                        } else {
                            still.push(pid);
                        }
                    }
                }
            }
            job.remaining = still;
            if job.remaining.is_empty() {
                let code = job.last_status.unwrap_or(0);
                job.state = JobState::Done(code);
                job.notified = false;
            }
            if !job.notified {
                match job.state {
                    JobState::Done(code) => {
                        notes.push(crate::i18n::trf_lang(
                            lang,
                            "job_done",
                            &[&job.id.to_string(), &code.to_string(), &job.command],
                        ));
                        job.notified = true;
                    }
                    JobState::Stopped(sig) => {
                        notes.push(crate::i18n::trf_lang(
                            lang,
                            "job_stopped",
                            &[&job.id.to_string(), &sig.to_string(), &job.command],
                        ));
                        job.notified = true;
                    }
                    JobState::Running => {}
                }
            }
        }
        self.jobs
            .retain(|job| !matches!(job.state, JobState::Done(_)));
        notes
    }

    /// Powiadomienia przed promptem (Done/Stopped); zachowana nazwa API.
    pub fn reap_jobs(&mut self) -> Vec<String> {
        self.poll_jobs()
    }

    /// Migawka stanu dla podpowłoki: `$(...)`, `(...)`, element potoku.
    /// Zadania i historia nie wchodzą w migawkę (jak w bashu podpowłoka
    /// nie cofa zadań rodzica).
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            vars: self.vars.clone(),
            arrays: self.arrays.clone(),
            assoc: self.assoc.clone(),
            namerefs: self.namerefs.clone(),
            coprocs: self.coprocs.clone(),
            exported: self.exported.clone(),
            readonly: self.readonly.clone(),
            aliases: self.aliases.clone(),
            functions: self.functions.clone(),
            positional: self.positional.clone(),
            frames: self
                .frames
                .iter()
                .map(|f| Frame {
                    positional: f.positional.clone(),
                    locals: f.locals.clone(),
                    is_function: f.is_function,
                    name: f.name.clone(),
                })
                .collect(),
            flow: self.flow,
            loop_depth: self.loop_depth,
            condition_depth: self.condition_depth,
            last_status: self.last_status,
            cwd: std::env::current_dir().ok(),
            dir_stack: self.dir_stack.clone(),
            xtrace: self.xtrace,
            errexit: self.errexit,
            nounset: self.nounset,
            pipefail: self.pipefail,
            traps: self.traps.clone(),
            subshell_depth: self.subshell_depth,
            subshell_signal: self.subshell_signal,
        }
    }

    /// Wejście do podpowłoki wykonywanej w tym samym procesie
    /// (`(...)`, `$(...)`, element potoku) albo w dziecku po fork
    /// (zadanie w tle): trapy komend resetują się do zachowania
    /// domyślnego jak w bashu, ale zostają na liście `trap`
    /// (wariant Inherited); ignorowane (`trap ''`) zostają ignorowane.
    /// Dyspozycji systemowych nie ruszamy — handler dalej ustawia bit,
    /// a wykonawca emuluje zachowanie domyślne w obrębie podpowłoki.
    /// Dyspozycje sygnałów dla procesu potomnego (fork/pre_exec):
    /// sygnały z trapem wracają do zachowania domyślnego, ignorowane
    /// (`trap ''`) zostają ignorowane — jak w bashu. Wołać w dziecku.
    pub fn apply_child_signal_dispositions(&self) {
        sys::reset_child_signals();
        for (sig, action) in &self.traps {
            if *sig <= 0 {
                continue;
            }
            match action {
                TrapAction::Ignore => sys::ignore_signal(*sig),
                TrapAction::Command(_) | TrapAction::Inherited(_) => sys::default_signal(*sig),
            }
        }
    }

    pub fn begin_subshell(&mut self) {
        for action in self.traps.values_mut() {
            if let TrapAction::Command(command) = action {
                *action = TrapAction::Inherited(std::mem::take(command));
            }
        }
        self.subshell_depth += 1;
        self.subshell_signal = None;
        // $BASHPID podpowłoki w tym samym procesie: unikalny numer
        // spoza zakresu pidów procesu głównego; `kill $BASHPID`
        // rozpoznaje go builtin kill i emuluje sygnał do podpowłoki.
        // W dziecku po fork wołający nadpisuje go prawdziwym pidem.
        static NEXT_BASHPID: std::sync::atomic::AtomicI32 =
            std::sync::atomic::AtomicI32::new(1_000_000);
        let fake = NEXT_BASHPID.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.set_var("BASHPID", &fake.to_string(), false);
    }

    pub fn restore(&mut self, snap: Snapshot) {
        // Coproce utworzone w podpowłoce (migawka ich nie zna) zamykamy:
        // ich fd nie mają prawa przeżyć powrotu do rodzica. Coproce
        // istniejące przed migawką zostają otwarte.
        for (name, (pid, read_fd, write_fd)) in std::mem::take(&mut self.coprocs) {
            match snap.coprocs.get(&name) {
                Some(&(snap_pid, _, _)) if snap_pid == pid => {}
                _ => {
                    close_fd(read_fd);
                    close_fd(write_fd);
                }
            }
        }
        self.coprocs = snap.coprocs;
        self.vars = snap.vars;
        self.arrays = snap.arrays;
        self.assoc = snap.assoc;
        self.namerefs = snap.namerefs;
        self.exported = snap.exported;
        self.readonly = snap.readonly;
        self.aliases = snap.aliases;
        self.functions = snap.functions;
        self.positional = snap.positional;
        self.frames = snap.frames;
        self.flow = snap.flow;
        self.loop_depth = snap.loop_depth;
        self.condition_depth = snap.condition_depth;
        self.last_status = snap.last_status;
        self.dir_stack = snap.dir_stack;
        self.xtrace = snap.xtrace;
        self.errexit = snap.errexit;
        self.nounset = snap.nounset;
        self.pipefail = snap.pipefail;
        // Dyspozycje sygnałów wracają do stanu sprzed podpowłoki:
        // trap ustawiony/zdjęty w środku nie może wyciec do rodzica.
        let old_traps = std::mem::replace(&mut self.traps, snap.traps);
        for sig in old_traps.keys().chain(self.traps.keys()) {
            if *sig <= 0 {
                continue;
            }
            match self.traps.get(sig) {
                Some(TrapAction::Command(_)) | Some(TrapAction::Inherited(_)) => {
                    sys::install_trap_handler(*sig);
                }
                Some(TrapAction::Ignore) => sys::ignore_signal(*sig),
                None => {
                    sys::clear_trap_pending(*sig);
                    if self.interactive && sys::JOB_SIGNALS.contains(sig) {
                        sys::ignore_signal(*sig);
                    } else {
                        sys::default_signal(*sig);
                    }
                }
            }
        }
        self.subshell_depth = snap.subshell_depth;
        self.subshell_signal = snap.subshell_signal;
        self.should_exit = None;
        if let Some(cwd) = snap.cwd {
            let _ = std::env::set_current_dir(cwd);
        }
    }
}

pub struct Snapshot {
    vars: BTreeMap<String, String>,
    arrays: BTreeMap<String, Array>,
    assoc: BTreeMap<String, Assoc>,
    namerefs: BTreeMap<String, String>,
    coprocs: BTreeMap<String, (u32, i32, i32)>,
    exported: BTreeSet<String>,
    readonly: BTreeSet<String>,
    aliases: BTreeMap<String, String>,
    functions: BTreeMap<String, Rc<CommandNode>>,
    positional: Vec<String>,
    frames: Vec<Frame>,
    flow: Flow,
    loop_depth: usize,
    condition_depth: usize,
    last_status: i32,
    cwd: Option<std::path::PathBuf>,
    dir_stack: Vec<String>,
    xtrace: bool,
    errexit: bool,
    nounset: bool,
    pipefail: bool,
    traps: BTreeMap<i32, TrapAction>,
    subshell_depth: usize,
    subshell_signal: Option<i32>,
}

/// Cel namerefa: `nazwa` albo `nazwa[indeks/klucz]`.
pub fn parse_nameref_target(target: &str) -> (String, Option<String>) {
    if let Some(open) = target.find('[') {
        if target.ends_with(']') {
            return (
                target[..open].to_string(),
                Some(target[open + 1..target.len() - 1].to_string()),
            );
        }
    }
    (target.to_string(), None)
}

/// close(2) przez własne FFI (zamykanie fd coproca po podpowłoce).
fn close_fd(fd: i32) {
    #[cfg(unix)]
    unsafe {
        extern "C" {
            fn close(fd: i32) -> i32;
        }
        close(fd);
    }
    #[cfg(not(unix))]
    let _ = fd;
}
