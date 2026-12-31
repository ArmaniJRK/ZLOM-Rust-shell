//! Edytor linii REPL + dopełnianie Tab, napisane od zera
//! (bez rustyline — zero zależności). Tryb raw terminala przez
//! własne FFI termios (patrz `sys::TermiosGuard`).
//!
//! Czysta logika (stan edytora, dekodowanie klawiszy, dopełnianie)
//! jest oddzielona od IO i testowana jednostkowo; IO to tylko
//! czytanie bajtów ze stdin i przerysowywanie linii.
//!
//! Klawisze: strzałki, Home/End/Delete, Backspace, Ctrl-A/E/K/U/W/L,
//! historia góra/dół, Tab = dopełnianie (drugi Tab = lista kandydatów),
//! Ctrl-C anuluje linię (nie powłokę), Ctrl-D na pustej linii = EOF,
//! Ctrl-R = przeszukiwanie historii wstecz (reverse-i-search jak w bashu:
//! pisanie filtruje, Ctrl-R = starsze dopasowanie, Enter wykonuje,
//! Esc/Ctrl-G anuluje i wraca do oryginalnej linii, strzałki przyjmują
//! dopasowanie do edycji).
//!
//! Podpowiedzi jak w fishu: szary „duch” z historii za kursorem,
//! przyjmowany strzałką w prawo / End na końcu linii
//! (`ZLOM_NO_SUGGEST=1` wyłącza). Podświetlanie składni przy rysowaniu:
//! komenda zielona (istnieje) albo czerwona, napisy żółte, `$zmienne`
//! cyjan, operatory magenta; `ZLOM_THEME=atom` daje paletę Atom One Dark
//! (truecolor albo 256 kolorów; `ZLOM_NO_COLOR`/`NO_COLOR` wyłącza).
//! Szerokość znaków liczymy jako 1 na znak (znaki szerokie/łączące
//! mogą rozjechać kursor — uczciwy limit); sekwencje ANSI nie liczą się
//! do szerokości (patrz [`visible_width`]).
//!
//! Mysz i dotyk (SGR 1006, patrz `mouse.rs`; `ZLOM_MOUSE=0` albo
//! `ZLOM_NO_MOUSE=1` wyłącza i przywraca zaznaczanie terminala):
//! klik/stuknięcie stawia kursor, przeciągnięcie zaznacza tekst
//! (inwersja) i po puszczeniu kopiuje go przez OSC 52, podwójne
//! stuknięcie zaznacza i kopiuje słowo, długie przytrzymanie
//! zaznacza słowo, prawy klik przyjmuje podpowiedź albo zaznacza
//! słowo, kółko przewija historię (z Shift o 5), szybkie
//! przesunięcie palcem (swipe) góra/dół = historia, lewo/prawo =
//! ruch o słowo. Wolne przeciągnięcie to zaznaczanie, szybkie
//! (do 350 ms) to swipe — inaczej zaznaczenie dłuższe niż próg
//! swipe'a (4 komórki) byłoby niemożliwe. Wiersz promptu znamy
//! z zapytania CPR (`ESC[6n`) na starcie i po liście dopełnień /
//! czyszczeniu ekranu; bez odpowiedzi terminala klik liczymy
//! tylko z kolumny (bez zawijania). Przewinięcie ekranu przez
//! samą edycję (linia dłuższa niż ekran) może rozjechać wiersz
//! promptu do następnego zapytania CPR — uczciwy limit.

use crate::mouse::{
    mouse_enabled, osc52_copy, Gesture, GestureTracker, MouseEvent, MouseKind, SwipeDir,
    MOUSE_DISABLE, MOUSE_ENABLE,
};
use crate::prompt::Theme;
use crate::shell::Shell;
use crate::sys;
use crate::theme::{atom, color_mode, fg, ColorMode};
use std::io::Write;

// ---------------------------------------------------------------------------
// Klawisze i stan edytora (czysta logika)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Tab,
    CtrlA,
    CtrlC,
    CtrlD,
    CtrlE,
    CtrlK,
    CtrlL,
    CtrlU,
    CtrlW,
    /// Ctrl-R: reverse-i-search historii.
    CtrlR,
    /// Ctrl-G: anuluj reverse-i-search.
    CtrlG,
    /// Goły ESC (bez sekwencji): anuluj reverse-i-search.
    Escape,
    /// Ctrl/Alt+strzałka, Alt+b/f: ruch o słowo.
    WordLeft,
    WordRight,
    /// Alt+d: usuń słowo w przód.
    DeleteWord,
    /// Początek/koniec bracketed paste (ESC[200~ / ESC[201~):
    /// treść wklejki wstawiamy, nigdy nie wykonujemy po drodze.
    PasteStart,
    PasteEnd,
    /// Zdarzenie myszy/dotyku (SGR 1006). Obsługuje je
    /// [`Editor::handle_mouse`] (potrzebuje geometrii terminala),
    /// nie [`Editor::handle`].
    Mouse(MouseEvent),
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    None,
    Submit,
    Cancel,
    Eof,
    Complete,
    ClearScreen,
}

/// Dekoduje sekwencję escape po ESC (bez samego ESC): `[A`,
/// `[1;5C` (Ctrl+Right), `[3;5~`, `[200~` (bracketed paste),
/// `OA`, Alt+b/f/d itd. Zwraca klawisz i liczbę zużytych bajtów;
/// None = za mało danych (czekamy na resztę sekwencji).
/// Cała sekwencja CSI jest zawsze konsumowana — wcześniej
/// `[1;5D` zostawiało `5D` do wstawienia jako tekst.
pub fn decode_escape(bytes: &[u8]) -> Option<(Key, usize)> {
    if bytes.is_empty() {
        return None;
    }
    match bytes[0] {
        b'[' => {
            // Raport myszy/dotyku SGR: `[<b;x;yM/m`. Niedokończony
            // (same cyfry i ';') = czekamy na resztę; kompletny,
            // ale niepoprawny (np. współrzędna 0) spada do ogólnej
            // obsługi CSI i jest konsumowany jako Unknown.
            if bytes.starts_with(b"[<") {
                if let Some((event, consumed)) = crate::mouse::parse_sgr(bytes) {
                    return Some((Key::Mouse(event), consumed));
                }
                if bytes[2..]
                    .iter()
                    .all(|byte| byte.is_ascii_digit() || *byte == b';')
                {
                    return None;
                }
            }
            // CSI: parametry 0x30-0x3f, pośrednie 0x20-0x2f,
            // bajt końcowy 0x40-0x7e.
            let mut i = 1;
            while i < bytes.len() && (0x30..=0x3f).contains(&bytes[i]) {
                i += 1;
            }
            let params = &bytes[1..i];
            while i < bytes.len() && (0x20..=0x2f).contains(&bytes[i]) {
                i += 1;
            }
            if i >= bytes.len() {
                return None;
            }
            let final_byte = bytes[i];
            if !(0x40..=0x7e).contains(&final_byte) {
                return Some((Key::Unknown, i + 1));
            }
            let consumed = i + 1;
            // Parametry liczbowe rozdzielone ';' (np. "1;5", "200").
            let fields: Vec<Option<u32>> = params
                .split(|b| *b == b';')
                .map(|field| {
                    std::str::from_utf8(field)
                        .ok()
                        .and_then(|text| text.parse().ok())
                })
                .collect();
            let first = fields.first().copied().flatten();
            let modifier = fields.get(1).copied().flatten().unwrap_or(1);
            let word_motion = modifier >= 3; // Alt=3, Ctrl=5, kombinacje wyżej
            let key = match final_byte {
                b'A' => Key::Up,
                b'B' => Key::Down,
                b'C' if word_motion => Key::WordRight,
                b'C' => Key::Right,
                b'D' if word_motion => Key::WordLeft,
                b'D' => Key::Left,
                b'H' => Key::Home,
                b'F' => Key::End,
                b'~' => match first {
                    Some(1 | 7) => Key::Home,
                    Some(4 | 8) => Key::End,
                    Some(3) => Key::Delete,
                    Some(200) => Key::PasteStart,
                    Some(201) => Key::PasteEnd,
                    // Insert/PgUp/PgDn/F1-F12: konsumujemy bez akcji.
                    _ => Key::Unknown,
                },
                // Kitty keyboard protocol: CSI kod;modyfikator u.
                b'u' => match first {
                    Some(13) => Key::Enter,
                    Some(9) => Key::Tab,
                    Some(27) => Key::Escape,
                    Some(127) => Key::Backspace,
                    _ => Key::Unknown,
                },
                // Shift-Tab (Z), CPR (R), reszta: bez akcji.
                // (Mysz SGR obsłużona wyżej, przed ogólnym CSI.)
                _ => Key::Unknown,
            };
            Some((key, consumed))
        }
        b'O' => {
            if bytes.len() < 2 {
                return None;
            }
            let key = match bytes[1] {
                b'A' => Key::Up,
                b'B' => Key::Down,
                b'C' => Key::Right,
                b'D' => Key::Left,
                b'H' => Key::Home,
                b'F' => Key::End,
                _ => Key::Unknown,
            };
            Some((key, 2))
        }
        // Alt+klawisz (ESC + znak): b/f ruch o słowo, d usuń słowo,
        // Backspace jak Ctrl-W. Inne Alt+znak konsumujemy bez akcji,
        // żeby znak nie wpadł do linii.
        b'b' | b'B' => Some((Key::WordLeft, 1)),
        b'f' | b'F' => Some((Key::WordRight, 1)),
        b'd' | b'D' => Some((Key::DeleteWord, 1)),
        0x7f | 0x08 => Some((Key::CtrlW, 1)),
        _ => Some((Key::Unknown, 1)),
    }
}

/// Stan trybu Ctrl-R (reverse-i-search).
#[derive(Debug, Clone, PartialEq)]
pub struct ReverseSearch {
    /// Wpisywane zapytanie (szukamy podłańcucha w historii).
    pub query: String,
    /// Indeks bieżącego dopasowania w historii (None = brak).
    pub match_index: Option<usize>,
    /// Linia sprzed Ctrl-R (Esc/Ctrl-G ją przywraca).
    pub original: String,
}

impl ReverseSearch {
    /// Prompt trybu wyszukiwania, jak w bashu:
    /// `(reverse-i-search)`zapytanie': dopasowanie`.
    pub fn prompt(&self, history: &[String]) -> String {
        let matched = self
            .match_index
            .and_then(|index| history.get(index))
            .map(|entry| entry.as_str())
            .unwrap_or("");
        if self.match_index.is_none() && !self.query.is_empty() {
            format!("(failed reverse-i-search)`{}': ", self.query)
        } else {
            format!("(reverse-i-search)`{}': {matched}", self.query)
        }
    }
}

pub struct Editor {
    pub buf: Vec<char>,
    pub pos: usize,
    history_index: Option<usize>,
    saved_line: String,
    /// Ostatni klawisz to Tab bez postępu (drugi Tab listuje).
    pub tab_pending: bool,
    /// Podpowiedzi z historii (fish-style ghost); ZLOM_NO_SUGGEST=1 wyłącza.
    pub suggest_enabled: bool,
    /// Komendy do inteligentnego ducha (subkomendy/flagi/literówki).
    pub suggest_commands: Vec<String>,
    /// Dopełnienia ze stron man/*.1 dla ducha (puste = same tabele).
    pub man_completions: crate::suggest::ManCompletions,
    /// Aktywny tryb Ctrl-R, jeśli trwa.
    pub reverse: Option<ReverseSearch>,
    /// Zaznaczenie myszą/dotykiem: zakres znaków `[start, end)`
    /// (zawsze start < end). Pisanie/Backspace/Delete je zastępują
    /// albo kasują; ruch kursora i historia je czyszczą.
    pub selection: Option<(usize, usize)>,
    /// Tekst do skopiowania przez OSC 52 po obsłużeniu zdarzenia
    /// myszy (pętla IO emituje i czyści).
    pub pending_copy: Option<String>,
    /// Kotwica przeciągania (pozycja naciśnięcia lewego przycisku).
    drag_anchor: Option<usize>,
    /// Czas naciśnięcia (ms monotoniczne wołającego): szybkie
    /// przesunięcie = swipe, wolne = zaznaczanie.
    press_started_ms: Option<u64>,
    /// Rozpoznawanie gestów dotykowych (tap/double/long/swipe).
    gestures: GestureTracker,
}

impl Editor {
    pub fn new() -> Editor {
        Editor {
            buf: Vec::new(),
            pos: 0,
            history_index: None,
            saved_line: String::new(),
            tab_pending: false,
            suggest_enabled: true,
            suggest_commands: Vec::new(),
            man_completions: crate::suggest::ManCompletions::default(),
            reverse: None,
            selection: None,
            pending_copy: None,
            drag_anchor: None,
            press_started_ms: None,
            gestures: GestureTracker::new(),
        }
    }

    /// Duch podpowiedzi: brakująca końcówka najnowszego wpisu historii
    /// zaczynającego się od bieżącej linii. Tylko na końcu linii,
    /// poza trybem Ctrl-R i gdy podpowiedzi włączone.
    pub fn suggestion(&self, history: &[String]) -> Option<String> {
        if !self.suggest_enabled || self.reverse.is_some() || self.pos != self.buf.len() {
            return None;
        }
        compute_suggestion(&self.line(), history).or_else(|| {
            crate::suggest::smart_ghost_with_man(
                &self.line(),
                &self.suggest_commands,
                &self.man_completions,
            )
        })
    }

    /// Przyjmuje podpowiedź (cała linia z historii). True, gdy była.
    pub fn accept_suggestion(&mut self, history: &[String]) -> bool {
        match self.suggestion(history) {
            Some(ghost) => {
                let line = format!("{}{ghost}", self.line());
                self.set_line(&line);
                true
            }
            None => false,
        }
    }

    pub fn line(&self) -> String {
        self.buf.iter().collect()
    }

    fn set_line(&mut self, line: &str) {
        self.buf = line.chars().collect();
        self.pos = self.buf.len();
        self.selection = None;
        self.drag_anchor = None;
    }

    /// Kasuje zaznaczenie (jeśli jest) i stawia kursor na jego
    /// początku. True, gdy coś skasowano.
    fn delete_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection.take() else {
            return false;
        };
        self.drag_anchor = None;
        let start = start.min(self.buf.len());
        let end = end.min(self.buf.len());
        if start >= end {
            return false;
        }
        self.buf.drain(start..end);
        self.pos = start;
        true
    }

    /// Obsługuje klawisz. `history` = historia sesji (do góra/dół,
    /// podpowiedzi i Ctrl-R).
    pub fn handle(&mut self, key: Key, history: &[String]) -> Action {
        // pos jest publiczne: przytnij, żeby cudzy stan nie panikował.
        self.pos = self.pos.min(self.buf.len());
        if key != Key::Tab {
            self.tab_pending = false;
        }
        if self.reverse.is_some() {
            return self.handle_reverse(key, history);
        }
        if key == Key::CtrlR {
            self.reverse = Some(ReverseSearch {
                query: String::new(),
                match_index: None,
                original: self.line(),
            });
            self.selection = None;
            self.drag_anchor = None;
            return Action::None;
        }
        // Zaznaczenie myszy/dotyku: pisanie je zastępuje,
        // Backspace/Delete/Ctrl-D kasują tylko je (bez dodatkowego
        // znaku), wklejka zastępuje je pierwszym znakiem, a każdy
        // inny klawisz (ruch, historia, Enter...) je czyści.
        let selection_deleted = match key {
            Key::Char(_) | Key::Backspace | Key::Delete => self.delete_selection(),
            Key::CtrlD if self.selection.is_some() => {
                self.delete_selection();
                return Action::None;
            }
            // Początek wklejki i mysz (handle_mouse) zaznaczenia
            // nie ruszają.
            Key::PasteStart | Key::Mouse(_) => false,
            _ => {
                self.selection = None;
                self.drag_anchor = None;
                false
            }
        };
        match key {
            Key::Char(c) => {
                // Twardy limit linii (jak bracketed paste): zwykłe
                // pisanie/wklejanie bez bracketed paste nie rośnie
                // bez końca.
                if self.buf.len() < 1_000_000 {
                    self.buf.insert(self.pos, c);
                    self.pos += 1;
                }
                Action::None
            }
            Key::Enter => Action::Submit,
            Key::Backspace => {
                if !selection_deleted && self.pos > 0 {
                    self.pos -= 1;
                    self.buf.remove(self.pos);
                }
                Action::None
            }
            Key::Delete => {
                if !selection_deleted && self.pos < self.buf.len() {
                    self.buf.remove(self.pos);
                }
                Action::None
            }
            Key::Left => {
                self.pos = self.pos.saturating_sub(1);
                Action::None
            }
            Key::Right => {
                if self.pos < self.buf.len() {
                    self.pos += 1;
                } else {
                    // Na końcu linii strzałka w prawo przyjmuje ducha.
                    self.accept_suggestion(history);
                }
                Action::None
            }
            Key::Home | Key::CtrlA => {
                self.pos = 0;
                Action::None
            }
            Key::End | Key::CtrlE => {
                if self.pos == self.buf.len() {
                    // End na końcu linii przyjmuje ducha (jak fish).
                    self.accept_suggestion(history);
                } else {
                    self.pos = self.buf.len();
                }
                Action::None
            }
            Key::WordLeft => {
                self.pos = self.word_left_pos();
                Action::None
            }
            Key::WordRight => {
                self.pos = self.word_right_pos();
                Action::None
            }
            Key::DeleteWord => {
                let end = self.word_right_pos();
                self.buf.drain(self.pos..end);
                Action::None
            }
            Key::CtrlK => {
                self.buf.truncate(self.pos);
                Action::None
            }
            Key::CtrlU => {
                self.buf.drain(..self.pos);
                self.pos = 0;
                Action::None
            }
            Key::CtrlW => {
                // Usuń słowo wstecz (z poprzedzającymi białymi znakami).
                let mut end = self.pos;
                while end > 0 && matches!(self.buf[end - 1], ' ' | '\t') {
                    end -= 1;
                }
                while end > 0 && !matches!(self.buf[end - 1], ' ' | '\t') {
                    end -= 1;
                }
                self.buf.drain(end..self.pos);
                self.pos = end;
                Action::None
            }
            Key::CtrlL => Action::ClearScreen,
            Key::CtrlC => Action::Cancel,
            Key::CtrlD => {
                if self.buf.is_empty() {
                    Action::Eof
                } else {
                    // Jak Delete, gdy linia niepusta.
                    if self.pos < self.buf.len() {
                        self.buf.remove(self.pos);
                    }
                    Action::None
                }
            }
            Key::Tab => Action::Complete,
            Key::Up => {
                if !history.is_empty() {
                    // Historia mogła się skurczyć (history -c):
                    // indeks poza zakresem traktujemy jak start.
                    match self.history_index {
                        None => {
                            self.saved_line = self.line();
                            self.history_index = Some(history.len() - 1);
                        }
                        Some(i) if i >= history.len() => {
                            self.history_index = Some(history.len() - 1);
                        }
                        Some(0) => {}
                        Some(i) => self.history_index = Some(i - 1),
                    }
                    if let Some(entry) = self.history_index.and_then(|i| history.get(i)) {
                        let entry = entry.clone();
                        self.set_line(&entry);
                    }
                }
                Action::None
            }
            Key::Down => {
                match self.history_index {
                    Some(i) if i + 1 < history.len() => {
                        self.history_index = Some(i + 1);
                        let entry = history[i + 1].clone();
                        self.set_line(&entry);
                    }
                    Some(_) => {
                        self.history_index = None;
                        let saved = std::mem::take(&mut self.saved_line);
                        self.set_line(&saved);
                    }
                    None => {}
                }
                Action::None
            }
            // CtrlR obsłużony wyżej; CtrlG/Escape poza wyszukiwaniem
            // nic nie robią (Escape czyści zaznaczenie wyżej);
            // PasteStart/End i Mouse obsługuje pętla IO
            // (Mouse przez handle_mouse z geometrią terminala).
            Key::CtrlR
            | Key::CtrlG
            | Key::Escape
            | Key::PasteStart
            | Key::PasteEnd
            | Key::Mouse(_)
            | Key::Unknown => Action::None,
        }
    }

    /// Obsługuje zdarzenie myszy/dotyku. `prompt_width` = widoczna
    /// szerokość promptu, `term_width` = kolumny terminala,
    /// `prompt_row` = wiersz (1-based), w którym zaczyna się prompt
    /// (z CPR; None = nieznany, klik liczymy tylko z kolumny, bez
    /// zawijania i bez odrzucania klików nad promptem),
    /// `now_ms` = czas monotoniczny wołającego (gesty).
    /// Kopiowanie zgłasza przez [`Editor::pending_copy`].
    pub fn handle_mouse(
        &mut self,
        event: MouseEvent,
        prompt_width: usize,
        term_width: usize,
        prompt_row: Option<usize>,
        history: &[String],
        now_ms: u64,
    ) -> Action {
        /// Szybciej niż to (ms) przesunięcie o >= 4 komórki to
        /// swipe; wolniej to przeciąganie zaznaczenia.
        const SWIPE_MAX_MS: u64 = 350;
        self.pos = self.pos.min(self.buf.len());
        self.tab_pending = false;
        if self.reverse.is_some() {
            // W Ctrl-R mysz nic nie robi (prompt wyszukiwania ma
            // inną geometrię); tracker karmimy, żeby gest nie
            // „wyciekł” po wyjściu z wyszukiwania.
            self.gestures.feed(event, now_ms);
            return Action::None;
        }
        let term_width = term_width.max(1);
        match event.kind() {
            MouseKind::WheelUp
            | MouseKind::WheelDown
            | MouseKind::WheelLeft
            | MouseKind::WheelRight => {
                if !event.pressed || event.ctrl() {
                    // Ctrl+kółko zostawiamy terminalowi (zoom).
                    return Action::None;
                }
                let steps = if event.shift() { 5 } else { 1 };
                let key = match event.kind() {
                    MouseKind::WheelUp => Key::Up,
                    MouseKind::WheelDown => Key::Down,
                    MouseKind::WheelLeft => Key::WordLeft,
                    _ => Key::WordRight,
                };
                for _ in 0..steps {
                    self.handle(key, history);
                }
                Action::None
            }
            MouseKind::Left if event.pressed => {
                self.gestures.feed(event, now_ms);
                self.press_started_ms = Some(now_ms);
                // Klik nad promptem ignorujemy (ale gest może się
                // jeszcze okazać swipe'em — tracker już nakarmiony).
                if let Some(pos) =
                    self.mouse_pos(event.x, event.y, prompt_width, term_width, prompt_row)
                {
                    self.pos = pos;
                    self.selection = None;
                    self.drag_anchor = Some(pos);
                } else {
                    self.drag_anchor = None;
                }
                Action::None
            }
            MouseKind::Drag if event.pressed && event.button & 0b11 == 0 => {
                self.gestures.feed(event, now_ms);
                if let Some(anchor) = self.drag_anchor {
                    // Przeciągnięcie nad prompt zaznacza do początku
                    // linii (jak w edytorach graficznych).
                    let pos = self
                        .mouse_pos(event.x, event.y, prompt_width, term_width, prompt_row)
                        .unwrap_or(0);
                    self.pos = pos;
                    self.selection = if pos != anchor {
                        Some((anchor.min(pos), anchor.max(pos)))
                    } else {
                        None
                    };
                }
                Action::None
            }
            MouseKind::Left => {
                // Puszczenie lewego przycisku: gest albo koniec
                // przeciągania zaznaczenia.
                let gesture = self.gestures.feed(event, now_ms);
                let duration = self
                    .press_started_ms
                    .take()
                    .map(|started| now_ms.saturating_sub(started))
                    .unwrap_or(0);
                self.drag_anchor = None;
                match gesture {
                    Some(Gesture::Swipe { dir, .. }) if duration <= SWIPE_MAX_MS => {
                        self.selection = None;
                        let key = match dir {
                            SwipeDir::Up => Key::Up,
                            SwipeDir::Down => Key::Down,
                            SwipeDir::Left => Key::WordLeft,
                            SwipeDir::Right => Key::WordRight,
                        };
                        self.handle(key, history);
                    }
                    Some(Gesture::Tap { x, y, double: true }) => {
                        if let Some(pos) =
                            self.mouse_pos(x, y, prompt_width, term_width, prompt_row)
                        {
                            if self.select_word_at(pos) {
                                self.copy_selection();
                            }
                        }
                    }
                    Some(Gesture::LongPress { x, y }) => {
                        if let Some(pos) =
                            self.mouse_pos(x, y, prompt_width, term_width, prompt_row)
                        {
                            self.select_word_at(pos);
                        }
                    }
                    // Pojedyncze stuknięcie (kursor postawiony przy
                    // naciśnięciu), wolne przeciągnięcie i puszczenie
                    // bez gestu: zaznaczenie, jeśli jest, kopiujemy.
                    _ => self.copy_selection(),
                }
                Action::None
            }
            MouseKind::Right if event.pressed => {
                // Prawy klik: przyjmij ducha podpowiedzi, a gdy go
                // nie ma, zaznacz słowo pod kursorem myszy.
                if self.accept_suggestion(history) {
                    self.selection = None;
                    self.drag_anchor = None;
                } else if let Some(pos) =
                    self.mouse_pos(event.x, event.y, prompt_width, term_width, prompt_row)
                {
                    self.pos = pos;
                    self.select_word_at(pos);
                }
                Action::None
            }
            // Środkowy przycisk, puszczenia prawego/środkowego,
            // przeciąganie innym przyciskiem: bez akcji.
            _ => Action::None,
        }
    }

    /// Pozycja w linii dla komórki terminala (x, y 1-based).
    /// Linia zawija się co `term_width` kolumn, więc pozycja to
    /// `wiersz_względny * term_width + (x - 1) - prompt_width`,
    /// przycięta do długości linii; klik w prompt = początek.
    /// None = klik nad wierszem promptu (ignorujemy). Bez znanego
    /// `prompt_row` liczymy tylko z kolumny.
    fn mouse_pos(
        &self,
        x: usize,
        y: usize,
        prompt_width: usize,
        term_width: usize,
        prompt_row: Option<usize>,
    ) -> Option<usize> {
        let row_offset = match prompt_row {
            Some(row) => y.checked_sub(row)?,
            None => 0,
        };
        let raw = row_offset
            .saturating_mul(term_width.max(1))
            .saturating_add(x.saturating_sub(1));
        Some(raw.saturating_sub(prompt_width).min(self.buf.len()))
    }

    /// Zaznacza słowo (ciąg nie-białych znaków) przy pozycji `pos`;
    /// klik tuż za słowem albo na końcu linii zaznacza słowo przed
    /// kursorem. Kursor ląduje na końcu zaznaczenia.
    /// True, gdy zaznaczono.
    fn select_word_at(&mut self, pos: usize) -> bool {
        let is_space = |c: char| matches!(c, ' ' | '\t' | '\n');
        let mut index = pos.min(self.buf.len());
        if index == self.buf.len() || is_space(self.buf[index]) {
            if index > 0 && !is_space(self.buf[index - 1]) {
                index -= 1;
            } else {
                self.selection = None;
                return false;
            }
        }
        let mut start = index;
        while start > 0 && !is_space(self.buf[start - 1]) {
            start -= 1;
        }
        let mut end = index + 1;
        while end < self.buf.len() && !is_space(self.buf[end]) {
            end += 1;
        }
        self.selection = Some((start, end));
        self.pos = end;
        true
    }

    /// Zgłasza zaznaczenie do skopiowania (OSC 52 w pętli IO).
    /// Zaznaczenie zostaje — pisanie je zastąpi, ruch wyczyści.
    fn copy_selection(&mut self) {
        if let Some((start, end)) = self.selection {
            let start = start.min(self.buf.len());
            let end = end.min(self.buf.len());
            if start < end {
                self.pending_copy = Some(self.buf[start..end].iter().collect());
            }
        }
    }

    /// Początek poprzedniego słowa (Ctrl/Alt+Left, Alt+b).
    fn word_left_pos(&self) -> usize {
        let mut pos = self.pos.min(self.buf.len());
        while pos > 0 && matches!(self.buf[pos - 1], ' ' | '\t') {
            pos -= 1;
        }
        while pos > 0 && !matches!(self.buf[pos - 1], ' ' | '\t') {
            pos -= 1;
        }
        pos
    }

    /// Koniec następnego słowa (Ctrl/Alt+Right, Alt+f/d).
    fn word_right_pos(&self) -> usize {
        let mut pos = self.pos.min(self.buf.len());
        while pos < self.buf.len() && matches!(self.buf[pos], ' ' | '\t') {
            pos += 1;
        }
        while pos < self.buf.len() && !matches!(self.buf[pos], ' ' | '\t') {
            pos += 1;
        }
        pos
    }

    /// Klawisze w trybie Ctrl-R. Enter wykonuje dopasowanie (jak bash),
    /// Esc/Ctrl-G/Ctrl-C anulują z przywróceniem oryginalnej linii,
    /// strzałki/Home/End przyjmują dopasowanie do edycji.
    fn handle_reverse(&mut self, key: Key, history: &[String]) -> Action {
        match key {
            Key::Char(c) => {
                if let Some(search) = &mut self.reverse {
                    search.query.push(c);
                }
                self.reverse_research(history, None);
                Action::None
            }
            Key::Backspace => {
                if let Some(search) = &mut self.reverse {
                    search.query.pop();
                }
                self.reverse_research(history, None);
                Action::None
            }
            Key::CtrlR => {
                // Starsze dopasowanie niż bieżące (bez zawijania, jak bash).
                let before = self.reverse.as_ref().and_then(|search| search.match_index);
                self.reverse_research(history, before);
                Action::None
            }
            Key::Enter => {
                let matched = self
                    .reverse
                    .as_ref()
                    .and_then(|search| search.match_index)
                    .and_then(|index| history.get(index).cloned());
                match matched {
                    Some(line) => {
                        self.reverse = None;
                        self.set_line(&line);
                        Action::Submit
                    }
                    // Brak dopasowania: zostajemy w wyszukiwaniu.
                    None => Action::None,
                }
            }
            Key::Escape | Key::CtrlG | Key::CtrlC => {
                if let Some(search) = self.reverse.take() {
                    self.set_line(&search.original);
                }
                Action::None
            }
            Key::Left
            | Key::Right
            | Key::Home
            | Key::End
            | Key::CtrlA
            | Key::CtrlE
            | Key::Up
            | Key::Down
            | Key::Tab => {
                // Przyjmij dopasowanie do edycji (albo oryginał, gdy brak).
                if let Some(search) = self.reverse.take() {
                    let line = search
                        .match_index
                        .and_then(|index| history.get(index).cloned())
                        .unwrap_or(search.original);
                    self.set_line(&line);
                }
                match key {
                    Key::Left | Key::Right | Key::Home | Key::End | Key::CtrlA | Key::CtrlE => {
                        self.handle(key, history)
                    }
                    _ => Action::None,
                }
            }
            _ => Action::None,
        }
    }

    /// Szuka dopasowania zapytania w historii, od najnowszego;
    /// `before` ogranicza do indeksów mniejszych (kolejny Ctrl-R).
    /// Puste zapytanie nie ma dopasowania.
    fn reverse_research(&mut self, history: &[String], before: Option<usize>) {
        let Some(search) = &mut self.reverse else {
            return;
        };
        if search.query.is_empty() {
            search.match_index = None;
            return;
        }
        let query = search.query.clone();
        let end = before.unwrap_or(history.len()).min(history.len());
        search.match_index = (0..end)
            .rev()
            .find(|&index| history[index].contains(&query));
        // Ctrl-R bez starszego dopasowania zostawia bieżące (jak bash:
        // dzwonek i bez zmian), o ile zapytanie się nie zmieniło.
        if search.match_index.is_none() {
            if let Some(previous) = before {
                if history
                    .get(previous)
                    .map(|entry| entry.contains(&query))
                    .unwrap_or(false)
                {
                    search.match_index = Some(previous);
                }
            }
        }
    }
}

/// Duch podpowiedzi dla linii: końcówka najnowszego wpisu historii,
/// który zaczyna się od `line` i jest od niej dłuższy.
/// Wpisy wielolinijkowe pomijamy (duch jest jednolinijkowy).
pub fn compute_suggestion(line: &str, history: &[String]) -> Option<String> {
    if line.is_empty() {
        return None;
    }
    history
        .iter()
        .rev()
        .find(|entry| entry.len() > line.len() && entry.starts_with(line) && !entry.contains('\n'))
        .map(|entry| entry[line.len()..].to_string())
}

// ---------------------------------------------------------------------------
// Dopełnianie (czysta logika + listowanie katalogów)
// ---------------------------------------------------------------------------

pub struct CompletionContext {
    /// Nazwy do dopełniania w pozycji komendy: builtiny, funkcje,
    /// aliasy, słowa kluczowe.
    pub commands: Vec<String>,
    /// Katalogi PATH (bez pustych i `.` — bezpieczeństwo).
    pub path_dirs: Vec<String>,
    /// Nazwy zmiennych do $VAR.
    pub variables: Vec<String>,
    pub home: Option<String>,
    /// Historia do dopełniania argumentów.
    pub history: Vec<String>,
    /// Zainstalowane pakiety RDZA (dopełnianie argumentów rdza).
    pub packages: Vec<String>,
    /// Komendy/subkomendy/flagi wygenerowane ze stron man/*.1
    /// (cache procesu w suggest.rs; puste = ręczne tabele).
    pub man: crate::suggest::ManCompletions,
}

impl CompletionContext {
    pub fn from_shell(shell: &Shell) -> CompletionContext {
        let mut commands: Vec<String> = crate::builtins::BUILTINS
            .iter()
            .map(|(name, _)| name.to_string())
            .collect();
        commands.push(".".to_string());
        commands.push("[".to_string());
        for keyword in [
            "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case",
            "esac", "in", "function", "select", "time", "local", "declare", "export", "readonly",
            "command", "builtin", "exec",
        ] {
            commands.push(keyword.to_string());
        }
        commands.extend(shell.functions.keys().cloned());
        commands.extend(shell.aliases.keys().cloned());
        commands.sort();
        commands.dedup();
        let path_dirs = crate::os::split_path_list(shell.get_var("PATH").unwrap_or(""))
            .iter()
            .filter(|entry| crate::os::path_entry_is_absolute(entry))
            .map(|entry| entry.to_string())
            .collect();
        let mut variables: Vec<String> = shell.vars.keys().cloned().collect();
        variables.extend(shell.arrays.keys().cloned());
        variables.sort();
        variables.dedup();
        let packages = shell
            .get_var("HOME")
            .and_then(|home| {
                crate::secure_io::read_capped_string(
                    std::path::Path::new(&format!("{home}/.rdza/status.rdza")),
                    4 * 1024 * 1024,
                )
                .ok()
            })
            .map(|text| crate::suggest::package_names_from_status(&text))
            .unwrap_or_default();
        // Strony man: te same katalogi co builtin `man`
        // ($ZLOM_MAN_DIR, ./man, względem binarki, ~/.local/share/man,
        // $PREFIX/share/man). Cache w suggest.rs, więc koszt przy
        // każdym prompcie to listing katalogów, nie parsowanie.
        let exe = std::env::current_exe().ok();
        let man = crate::suggest::man_completions_cached(&crate::suggest::man_dirs(
            shell.get_var("ZLOM_MAN_DIR"),
            shell.get_var("HOME"),
            shell.get_var("PREFIX"),
            exe.as_deref(),
        ));
        CompletionContext {
            commands,
            path_dirs,
            variables,
            home: shell.get_var("HOME").map(|s| s.to_string()),
            history: shell.history.clone(),
            packages,
            man,
        }
    }
}

pub struct Completion {
    /// Początek dopełnianego słowa (indeks znaku w linii).
    pub start: usize,
    /// Kandydaci (pełne słowa zastępujące fragment od `start`).
    pub candidates: Vec<String>,
}

/// Wspólny prefiks listy kandydatów.
pub fn common_prefix(candidates: &[String]) -> String {
    let mut iter = candidates.iter();
    let Some(first) = iter.next() else {
        return String::new();
    };
    let mut prefix: Vec<char> = first.chars().collect();
    for candidate in iter {
        let chars: Vec<char> = candidate.chars().collect();
        let mut len = 0;
        while len < prefix.len() && len < chars.len() && prefix[len] == chars[len] {
            len += 1;
        }
        prefix.truncate(len);
        if prefix.is_empty() {
            break;
        }
    }
    prefix.iter().collect()
}

fn is_executable_file(path: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Dopełnia słowo pod kursorem. Pierwsze słowo segmentu (po | ; & ()
/// to komenda (builtiny/funkcje/aliasy/PATH), słowo z `/` i pozostałe
/// pozycje to ścieżki plików (katalogi z `/` na końcu), `$` to zmienne.
pub fn complete(line: &str, pos: usize, ctx: &CompletionContext) -> Completion {
    let chars: Vec<char> = line.chars().collect();
    let pos = pos.min(chars.len());
    // Początek bieżącego słowa.
    let mut start = pos;
    while start > 0 {
        let c = chars[start - 1];
        if c.is_whitespace() || matches!(c, '|' | ';' | '&' | '(' | ')' | '<' | '>') {
            break;
        }
        start -= 1;
    }
    let word: String = chars[start..pos].iter().collect();
    // Czy to pierwsze słowo segmentu?
    let before: String = chars[..start].iter().collect();
    let segment = before
        .rsplit(['|', ';', '&', '('])
        .next()
        .unwrap_or("")
        .trim();
    let first_word = segment.is_empty()
        || matches!(
            segment,
            "then" | "do" | "else" | "!" | "time" | "command" | "builtin"
        );

    let mut candidates: Vec<String> = Vec::new();
    if let Some(var_prefix) = word.strip_prefix('$') {
        if !var_prefix.contains('{') {
            for var in &ctx.variables {
                if var.starts_with(var_prefix) {
                    candidates.push(format!("${var}"));
                }
            }
        }
    } else if first_word && !word.contains('/') {
        for name in &ctx.commands {
            if name.starts_with(&word) {
                candidates.push(name.clone());
            }
        }
        // Komendy ze stron man/*.1 (zlom, rdza, cola, py2rust...)
        // dopełniają się też, gdy nie ma ich w PATH/builtinach.
        for name in &ctx.man.commands {
            if name.starts_with(&word) {
                candidates.push(name.clone());
            }
        }
        if candidates.is_empty() {
            // Literówka komendy: Tab proponuje poprawkę.
            let mut all: Vec<String> = ctx.commands.clone();
            all.extend(ctx.man.commands.iter().cloned());
            all.sort();
            all.dedup();
            let names: Vec<&str> = all.iter().map(|c| c.as_str()).collect();
            if let Some(fix) = crate::suggest::did_you_mean(&word, &names) {
                candidates.push(fix.to_string());
            }
        }
        for dir in &ctx.path_dirs {
            if candidates.len() >= 4096 {
                break;
            }
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.take(8192).filter_map(|e| e.ok()) {
                    if candidates.len() >= 4096 {
                        break;
                    }
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with(&word) && is_executable_file(&entry.path()) {
                        candidates.push(name);
                    }
                }
            }
        }
    } else {
        // Argument: flagi/subkomendy/pakiety/historia z suggest.rs,
        // a gdy nic nie pasuje — ścieżki plików.
        let segment_words: Vec<&str> = segment.split_whitespace().collect();
        let command = segment_words.first().copied().unwrap_or("");
        let sub = if segment_words.len() > 1 {
            Some(segment_words[1])
        } else {
            None
        };
        candidates = crate::suggest::argument_candidates_with_man(
            command,
            sub,
            &word,
            segment_words.len() == 1,
            &ctx.packages,
            &ctx.history,
            &ctx.man,
        );
        if candidates.is_empty() && !word.starts_with('-') {
            candidates = complete_path(&word, ctx.home.as_deref());
        }
    }
    candidates.sort();
    candidates.dedup();
    Completion { start, candidates }
}

fn complete_path(word: &str, home: Option<&str>) -> Vec<String> {
    // Rozdziel na część katalogową (z końcowym /) i prefiks nazwy.
    let (dir_part, base) = match word.rfind('/') {
        Some(idx) => (&word[..=idx], &word[idx + 1..]),
        None => ("", word),
    };
    let list_dir = if dir_part.is_empty() {
        ".".to_string()
    } else if let Some(rest) = dir_part.strip_prefix("~/") {
        match home {
            Some(home) => format!("{home}/{rest}"),
            None => return Vec::new(),
        }
    } else if dir_part == "~/" {
        match home {
            Some(home) => home.to_string(),
            None => return Vec::new(),
        }
    } else {
        dir_part.to_string()
    };
    let show_hidden = base.starts_with('.');
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&list_dir) {
        for entry in entries.take(8192).filter_map(|e| e.ok()) {
            if out.len() >= 4096 {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with(base) {
                continue;
            }
            if name.starts_with('.') && !show_hidden {
                continue;
            }
            let is_dir = entry
                .file_type()
                .map(|t| t.is_dir())
                .unwrap_or_else(|_| entry.path().is_dir());
            out.push(format!("{dir_part}{name}{}", if is_dir { "/" } else { "" }));
        }
    }
    out
}

/// Stosuje dopełnienie do edytora. Zwraca listę kandydatów do
/// wyświetlenia, gdy drugi Tab ma je pokazać; None, gdy linia
/// została uzupełniona (albo brak kandydatów).
pub fn apply_completion(editor: &mut Editor, ctx: &CompletionContext) -> Option<Vec<String>> {
    let line = editor.line();
    let completion = complete(&line, editor.pos, ctx);
    if completion.candidates.is_empty() {
        editor.tab_pending = false;
        return None;
    }
    let current: String = editor.buf[completion.start..editor.pos].iter().collect();
    if completion.candidates.len() == 1 {
        let mut replacement = completion.candidates[0].clone();
        if !replacement.ends_with('/') {
            replacement.push(' ');
        }
        replace_word(editor, completion.start, &replacement);
        editor.tab_pending = false;
        return None;
    }
    let prefix = common_prefix(&completion.candidates);
    if prefix.len() > current.len() {
        replace_word(editor, completion.start, &prefix);
        editor.tab_pending = false;
        None
    } else if editor.tab_pending {
        editor.tab_pending = false;
        Some(completion.candidates)
    } else {
        editor.tab_pending = true;
        None
    }
}

fn replace_word(editor: &mut Editor, start: usize, replacement: &str) {
    editor.selection = None;
    editor.drag_anchor = None;
    let tail: Vec<char> = editor.buf[editor.pos..].to_vec();
    editor.buf.truncate(start);
    editor.buf.extend(replacement.chars());
    editor.pos = editor.buf.len();
    editor.buf.extend(tail);
}

// ---------------------------------------------------------------------------
// Podświetlanie składni (czysta funkcja; rysowanie w read_line_raw)
// ---------------------------------------------------------------------------

const ANSI_RESET: &str = "\x1b[0m";
const ANSI_GREEN: &str = "\x1b[32m";
const ANSI_RED: &str = "\x1b[31m";
const ANSI_YELLOW: &str = "\x1b[33m";
const ANSI_CYAN: &str = "\x1b[36m";
const ANSI_MAGENTA: &str = "\x1b[35m";
const ANSI_DIM: &str = "\x1b[2;90m";

/// Paleta podświetlania: legacy (16 kolorów) albo Atom One Dark.
struct Palette {
    command: String,
    unknown: String,
    string: String,
    variable: String,
    operator: String,
    comment: String,
    keyword: String,
    number: String,
}

impl Palette {
    fn legacy() -> Palette {
        Palette {
            command: ANSI_GREEN.into(),
            unknown: ANSI_RED.into(),
            string: ANSI_YELLOW.into(),
            variable: ANSI_CYAN.into(),
            operator: ANSI_MAGENTA.into(),
            comment: ANSI_DIM.into(),
            keyword: ANSI_MAGENTA.into(),
            number: ANSI_YELLOW.into(),
        }
    }
    /// One Dark: komenda niebieska, słowo kluczowe fioletowe, napis
    /// zielony, zmienna czerwona, operator cyjan, komentarz szary
    /// kursywą, liczba pomarańczowa, nieznana komenda czerwona
    /// z podkreśleniem.
    fn atom(mode: ColorMode) -> Palette {
        Palette {
            command: fg(mode, atom::BLUE, ""),
            unknown: fg(mode, atom::RED, "4"),
            string: fg(mode, atom::GREEN, ""),
            variable: fg(mode, atom::RED, ""),
            operator: fg(mode, atom::CYAN, ""),
            comment: fg(mode, atom::COMMENT, "3"),
            keyword: fg(mode, atom::PURPLE, ""),
            number: fg(mode, atom::ORANGE, ""),
        }
    }
}

/// Czy podświetlanie włączone: `ZLOM_NO_COLOR` albo `NO_COLOR`
/// (sama obecność zmiennej, zgodnie z konwencją NO_COLOR) wyłącza.
pub fn colors_enabled(zlom_no_color: Option<&str>, no_color: Option<&str>) -> bool {
    zlom_no_color.is_none() && no_color.is_none()
}

/// Usuwa sekwencje ANSI (CSI ... litera) z tekstu.
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // CSI: ESC [ parametry... bajt końcowy 0x40-0x7e.
            let mut peek = chars.clone();
            if peek.next() == Some('[') {
                chars = peek;
                for next in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&next) {
                        break;
                    }
                }
                continue;
            }
        }
        out.push(c);
    }
    out
}

/// Widoczna szerokość tekstu (znaki bez sekwencji ANSI; 1 znak = 1
/// kolumna, ten sam uczciwy limit co reszta edytora).
pub fn visible_width(text: &str) -> usize {
    strip_ansi(text).chars().count()
}

fn command_exists(name: &str, ctx: &CompletionContext) -> bool {
    if ctx.commands.iter().any(|command| command == name) {
        return true;
    }
    if name.contains('/') {
        return is_executable_file(std::path::Path::new(name));
    }
    ctx.path_dirs
        .iter()
        .any(|dir| is_executable_file(&std::path::Path::new(dir).join(name)))
}

/// Czy słowo to przypisanie `NAZWA=...` (w pozycji komendy nie kończy
/// oczekiwania na komendę).
fn is_assignment(word: &str) -> bool {
    let Some(eq) = word.find('=') else {
        return false;
    };
    let name = &word[..eq];
    !name.is_empty()
        && name
            .chars()
            .next()
            .map(|c| c.is_ascii_alphabetic() || c == '_')
            .unwrap_or(false)
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Podświetla linię sekwencjami ANSI:
/// - pierwsze słowo segmentu: zielone, gdy to builtin/funkcja/alias/
///   słowo kluczowe albo wykonywalny plik z PATH (lub ścieżka z `/`),
///   inaczej czerwone,
/// - napisy w cudzysłowach/apostrofach: żółte (`$zmienne` w środku
///   podwójnego cudzysłowu nadal cyjan),
/// - `$zmienne`, `${...}`, `$?` itd.: cyjan,
/// - operatory (`|`, `&&`, `;`, `>`, ...): magenta,
/// - komentarz `#...`: przygaszony.
///
/// Funkcja jest czysta poza sprawdzaniem plików wykonywalnych w PATH
/// (jak dopełnianie). `strip_ansi(highlight(line)) == line` zawsze.
pub fn highlight(line: &str, ctx: &CompletionContext) -> String {
    highlight_palette(line, ctx, &Palette::legacy())
}

/// Podświetlanie w motywie: atom = paleta One Dark (truecolor albo
/// 256), pozostałe motywy = dotychczasowe 16 kolorów.
pub fn highlight_themed(
    line: &str,
    ctx: &CompletionContext,
    theme: Theme,
    mode: ColorMode,
) -> String {
    if theme == Theme::Atom && mode != ColorMode::None {
        highlight_palette(line, ctx, &Palette::atom(mode))
    } else {
        highlight(line, ctx)
    }
}

fn highlight_palette(line: &str, ctx: &CompletionContext, pal: &Palette) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut expect_command = true;
    let mut at_word_start = true;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            out.push(c);
            i += 1;
            at_word_start = true;
            continue;
        }
        // Komentarz do końca linii.
        if c == '#' && at_word_start {
            out.push_str(&pal.comment);
            while i < chars.len() {
                out.push(chars[i]);
                i += 1;
            }
            out.push_str(ANSI_RESET);
            break;
        }
        // Napisy.
        if c == '\'' || c == '"' {
            let quote = c;
            out.push_str(&pal.string);
            out.push(c);
            i += 1;
            while i < chars.len() && chars[i] != quote {
                if quote == '"' && chars[i] == '$' {
                    // $zmienna w napisie: cyjan, potem z powrotem żółty.
                    let (var, consumed) = scan_variable(&chars, i);
                    if consumed > 1 {
                        out.push_str(&pal.variable);
                        out.push_str(&var);
                        out.push_str(&pal.string);
                        i += consumed;
                        continue;
                    }
                }
                if quote == '"' && chars[i] == '\\' && i + 1 < chars.len() {
                    out.push(chars[i]);
                    out.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                out.push(chars[i]);
                i += 1;
            }
            if i < chars.len() {
                out.push(chars[i]); // zamykający cudzysłów
                i += 1;
            }
            out.push_str(ANSI_RESET);
            at_word_start = false;
            expect_command = false;
            continue;
        }
        // Zmienne.
        if c == '$' {
            let (var, consumed) = scan_variable(&chars, i);
            if consumed > 1 {
                out.push_str(&pal.variable);
                out.push_str(&var);
                out.push_str(ANSI_RESET);
                i += consumed;
                at_word_start = false;
                continue;
            }
        }
        // Operatory (też z poprzedzającą cyfrą fd: 2>, 2>>).
        if matches!(c, '|' | '&' | ';' | '<' | '>' | '(' | ')') {
            let mut op = String::new();
            while i < chars.len() && matches!(chars[i], '|' | '&' | ';' | '<' | '>') {
                op.push(chars[i]);
                i += 1;
            }
            if op.is_empty() {
                op.push(c);
                i += 1;
            }
            out.push_str(&pal.operator);
            out.push_str(&op);
            out.push_str(ANSI_RESET);
            expect_command = op != ")";
            at_word_start = true;
            continue;
        }
        // Zwykłe słowo: do białego znaku / operatora / cudzysłowu / $.
        let start = i;
        while i < chars.len() {
            let c = chars[i];
            if c.is_whitespace()
                || matches!(
                    c,
                    '|' | '&' | ';' | '<' | '>' | '(' | ')' | '\'' | '"' | '$'
                )
            {
                break;
            }
            i += 1;
        }
        if i == start {
            // Pojedynczy znak specjalny (np. samotny $): bez koloru.
            out.push(chars[i]);
            i += 1;
            at_word_start = false;
            continue;
        }
        let word: String = chars[start..i].iter().collect();
        // Cyfra fd przed przekierowaniem: 2>plik — magenta z operatorem.
        if word.chars().all(|c| c.is_ascii_digit())
            && i < chars.len()
            && matches!(chars[i], '<' | '>')
        {
            out.push_str(&pal.operator);
            out.push_str(&word);
            out.push_str(ANSI_RESET);
            at_word_start = false;
            continue;
        }
        if expect_command {
            if is_assignment(&word) {
                // NAZWA=wartość przed komendą: nazwa cyjan, dalej komenda.
                let eq = word.find('=').unwrap();
                out.push_str(&pal.variable);
                out.push_str(&word[..eq]);
                out.push_str(ANSI_RESET);
                out.push_str(&word[eq..]);
            } else if matches!(
                word.as_str(),
                "then" | "do" | "else" | "elif" | "!" | "{" | "}"
            ) {
                out.push_str(&pal.keyword);
                out.push_str(&word);
                out.push_str(ANSI_RESET);
                expect_command = word != "}";
            } else {
                let color = if command_exists(&word, ctx) {
                    &pal.command
                } else {
                    &pal.unknown
                };
                out.push_str(color);
                out.push_str(&word);
                out.push_str(ANSI_RESET);
                // time/command/builtin/exec/sudo: komenda jeszcze przed nami.
                expect_command = matches!(
                    word.as_str(),
                    "time" | "command" | "builtin" | "exec" | "sudo" | "if" | "while" | "until"
                );
            }
        } else if word.chars().all(|c| c.is_ascii_digit())
            || word.starts_with('-')
                && word.len() > 1
                && word[1..].chars().all(|c| c.is_ascii_digit())
        {
            out.push_str(&pal.number);
            out.push_str(&word);
            out.push_str(ANSI_RESET);
        } else {
            out.push_str(&word);
        }
        at_word_start = false;
    }
    out
}

/// Skanuje `$zmienna` / `${...}` / `$(` / `$?` / `$1` od pozycji `start`
/// (chars[start] == '$'). Zwraca tekst i liczbę znaków; 1 = samotny $.
fn scan_variable(chars: &[char], start: usize) -> (String, usize) {
    let mut i = start + 1;
    if i >= chars.len() {
        return ("$".to_string(), 1);
    }
    match chars[i] {
        '{' => {
            while i < chars.len() && chars[i] != '}' {
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
        }
        '(' => {
            // $( albo $(( — kolorujemy tylko otwarcie, wnętrze normalnie.
            i += 1;
            if i < chars.len() && chars[i] == '(' {
                i += 1;
            }
        }
        c if c.is_ascii_alphabetic() || c == '_' => {
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
        }
        c if c.is_ascii_digit() || matches!(c, '?' | '#' | '@' | '*' | '$' | '!' | '-') => {
            i += 1;
        }
        _ => return ("$".to_string(), 1),
    }
    (chars[start..i].iter().collect(), i - start)
}

// ---------------------------------------------------------------------------
// IO: czytanie linii z terminala w trybie raw
// ---------------------------------------------------------------------------

pub enum ReadResult {
    Line(String),
    /// Ctrl-C: linia anulowana, powłoka działa dalej.
    Cancelled,
    /// Ctrl-D na pustej linii / EOF.
    Eof,
}

/// Rysuje prompt + linię (z podświetleniem), ducha podpowiedzi
/// (przygaszony, za końcem linii) i prawy prompt przy prawej krawędzi,
/// po czym ustawia kursor na pozycji edycji. W trybie Ctrl-R rysuje
/// prompt wyszukiwania zamiast normalnego.
/// Uczciwy limit: linia dłuższa niż szerokość terminala zawija się
/// i kursor może się rozjechać (jak przed 0.3.0).
/// Znaki sterujące -> '?' przy wyświetlaniu danych z plików/historii.
fn sanitize_display(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() && c != '\t' { '?' } else { c })
        .collect()
}

fn redraw(
    stdout: &mut dyn Write,
    prompt: &str,
    rprompt: Option<&str>,
    editor: &Editor,
    shell: &Shell,
    ctx: &CompletionContext,
    color: bool,
) {
    if let Some(search) = &editor.reverse {
        let _ = write!(
            stdout,
            "\r\x1b[K{}",
            sanitize_display(&search.prompt(&shell.history))
        );
        let _ = stdout.flush();
        return;
    }
    // Znaki sterujące z linii/historii nie mogą wstrzykiwać sekwencji
    // terminala przy rysowaniu (wklejona historia, nazwa pliku).
    let line = sanitize_display(&editor.line());
    let theme = Theme::from_shell(shell);
    let mode = color_mode(
        shell.get_var("COLORTERM"),
        shell.get_var("TERM"),
        shell.get_var("NO_COLOR"),
        shell.get_var("ZLOM_NO_COLOR"),
    );
    // Zaznaczenie myszy/dotykiem rysujemy inwersją (ESC[7m) na
    // czystej linii — podświetlanie składni pod inwersją i tak
    // byłoby nieczytelne, a segmenty ANSI utrudniłyby overlay.
    let rendered = match editor.selection {
        Some((start, end)) if start < end => {
            let chars: Vec<char> = line.chars().collect();
            let start = start.min(chars.len());
            let end = end.min(chars.len());
            format!(
                "{}\x1b[7m{}\x1b[27m{}",
                chars[..start].iter().collect::<String>(),
                chars[start..end].iter().collect::<String>(),
                chars[end..].iter().collect::<String>()
            )
        }
        _ if color => highlight_themed(&line, ctx, theme, mode),
        _ => line.clone(),
    };
    let ghost = if editor.selection.is_some() {
        String::new()
    } else {
        sanitize_display(&editor.suggestion(&shell.history).unwrap_or_default())
    };
    let _ = write!(stdout, "\r\x1b[K{prompt}{rendered}");
    if !ghost.is_empty() {
        // Duch: atom = komentarzowy szary kursywą, inaczej dim.
        if theme == Theme::Atom && mode != ColorMode::None {
            let _ = write!(
                stdout,
                "{}{ghost}{ANSI_RESET}",
                fg(mode, atom::COMMENT, "3")
            );
        } else {
            let _ = write!(stdout, "{ANSI_DIM}{ghost}{ANSI_RESET}");
        }
    }
    let prompt_width = visible_width(prompt);
    let line_width = editor.buf.len();
    let ghost_width = ghost.chars().count();
    // Prawy prompt tylko, gdy zmieści się bez nakładania na linię+ducha.
    let mut rprompt_drawn = false;
    if let Some(rprompt) = rprompt {
        let rprompt_width = visible_width(rprompt);
        if let Some(term_width) = sys::terminal_width(1).or_else(|| sys::terminal_width(0)) {
            if prompt_width + line_width + ghost_width + 1 + rprompt_width <= term_width {
                let column = term_width - rprompt_width + 1;
                let _ = write!(stdout, "\x1b[{column}G{rprompt}");
                rprompt_drawn = true;
            }
        }
    }
    if rprompt_drawn {
        // Kursor z powrotem na pozycję edycji (kolumna 1-based).
        let column = prompt_width + editor.pos + 1;
        let _ = write!(stdout, "\x1b[{column}G");
    } else {
        let back = (editor.buf.len() - editor.pos) + ghost_width;
        if back > 0 {
            let _ = write!(stdout, "\x1b[{back}D");
        }
    }
    let _ = stdout.flush();
}

/// Czyta treść bracketed paste do ESC[201~ i wstawia znaki do
/// edytora. Nowe linie zostają w buforze (komenda wielolinijkowa
/// wykona się dopiero po Enter), znaki sterujące poza tab/newline
/// są odrzucane, a wklejka ma limit 1M znaków (reszta jest
/// konsumowana i odrzucana, żeby nie zalać pamięci).
fn read_paste(editor: &mut Editor, history: &[String]) {
    const END: &[u8] = b"\x1b[201~";
    const LIMIT: usize = 1_000_000;
    let mut matched = 0usize;
    let mut inserted = 0usize;
    let mut utf8: Vec<u8> = Vec::new();
    let mut insert = |editor: &mut Editor, byte: u8, inserted: &mut usize| {
        if *inserted >= LIMIT {
            return;
        }
        match byte {
            b'\r' | b'\n' => {
                editor.handle(Key::Char('\n'), history);
                *inserted += 1;
            }
            b'\t' => {
                editor.handle(Key::Char('\t'), history);
                *inserted += 1;
            }
            0x00..=0x1f | 0x7f => {}
            _ => {
                utf8.push(byte);
                if let Ok(text) = std::str::from_utf8(&utf8) {
                    for c in text.chars() {
                        editor.handle(Key::Char(c), history);
                        *inserted += 1;
                    }
                    utf8.clear();
                } else if utf8.len() >= 4 {
                    utf8.clear();
                }
            }
        }
    };
    loop {
        let Some(byte) = crate::exec::read_fd_byte(0) else {
            return;
        };
        if byte == END[matched] {
            matched += 1;
            if matched == END.len() {
                return;
            }
            continue;
        }
        // Niedopasowany prefiks terminatora to treść wklejki
        // (sam ESC odrzucamy jako znak sterujący).
        for &prefix_byte in &END[..matched] {
            insert(editor, prefix_byte, &mut inserted);
        }
        matched = 0;
        if byte == END[0] {
            matched = 1;
        } else {
            insert(editor, byte, &mut inserted);
        }
    }
}

/// Parsuje odpowiedź CPR po ESC: `[wiersz;kolumnaR` (1-based).
/// Zwraca wiersz kursora; None = to nie CPR.
fn parse_cpr(bytes: &[u8]) -> Option<usize> {
    let inner = bytes.strip_prefix(b"[")?.strip_suffix(b"R")?;
    let (row, _col) = std::str::from_utf8(inner).ok()?.split_once(';')?;
    row.parse().ok().filter(|row| *row > 0)
}

/// Wiersz promptu z wiersza kursora: kursor stoi za promptem
/// i `pos` znakami linii, zawijanej co `term_width` kolumn
/// (odroczone zawijanie: pełny wiersz to jeszcze ten sam wiersz).
fn prompt_row_from_cursor(
    cursor_row: usize,
    prompt_width: usize,
    pos: usize,
    term_width: usize,
) -> usize {
    let offset = (prompt_width + pos).saturating_sub(1) / term_width.max(1);
    cursor_row.saturating_sub(offset).max(1)
}

/// Pyta terminal o pozycję kursora (CPR, `ESC[6n`) i zwraca jego
/// wiersz. Czeka najwyżej ~80 ms; brak odpowiedzi = None (klik
/// myszy liczymy wtedy tylko z kolumny). Bajty wpisane z
/// wyprzedzeniem, które przyjdą przed odpowiedzią, odkładamy do
/// `pending_input` w kolejności — pętla IO przetworzy je potem
/// jak zwykły wpis, nic nie ginie.
fn query_cursor_row(
    out: &mut dyn Write,
    pending_input: &mut std::collections::VecDeque<u8>,
) -> Option<usize> {
    let _ = write!(out, "\x1b[6n");
    let _ = out.flush();
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(80);
    // Bieżąca sekwencja escape kandydująca na CPR.
    let mut seq: Vec<u8> = Vec::new();
    while std::time::Instant::now() < deadline {
        if !sys::poll_readable(0, 10) {
            continue;
        }
        let Some(byte) = crate::exec::read_fd_byte(0) else {
            break;
        };
        if seq.is_empty() {
            if byte == 0x1b {
                seq.push(byte);
            } else {
                pending_input.push_back(byte);
            }
            continue;
        }
        seq.push(byte);
        if seq.len() == 2 {
            if byte != b'[' {
                // Alt+klawisz wpisany z wyprzedzeniem: odłóż całość.
                pending_input.extend(seq.drain(..));
            }
            continue;
        }
        if (0x40..=0x7e).contains(&byte) {
            // Bajt końcowy CSI: CPR albo inna sekwencja z wyprzedzeniem.
            if byte == b'R' {
                if let Some(row) = parse_cpr(&seq[1..]) {
                    return Some(row);
                }
            }
            pending_input.extend(seq.drain(..));
        } else if seq.len() > 32 {
            pending_input.extend(seq.drain(..));
        }
    }
    pending_input.extend(seq);
    None
}

/// Następny bajt wpisu: najpierw odłożone przy zapytaniu CPR,
/// potem stdin.
fn next_input_byte(pending_input: &mut std::collections::VecDeque<u8>) -> Option<u8> {
    pending_input
        .pop_front()
        .or_else(|| crate::exec::read_fd_byte(0))
}

/// Czyta jedną fizyczną linię edytorem raw (bez prawego promptu).
#[allow(dead_code)]
pub fn read_line_raw(prompt: &str, shell: &Shell) -> ReadResult {
    read_line_raw_rprompt(prompt, None, shell)
}

/// Jak [`read_line_raw`], z prawym promptem (godzina/gałąź, prompt.rs).
/// Zakłada, że stdin to tty. Przywraca termios przed powrotem (komendy
/// działają w trybie kanonicznym, Ctrl-C/Ctrl-Z znów są sygnałami).
/// Zmienne sterujące czytamy z powłoki: ZLOM_NO_SUGGEST=1,
/// ZLOM_NO_COLOR / NO_COLOR (obecność wyłącza podświetlanie),
/// ZLOM_MOUSE=0 / ZLOM_NO_MOUSE=1 (wyłącza mysz/dotyk).
pub fn read_line_raw_rprompt(prompt: &str, rprompt: Option<&str>, shell: &Shell) -> ReadResult {
    let Some(_guard) = sys::TermiosGuard::raw(0) else {
        // Brak trybu raw (Windows albo nie-tty): zwykłe czytanie
        // linii z promptem — REPL działa, edytor jest uproszczony.
        print!("{prompt}");
        let _ = std::io::stdout().flush();
        return match crate::exec::read_stdin_line() {
            Some(line) => ReadResult::Line(line),
            None => ReadResult::Eof,
        };
    };
    let ctx = CompletionContext::from_shell(shell);
    let mut editor = Editor::new();
    editor.suggest_enabled = shell.get_var("ZLOM_NO_SUGGEST") != Some("1");
    editor.suggest_commands = ctx.commands.clone();
    editor.man_completions = ctx.man.clone();
    let color = colors_enabled(shell.get_var("ZLOM_NO_COLOR"), shell.get_var("NO_COLOR"));
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    // Bracketed paste: terminal otacza wklejkę ESC[200~ .. ESC[201~,
    // więc nowe linie w środku wstawiamy do bufora zamiast wykonywać.
    // Wyłączamy przy każdym wyjściu z funkcji (Drop strażnika).
    struct PasteGuard;
    impl Drop for PasteGuard {
        fn drop(&mut self) {
            print!("\x1b[?2004l");
            let _ = std::io::stdout().flush();
        }
    }
    let _paste_guard = PasteGuard;
    // Mysz/dotyk (SGR 1006) na czas edycji linii; wyłączamy przy
    // każdym wyjściu (Drop), żeby komendy i zaznaczanie terminala
    // działały normalnie. ZLOM_MOUSE=0 / ZLOM_NO_MOUSE=1 wyłącza.
    let mouse_on = mouse_enabled(shell.get_var("ZLOM_MOUSE"), shell.get_var("ZLOM_NO_MOUSE"));
    struct MouseGuard(bool);
    impl Drop for MouseGuard {
        fn drop(&mut self) {
            if self.0 {
                print!("{MOUSE_DISABLE}");
                let _ = std::io::stdout().flush();
            }
        }
    }
    let _mouse_guard = MouseGuard(mouse_on);
    let _ = write!(out, "\x1b[?2004h");
    if mouse_on {
        let _ = write!(out, "{MOUSE_ENABLE}");
    }
    redraw(&mut out, prompt, rprompt, &editor, shell, &ctx, color);
    // Geometria do klików: szerokość ostatniej linii promptu
    // i wiersz promptu z CPR (kursor stoi na początku linii).
    // Bez odpowiedzi prompt_row = None (klik tylko z kolumny).
    let prompt_width = visible_width(prompt.rsplit('\n').next().unwrap_or(prompt));
    let term_width = || {
        sys::terminal_width(1)
            .or_else(|| sys::terminal_width(0))
            .unwrap_or(80)
    };
    let mut pending_input: std::collections::VecDeque<u8> = std::collections::VecDeque::new();
    let mut prompt_row = if mouse_on {
        query_cursor_row(&mut out, &mut pending_input)
            .map(|row| prompt_row_from_cursor(row, prompt_width, editor.pos, term_width()))
    } else {
        None
    };
    let started = std::time::Instant::now();
    let mut pending: Vec<u8> = Vec::new();
    loop {
        let Some(byte) = next_input_byte(&mut pending_input) else {
            let _ = writeln!(out);
            return ReadResult::Eof;
        };
        let key = match byte {
            b'\r' | b'\n' => Key::Enter,
            0x7f | 0x08 => Key::Backspace,
            b'\t' => Key::Tab,
            0x01 => Key::CtrlA,
            0x03 => Key::CtrlC,
            0x04 => Key::CtrlD,
            0x05 => Key::CtrlE,
            0x0b => Key::CtrlK,
            0x0c => Key::CtrlL,
            0x12 => Key::CtrlR,
            0x07 => Key::CtrlG,
            0x15 => Key::CtrlU,
            0x17 => Key::CtrlW,
            0x1b => {
                // Sekwencja escape albo goły ESC (anuluje Ctrl-R).
                // Terminale wysyłają sekwencję w całości, więc krótki
                // poll odróżnia goły ESC od początku sekwencji.
                // Bajty odłożone przy CPR są już w kolejce — wtedy
                // sekwencja na pewno nie jest gołym ESC.
                if pending_input.is_empty() && !sys::poll_readable(0, 30) {
                    Key::Escape
                } else {
                    pending.clear();
                    let mut key = Key::Unknown;
                    // Limit z zapasem na raport myszy SGR
                    // (`[<64;9999;9999M` to 15 bajtów po ESC).
                    for _ in 0..64 {
                        match next_input_byte(&mut pending_input) {
                            Some(next) => {
                                pending.push(next);
                                if let Some((decoded, _)) = decode_escape(&pending) {
                                    key = decoded;
                                    break;
                                }
                            }
                            None => break,
                        }
                    }
                    key
                }
            }
            _ if byte < 0x20 => Key::Unknown,
            _ => {
                // Znak UTF-8: zbierz bajty kontynuacji.
                let mut bytes = vec![byte];
                let needed = if byte >= 0xf0 {
                    3
                } else if byte >= 0xe0 {
                    2
                } else if byte >= 0xc0 {
                    1
                } else {
                    0
                };
                for _ in 0..needed {
                    if let Some(next) = next_input_byte(&mut pending_input) {
                        bytes.push(next);
                    }
                }
                match std::str::from_utf8(&bytes) {
                    Ok(text) => text.chars().next().map(Key::Char).unwrap_or(Key::Unknown),
                    Err(_) => Key::Unknown,
                }
            }
        };
        if key == Key::PasteStart {
            read_paste(&mut editor, &shell.history);
            redraw(&mut out, prompt, rprompt, &editor, shell, &ctx, color);
            continue;
        }
        let action = match key {
            Key::Mouse(event) => editor.handle_mouse(
                event,
                prompt_width,
                term_width(),
                prompt_row,
                &shell.history,
                started.elapsed().as_millis() as u64,
            ),
            _ => editor.handle(key, &shell.history),
        };
        // Kopiowanie zaznaczenia do schowka terminala (OSC 52).
        if let Some(text) = editor.pending_copy.take() {
            let _ = write!(out, "{}", osc52_copy(&text));
            let _ = out.flush();
        }
        match action {
            Action::Submit => {
                // Ostatnie rysowanie bez ducha i prawego promptu,
                // żeby w scrollbacku została sama komenda.
                editor.suggest_enabled = false;
                redraw(&mut out, prompt, None, &editor, shell, &ctx, color);
                let _ = writeln!(out);
                let _ = out.flush();
                return ReadResult::Line(editor.line());
            }
            Action::Cancel => {
                let _ = writeln!(out, "^C");
                let _ = out.flush();
                return ReadResult::Cancelled;
            }
            Action::Eof => {
                let _ = writeln!(out);
                let _ = out.flush();
                return ReadResult::Eof;
            }
            Action::ClearScreen => {
                let _ = write!(out, "\x1b[H\x1b[2J");
                redraw(&mut out, prompt, rprompt, &editor, shell, &ctx, color);
                // Prompt wylądował w innym wierszu: zapytaj CPR
                // jeszcze raz (bez odpowiedzi = wiersz nieznany).
                if mouse_on {
                    prompt_row = query_cursor_row(&mut out, &mut pending_input).map(|row| {
                        prompt_row_from_cursor(row, prompt_width, editor.pos, term_width())
                    });
                }
            }
            Action::Complete => {
                let listed = apply_completion(&mut editor, &ctx);
                if let Some(candidates) = &listed {
                    let _ = writeln!(out);
                    let _ = writeln!(out, "{}", candidates.join("  "));
                }
                redraw(&mut out, prompt, rprompt, &editor, shell, &ctx, color);
                // Lista kandydatów przesunęła prompt w dół.
                if mouse_on && listed.is_some() {
                    prompt_row = query_cursor_row(&mut out, &mut pending_input).map(|row| {
                        prompt_row_from_cursor(row, prompt_width, editor.pos, term_width())
                    });
                }
            }
            Action::None => redraw(&mut out, prompt, rprompt, &editor, shell, &ctx, color),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_text(editor: &mut Editor, text: &str) {
        for c in text.chars() {
            editor.handle(Key::Char(c), &[]);
        }
    }

    #[test]
    fn editing_keys() {
        let mut ed = Editor::new();
        type_text(&mut ed, "echo abc");
        ed.handle(Key::Left, &[]);
        ed.handle(Key::Left, &[]);
        type_text(&mut ed, "X");
        assert_eq!(ed.line(), "echo aXbc");
        ed.handle(Key::CtrlA, &[]);
        type_text(&mut ed, "> ");
        assert_eq!(ed.line(), "> echo aXbc");
        ed.handle(Key::CtrlE, &[]);
        ed.handle(Key::Backspace, &[]);
        assert_eq!(ed.line(), "> echo aXb");
        ed.handle(Key::CtrlW, &[]);
        assert_eq!(ed.line(), "> echo ");
        ed.handle(Key::CtrlU, &[]);
        assert_eq!(ed.line(), "");
        type_text(&mut ed, "abcdef");
        ed.handle(Key::Home, &[]);
        ed.handle(Key::Right, &[]);
        ed.handle(Key::CtrlK, &[]);
        assert_eq!(ed.line(), "a");
        ed.handle(Key::End, &[]);
        ed.handle(Key::Delete, &[]);
        assert_eq!(ed.line(), "a");
    }

    #[test]
    fn cancel_and_eof() {
        let mut ed = Editor::new();
        assert_eq!(ed.handle(Key::CtrlD, &[]), Action::Eof);
        type_text(&mut ed, "ls");
        assert_eq!(ed.handle(Key::CtrlC, &[]), Action::Cancel);
        // Ctrl-D na niepustej linii kasuje znak pod kursorem.
        ed.handle(Key::Home, &[]);
        assert_eq!(ed.handle(Key::CtrlD, &[]), Action::None);
        assert_eq!(ed.line(), "s");
    }

    #[test]
    fn history_navigation() {
        let history = vec!["echo a".to_string(), "echo b".to_string()];
        let mut ed = Editor::new();
        type_text(&mut ed, "robocza");
        ed.handle(Key::Up, &history);
        assert_eq!(ed.line(), "echo b");
        ed.handle(Key::Up, &history);
        assert_eq!(ed.line(), "echo a");
        ed.handle(Key::Up, &history);
        assert_eq!(ed.line(), "echo a");
        ed.handle(Key::Down, &history);
        assert_eq!(ed.line(), "echo b");
        ed.handle(Key::Down, &history);
        assert_eq!(ed.line(), "robocza");
    }

    #[test]
    fn escape_decoding() {
        assert_eq!(decode_escape(b"[A"), Some((Key::Up, 2)));
        assert_eq!(decode_escape(b"[D"), Some((Key::Left, 2)));
        assert_eq!(decode_escape(b"[H"), Some((Key::Home, 2)));
        assert_eq!(decode_escape(b"[3~"), Some((Key::Delete, 3)));
        assert_eq!(decode_escape(b"[1~"), Some((Key::Home, 3)));
        assert_eq!(decode_escape(b"[4~"), Some((Key::End, 3)));
        assert_eq!(decode_escape(b"OA"), Some((Key::Up, 2)));
        assert_eq!(decode_escape(b"["), None);
        assert_eq!(decode_escape(b""), None);
    }

    fn test_ctx(dir: &std::path::Path) -> CompletionContext {
        CompletionContext {
            commands: vec!["echo".into(), "exit".into(), "export".into(), "jobs".into()],
            path_dirs: vec![dir.to_string_lossy().to_string()],
            variables: vec!["HOME".into(), "HOSTNAME".into(), "PATH".into()],
            home: Some(dir.to_string_lossy().to_string()),
            history: vec!["cat raport.txt".to_string()],
            packages: vec!["zlom".to_string()],
            man: crate::suggest::ManCompletions::default(),
        }
    }

    #[test]
    fn completion_commands_and_paths() {
        let dir = std::env::temp_dir().join(format!("zlom-comp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("podkatalog")).unwrap();
        std::fs::write(dir.join("plik.txt"), "x").unwrap();
        std::fs::write(dir.join("program"), "x").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.join("program"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        let ctx = test_ctx(&dir);

        // Pierwsze słowo: builtiny + PATH.
        let c = complete("ec", 2, &ctx);
        assert_eq!(c.candidates, vec!["echo"]);
        let c = complete("ex", 2, &ctx);
        assert_eq!(c.candidates, vec!["exit", "export"]);
        assert_eq!(common_prefix(&c.candidates), "ex");
        let c = complete("prog", 4, &ctx);
        assert_eq!(c.candidates, vec!["program"]);
        // Po potoku znów komenda.
        let c = complete("echo x | jo", 11, &ctx);
        assert_eq!(c.candidates, vec!["jobs"]);
        assert_eq!(c.start, 9);
        // Argument: ścieżki, katalog z /.
        let prefix = format!("cat {}/pl", dir.display());
        let c = complete(&prefix, prefix.chars().count(), &ctx);
        assert_eq!(c.candidates, vec![format!("{}/plik.txt", dir.display())]);
        let prefix = format!("cd {}/pod", dir.display());
        let c = complete(&prefix, prefix.chars().count(), &ctx);
        assert_eq!(c.candidates, vec![format!("{}/podkatalog/", dir.display())]);
        // Zmienne.
        let c = complete("echo $HO", 8, &ctx);
        assert_eq!(c.candidates, vec!["$HOME", "$HOSTNAME"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn completion_from_man_pages() {
        let dir = std::env::temp_dir().join(format!("zlom-comp-man-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut ctx = test_ctx(&dir);
        ctx.man = crate::suggest::parse_man_page(
            "zlom",
            ".SH NAZWA\nzlom \\- powłoka\n.SH SKŁADNIA\n\
             .B zlom mux new|attach nazwa\n.br\n\
             .B zlom doctor\n.SH OPCJE\n.TP\n.B \\-\\-sandbox\nopis\n",
        )
        .unwrap();
        // Komenda tylko ze strony man (nie builtin, nie PATH).
        let c = complete("zlo", 3, &ctx);
        assert_eq!(c.candidates, vec!["zlom"]);
        // Subkomenda i podkomenda z man.
        let c = complete("zlom mu", 7, &ctx);
        assert_eq!(c.candidates, vec!["mux"]);
        let c = complete("zlom mux att", 12, &ctx);
        assert_eq!(c.candidates, vec!["attach"]);
        // Flaga tylko z man.
        let c = complete("zlom --sand", 11, &ctx);
        assert_eq!(c.candidates, vec!["--sandbox"]);
        // Duch edytora też korzysta z man.
        let mut ed = Editor::new();
        ed.man_completions = ctx.man.clone();
        type_text(&mut ed, "zlom mux attac");
        assert_eq!(ed.suggestion(&[]).as_deref(), Some("h"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn completion_apply_and_second_tab() {
        let dir = std::env::temp_dir().join(format!("zlom-comp2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = test_ctx(&dir);
        // Jedyny kandydat: uzupełnij + spacja.
        let mut ed = Editor::new();
        type_text(&mut ed, "ec");
        assert_eq!(apply_completion(&mut ed, &ctx), None);
        assert_eq!(ed.line(), "echo ");
        // Wielu kandydatów bez postępu: pierwszy Tab nic, drugi lista.
        let mut ed = Editor::new();
        type_text(&mut ed, "ex");
        assert_eq!(apply_completion(&mut ed, &ctx), None);
        assert_eq!(ed.line(), "ex");
        let listed = apply_completion(&mut ed, &ctx);
        assert_eq!(listed, Some(vec!["exit".to_string(), "export".to_string()]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn suggestion_ghost_and_accept() {
        let history = vec![
            "echo stary".to_string(),
            "git status".to_string(),
            "echo nowy swiat".to_string(),
            "echo wielo\nlinijkowy".to_string(),
        ];
        // Najnowszy pasujący prefiks wygrywa; wielolinijkowy pomijany.
        assert_eq!(
            compute_suggestion("echo ", &history).as_deref(),
            Some("nowy swiat")
        );
        assert_eq!(
            compute_suggestion("git st", &history).as_deref(),
            Some("atus")
        );
        assert_eq!(compute_suggestion("", &history), None);
        assert_eq!(compute_suggestion("echo nowy swiat", &history), None);
        assert_eq!(compute_suggestion("nie-ma", &history), None);

        // Strzałka w prawo na końcu przyjmuje ducha.
        let mut ed = Editor::new();
        for c in "git st".chars() {
            ed.handle(Key::Char(c), &history);
        }
        assert_eq!(ed.suggestion(&history).as_deref(), Some("atus"));
        ed.handle(Key::Right, &history);
        assert_eq!(ed.line(), "git status");
        assert_eq!(ed.pos, ed.buf.len());

        // End przyjmuje; w środku linii ducha nie ma i End tylko przesuwa.
        let mut ed = Editor::new();
        for c in "echo ".chars() {
            ed.handle(Key::Char(c), &history);
        }
        ed.handle(Key::Left, &history);
        assert_eq!(ed.suggestion(&history), None);
        ed.handle(Key::End, &history);
        assert_eq!(ed.line(), "echo ");
        ed.handle(Key::End, &history);
        assert_eq!(ed.line(), "echo nowy swiat");

        // Wyłączone podpowiedzi (ZLOM_NO_SUGGEST=1): brak ducha i przyjęcia.
        let mut ed = Editor::new();
        ed.suggest_enabled = false;
        for c in "git st".chars() {
            ed.handle(Key::Char(c), &history);
        }
        assert_eq!(ed.suggestion(&history), None);
        ed.handle(Key::Right, &history);
        assert_eq!(ed.line(), "git st");
    }

    #[test]
    fn highlight_atom_palette() {
        let mut ctx = test_ctx(std::path::Path::new("/nonexistent"));
        ctx.commands = vec!["echo".to_string()];
        let out = highlight_themed(
            "echo 'x' $HOME 42 # komentarz",
            &ctx,
            Theme::Atom,
            ColorMode::TrueColor,
        );
        assert!(out.contains("38;2;97;175;239"), "komenda blue: {out:?}");
        assert!(out.contains("38;2;152;195;121"), "napis green: {out:?}");
        assert!(out.contains("38;2;224;108;117"), "zmienna red: {out:?}");
        assert!(out.contains("38;2;209;154;102"), "liczba orange: {out:?}");
        assert!(out.contains("3;38;2;92;99;112"), "komentarz: {out:?}");
        assert_eq!(strip_ansi(&out), "echo 'x' $HOME 42 # komentarz");
        let out256 = highlight_themed("echo x", &ctx, Theme::Atom, ColorMode::Ansi256);
        assert!(out256.contains("38;5;"), "{out256:?}");
        // NO_COLOR: atom bez kolorów = legacy ścieżka wyłączona przez
        // colors_enabled; highlight_themed z None daje legacy, więc
        // redraw przy color=false nie woła highlight wcale.
        assert!(!colors_enabled(None, Some("")));
    }

    #[test]
    fn highlight_colors_and_width() {
        let dir = std::env::temp_dir().join(format!("zlom-hl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("program"), "x").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.join("program"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        let ctx = test_ctx(&dir);

        // Istniejąca komenda zielona, nieistniejąca czerwona.
        let out = highlight("echo witaj", &ctx);
        assert!(out.starts_with("\x1b[32mecho\x1b[0m"), "{out:?}");
        let out = highlight("nieistnieje123 arg", &ctx);
        assert!(out.starts_with("\x1b[31mnieistnieje123\x1b[0m"), "{out:?}");
        // Program z PATH zielony; po potoku znów pozycja komendy.
        let out = highlight("program | echo x", &ctx);
        assert!(out.starts_with("\x1b[32mprogram\x1b[0m"), "{out:?}");
        assert!(out.contains("\x1b[35m|\x1b[0m"), "{out:?}");
        assert!(out.contains("\x1b[32mecho\x1b[0m"), "{out:?}");
        // Napisy żółte, zmienne cyjan (też w podwójnym cudzysłowie).
        let out = highlight("echo 'tekst' \"a $HOME b\" $PATH ${HOME}/x $?", &ctx);
        assert!(out.contains("\x1b[33m'tekst'\x1b[0m"), "{out:?}");
        assert!(
            out.contains("\x1b[36m$HOME\x1b[0m") || out.contains("\x1b[36m$HOME\x1b[33m"),
            "{out:?}"
        );
        assert!(out.contains("\x1b[36m$PATH\x1b[0m"), "{out:?}");
        assert!(out.contains("\x1b[36m${HOME}\x1b[0m"), "{out:?}");
        assert!(out.contains("\x1b[36m$?\x1b[0m"), "{out:?}");
        // Operatory magenta, przypisanie przed komendą nie zjada komendy.
        let out = highlight("X=1 echo a && echo b > plik 2>/dev/null", &ctx);
        assert!(out.contains("\x1b[36mX\x1b[0m=1"), "{out:?}");
        assert!(out.contains("\x1b[35m&&\x1b[0m"), "{out:?}");
        assert!(out.contains("\x1b[35m>\x1b[0m"), "{out:?}");
        assert!(out.contains("\x1b[35m2\x1b[0m\x1b[35m>\x1b[0m"), "{out:?}");
        // Komentarz przygaszony.
        let out = highlight("echo x # komentarz", &ctx);
        assert!(out.contains("\x1b[2;90m# komentarz\x1b[0m"), "{out:?}");

        // Szerokość: ANSI nie liczy się do kolumn, tekst wraca 1:1.
        for line in [
            "echo witaj",
            "X=1 program | echo 'a $HOME' > plik # c",
            "nieistnieje \"niedomkniety",
            "echo $((1 + 2)) $(echo x)",
            "",
        ] {
            let highlighted = highlight(line, &ctx);
            assert_eq!(strip_ansi(&highlighted), line, "{highlighted:?}");
            assert_eq!(visible_width(&highlighted), line.chars().count());
        }
        assert_eq!(visible_width("\x1b[1;36mzlom\x1b[0m:~/x$ "), 10);

        // NO_COLOR / ZLOM_NO_COLOR wyłączają.
        assert!(colors_enabled(None, None));
        assert!(!colors_enabled(Some("1"), None));
        assert!(!colors_enabled(None, Some("")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reverse_search_flow() {
        let history = vec![
            "echo alfa".to_string(),
            "git status".to_string(),
            "echo beta".to_string(),
            "ls -la".to_string(),
        ];
        let mut ed = Editor::new();
        for c in "robocza".chars() {
            ed.handle(Key::Char(c), &history);
        }
        // Ctrl-R: tryb wyszukiwania, puste zapytanie bez dopasowania.
        ed.handle(Key::CtrlR, &history);
        let search = ed.reverse.as_ref().unwrap();
        assert_eq!(search.query, "");
        assert_eq!(search.match_index, None);
        assert_eq!(search.prompt(&history), "(reverse-i-search)`': ");
        // Pisanie filtruje do najnowszego dopasowania.
        for c in "echo".chars() {
            ed.handle(Key::Char(c), &history);
        }
        let search = ed.reverse.as_ref().unwrap();
        assert_eq!(search.match_index, Some(2));
        assert_eq!(
            search.prompt(&history),
            "(reverse-i-search)`echo': echo beta"
        );
        // Kolejny Ctrl-R: starsze dopasowanie; następny: zostaje.
        ed.handle(Key::CtrlR, &history);
        assert_eq!(ed.reverse.as_ref().unwrap().match_index, Some(0));
        ed.handle(Key::CtrlR, &history);
        assert_eq!(ed.reverse.as_ref().unwrap().match_index, Some(0));
        // Backspace zawęża zapytanie i szuka od nowa.
        ed.handle(Key::Backspace, &history);
        assert_eq!(ed.reverse.as_ref().unwrap().query, "ech");
        assert_eq!(ed.reverse.as_ref().unwrap().match_index, Some(2));
        // Enter wykonuje dopasowanie.
        assert_eq!(ed.handle(Key::Enter, &history), Action::Submit);
        assert_eq!(ed.line(), "echo beta");
        assert!(ed.reverse.is_none());
    }

    #[test]
    fn reverse_search_cancel_and_accept_for_editing() {
        let history = vec!["echo alfa".to_string(), "ls -la".to_string()];
        // Esc przywraca oryginalną linię.
        let mut ed = Editor::new();
        for c in "oryginal".chars() {
            ed.handle(Key::Char(c), &history);
        }
        ed.handle(Key::CtrlR, &history);
        for c in "ls".chars() {
            ed.handle(Key::Char(c), &history);
        }
        assert_eq!(ed.reverse.as_ref().unwrap().match_index, Some(1));
        ed.handle(Key::Escape, &history);
        assert!(ed.reverse.is_none());
        assert_eq!(ed.line(), "oryginal");
        // Ctrl-G tak samo.
        ed.handle(Key::CtrlR, &history);
        ed.handle(Key::Char('l'), &history);
        ed.handle(Key::CtrlG, &history);
        assert_eq!(ed.line(), "oryginal");
        // Strzałka przyjmuje dopasowanie do edycji (i działa jak strzałka).
        ed.handle(Key::CtrlR, &history);
        for c in "echo".chars() {
            ed.handle(Key::Char(c), &history);
        }
        ed.handle(Key::Left, &history);
        assert!(ed.reverse.is_none());
        assert_eq!(ed.line(), "echo alfa");
        assert_eq!(ed.pos, ed.buf.len() - 1);
        // Brak dopasowania: prompt failed, Enter nie wychodzi z trybu.
        ed.handle(Key::CtrlR, &history);
        for c in "zzz".chars() {
            ed.handle(Key::Char(c), &history);
        }
        let search = ed.reverse.as_ref().unwrap();
        assert_eq!(search.match_index, None);
        assert_eq!(search.prompt(&history), "(failed reverse-i-search)`zzz': ");
        assert_eq!(ed.handle(Key::Enter, &history), Action::None);
        assert!(ed.reverse.is_some());
        ed.handle(Key::CtrlC, &history);
        assert!(ed.reverse.is_none());
        assert_eq!(ed.line(), "echo alfa");
    }
    #[test]
    fn decode_csi_with_modifiers_consumes_whole_sequence() {
        // Ctrl+strzałki: ruch o słowo, bez wycieku "5D"/"5C" do linii.
        assert_eq!(decode_escape(b"[1;5D"), Some((Key::WordLeft, 5)));
        assert_eq!(decode_escape(b"[1;5C"), Some((Key::WordRight, 5)));
        assert_eq!(decode_escape(b"[1;3D"), Some((Key::WordLeft, 5)));
        assert_eq!(decode_escape(b"[3;5~"), Some((Key::Delete, 5)));
        assert_eq!(decode_escape(b"[200~"), Some((Key::PasteStart, 5)));
        assert_eq!(decode_escape(b"[201~"), Some((Key::PasteEnd, 5)));
        assert_eq!(decode_escape(b"[Z"), Some((Key::Unknown, 2)));
        assert_eq!(decode_escape(b"[11~"), Some((Key::Unknown, 4)));
        // Raport myszy SGR dekoduje się do Key::Mouse (osobny test
        // niżej), a niepoprawny jest konsumowany jako Unknown.
        assert_eq!(decode_escape(b"[<0;0;20M"), Some((Key::Unknown, 9)));
        assert_eq!(decode_escape(b"[A"), Some((Key::Up, 2)));
        // Niedokończona sekwencja: czekamy na resztę.
        assert_eq!(decode_escape(b"["), None);
        assert_eq!(decode_escape(b"[1;"), None);
        assert_eq!(decode_escape(b"[200"), None);
        // Alt+b/f/d, Alt+Backspace.
        assert_eq!(decode_escape(b"b"), Some((Key::WordLeft, 1)));
        assert_eq!(decode_escape(b"f"), Some((Key::WordRight, 1)));
        assert_eq!(decode_escape(b"d"), Some((Key::DeleteWord, 1)));
        assert_eq!(decode_escape(&[0x7f]), Some((Key::CtrlW, 1)));
    }

    #[test]
    fn word_motion_and_delete() {
        let mut ed = Editor::new();
        type_text(&mut ed, "echo  alfa\tbeta");
        ed.handle(Key::WordLeft, &[]);
        assert_eq!(ed.pos, 11);
        ed.handle(Key::WordLeft, &[]);
        assert_eq!(ed.pos, 6);
        ed.handle(Key::WordRight, &[]);
        assert_eq!(ed.pos, 10);
        ed.handle(Key::DeleteWord, &[]);
        assert_eq!(ed.line(), "echo  alfa");
        // Ctrl-W zjada też tabulatory.
        let mut ed = Editor::new();
        type_text(&mut ed, "echo\talfa  ");
        ed.handle(Key::CtrlW, &[]);
        assert_eq!(ed.line(), "echo\t");
    }

    #[test]
    fn history_index_clamped_and_pos_clamped() {
        let history = vec!["jeden".to_string(), "dwa".to_string()];
        let mut ed = Editor::new();
        ed.handle(Key::Up, &history);
        ed.handle(Key::Up, &history);
        assert_eq!(ed.line(), "jeden");
        // Historia skurczona pod edytorem nie panikuje.
        ed.handle(Key::Up, &[]);
        ed.handle(Key::Down, &[]);
        let mut ed = Editor::new();
        type_text(&mut ed, "abc");
        ed.pos = 999;
        ed.handle(Key::Backspace, &[]);
        assert_eq!(ed.line(), "ab");
    }

    fn mouse(button: u16, x: usize, y: usize, pressed: bool) -> MouseEvent {
        MouseEvent {
            button,
            x,
            y,
            pressed,
        }
    }

    #[test]
    fn mouse_decode_sgr() {
        assert_eq!(
            decode_escape(b"[<0;10;20M"),
            Some((Key::Mouse(mouse(0, 10, 20, true)), 10))
        );
        assert_eq!(
            decode_escape(b"[<0;10;20m"),
            Some((Key::Mouse(mouse(0, 10, 20, false)), 10))
        );
        assert_eq!(
            decode_escape(b"[<65;1;1M"),
            Some((Key::Mouse(mouse(65, 1, 1, true)), 9))
        );
        // Niedokończony raport: czekamy na resztę bajtów.
        assert_eq!(decode_escape(b"[<0;10"), None);
        assert_eq!(decode_escape(b"[<"), None);
    }

    #[test]
    fn mouse_click_places_cursor() {
        // Prompt "> " (szerokość 2) w wierszu 5, terminal 80 kolumn.
        let mut ed = Editor::new();
        type_text(&mut ed, "echo abcdef");
        // Kolumna 8 = pozycja 5 (8-1-2), klik w prompt = początek,
        // klik za końcem linii przycina do końca.
        ed.handle_mouse(mouse(0, 8, 5, true), 2, 80, Some(5), &[], 0);
        assert_eq!(ed.pos, 5);
        ed.handle_mouse(mouse(0, 8, 5, false), 2, 80, Some(5), &[], 50);
        assert_eq!(ed.pos, 5);
        ed.handle_mouse(mouse(0, 1, 5, true), 2, 80, Some(5), &[], 1000);
        assert_eq!(ed.pos, 0);
        ed.handle_mouse(mouse(0, 1, 5, false), 2, 80, Some(5), &[], 1050);
        ed.handle_mouse(mouse(0, 79, 5, true), 2, 80, Some(5), &[], 2000);
        assert_eq!(ed.pos, ed.buf.len());
        ed.handle_mouse(mouse(0, 79, 5, false), 2, 80, Some(5), &[], 2050);
        // Klik nad promptem ignorujemy.
        ed.handle_mouse(mouse(0, 8, 4, true), 2, 80, Some(5), &[], 3000);
        assert_eq!(ed.pos, ed.buf.len());
        ed.handle_mouse(mouse(0, 8, 4, false), 2, 80, Some(5), &[], 3050);
        assert_eq!(ed.pos, ed.buf.len());
        // Bez znanego wiersza promptu liczy się tylko kolumna.
        ed.handle_mouse(mouse(0, 5, 99, true), 2, 80, None, &[], 4000);
        assert_eq!(ed.pos, 2);
    }

    #[test]
    fn mouse_click_wrapped_line() {
        // Terminal 10 kolumn, prompt 2: pierwszy wiersz mieści
        // 8 znaków linii, drugi zaczyna się od pozycji 8.
        let mut ed = Editor::new();
        type_text(&mut ed, "0123456789abcdefghij");
        ed.handle_mouse(mouse(0, 3, 6, true), 2, 10, Some(5), &[], 0);
        assert_eq!(ed.pos, 10); // 1*10 + (3-1) - 2
        ed.handle_mouse(mouse(0, 1, 6, false), 2, 10, Some(5), &[], 50);
        ed.handle_mouse(mouse(0, 1, 6, true), 2, 10, Some(5), &[], 1000);
        assert_eq!(ed.pos, 8); // początek drugiego wiersza
        ed.handle_mouse(mouse(0, 1, 6, false), 2, 10, Some(5), &[], 1050);
        ed.handle_mouse(mouse(0, 10, 7, true), 2, 10, Some(5), &[], 2000);
        assert_eq!(ed.pos, 20); // 2*10 + 9 - 2 = 27, przycięte do 20
    }

    #[test]
    fn mouse_drag_selects_and_copies() {
        let mut ed = Editor::new();
        type_text(&mut ed, "echo abc");
        // Naciśnięcie na pozycji 0, wolne przeciągnięcie do 4
        // (1000 ms: zaznaczanie, nie swipe), puszczenie kopiuje.
        ed.handle_mouse(mouse(0, 3, 1, true), 2, 80, Some(1), &[], 0);
        ed.handle_mouse(mouse(32, 7, 1, true), 2, 80, Some(1), &[], 500);
        assert_eq!(ed.selection, Some((0, 4)));
        assert_eq!(ed.pos, 4);
        ed.handle_mouse(mouse(0, 7, 1, false), 2, 80, Some(1), &[], 1000);
        assert_eq!(ed.pending_copy.as_deref(), Some("echo"));
        // Zaznaczenie zostaje; pisanie je zastępuje.
        ed.handle(Key::Char('X'), &[]);
        assert_eq!(ed.line(), "X abc");
        assert_eq!(ed.selection, None);
        // Przeciągnięcie w lewo też zaznacza (kotwica po prawej),
        // Backspace kasuje tylko zaznaczenie.
        ed.handle_mouse(mouse(0, 5, 1, true), 2, 80, Some(1), &[], 2000);
        ed.handle_mouse(mouse(32, 3, 1, true), 2, 80, Some(1), &[], 2100);
        assert_eq!(ed.selection, Some((0, 2)));
        ed.handle_mouse(mouse(0, 3, 1, false), 2, 80, Some(1), &[], 2200);
        assert_eq!(ed.pending_copy.as_deref(), Some("X "));
        ed.handle(Key::Backspace, &[]);
        assert_eq!(ed.line(), "abc");
        // Delete kasuje zaznaczenie bez znaku za nim.
        ed.handle_mouse(mouse(0, 3, 1, true), 2, 80, Some(1), &[], 3000);
        ed.handle_mouse(mouse(32, 5, 1, true), 2, 80, Some(1), &[], 3100);
        ed.handle_mouse(mouse(0, 5, 1, false), 2, 80, Some(1), &[], 3200);
        assert_eq!(ed.selection, Some((0, 2)));
        ed.handle(Key::Delete, &[]);
        assert_eq!(ed.line(), "c");
    }

    #[test]
    fn mouse_double_tap_and_long_press_select_word() {
        let mut ed = Editor::new();
        type_text(&mut ed, "echo abc def");
        // Podwójne stuknięcie w "abc" (pozycja 6 = kolumna 9):
        // zaznacza słowo i kopiuje.
        for (press, release) in [(0, 50), (150, 200)] {
            ed.handle_mouse(mouse(0, 9, 1, true), 2, 80, Some(1), &[], press);
            ed.handle_mouse(mouse(0, 9, 1, false), 2, 80, Some(1), &[], release);
        }
        assert_eq!(ed.selection, Some((5, 8)));
        assert_eq!(ed.pending_copy.as_deref(), Some("abc"));
        // Długie przytrzymanie zaznacza słowo bez kopiowania.
        ed.pending_copy = None;
        ed.handle_mouse(mouse(0, 12, 1, true), 2, 80, Some(1), &[], 1000);
        ed.handle_mouse(mouse(0, 12, 1, false), 2, 80, Some(1), &[], 1700);
        assert_eq!(ed.selection, Some((9, 12)));
        assert_eq!(ed.pending_copy, None);
    }

    #[test]
    fn mouse_wheel_history() {
        let history: Vec<String> = (0..7).map(|i| format!("cmd{i}")).collect();
        let mut ed = Editor::new();
        type_text(&mut ed, "robocza");
        // Kółko w górę = starszy wpis, w dół = nowszy / robocza.
        ed.handle_mouse(mouse(64, 1, 1, true), 2, 80, Some(1), &history, 0);
        assert_eq!(ed.line(), "cmd6");
        ed.handle_mouse(mouse(64, 1, 1, true), 2, 80, Some(1), &history, 10);
        assert_eq!(ed.line(), "cmd5");
        ed.handle_mouse(mouse(65, 1, 1, true), 2, 80, Some(1), &history, 20);
        assert_eq!(ed.line(), "cmd6");
        ed.handle_mouse(mouse(65, 1, 1, true), 2, 80, Some(1), &history, 30);
        assert_eq!(ed.line(), "robocza");
        // Shift+kółko = 5 wpisów naraz (64+4 / 65+4).
        ed.handle_mouse(mouse(68, 1, 1, true), 2, 80, Some(1), &history, 40);
        assert_eq!(ed.line(), "cmd2");
        ed.handle_mouse(mouse(69, 1, 1, true), 2, 80, Some(1), &history, 50);
        assert_eq!(ed.line(), "robocza");
    }

    #[test]
    fn mouse_swipe_history_and_words() {
        let history = vec!["echo a".to_string(), "echo b".to_string()];
        let mut ed = Editor::new();
        type_text(&mut ed, "robocza");
        // Szybkie przesunięcie palcem w górę = starszy wpis,
        // w dół = nowszy / linia robocza.
        ed.handle_mouse(mouse(0, 10, 10, true), 2, 80, Some(1), &history, 0);
        ed.handle_mouse(mouse(32, 10, 7, true), 2, 80, Some(1), &history, 50);
        ed.handle_mouse(mouse(0, 10, 5, false), 2, 80, Some(1), &history, 100);
        assert_eq!(ed.line(), "echo b");
        assert_eq!(ed.selection, None);
        ed.handle_mouse(mouse(0, 10, 5, true), 2, 80, Some(1), &history, 1000);
        ed.handle_mouse(mouse(0, 10, 10, false), 2, 80, Some(1), &history, 1100);
        assert_eq!(ed.line(), "robocza");
        // Swipe w lewo/prawo = ruch o słowo.
        let mut ed = Editor::new();
        type_text(&mut ed, "echo alfa beta");
        ed.handle_mouse(mouse(0, 20, 1, true), 2, 80, Some(1), &[], 0);
        ed.handle_mouse(mouse(0, 14, 1, false), 2, 80, Some(1), &[], 100);
        assert_eq!(ed.pos, 10);
        ed.handle_mouse(mouse(0, 8, 1, true), 2, 80, Some(1), &[], 1000);
        ed.handle_mouse(mouse(0, 14, 1, false), 2, 80, Some(1), &[], 1100);
        assert_eq!(ed.pos, 9);
    }

    #[test]
    fn mouse_right_click_suggestion_or_word() {
        let history = vec!["echo abc".to_string()];
        let mut ed = Editor::new();
        type_text(&mut ed, "echo a");
        // Duch podpowiedzi widoczny: prawy klik go przyjmuje.
        ed.handle_mouse(mouse(2, 9, 1, true), 2, 80, Some(1), &history, 0);
        assert_eq!(ed.line(), "echo abc");
        // Bez ducha (kursor w środku linii): zaznacza słowo.
        ed.handle(Key::Home, &history);
        ed.handle_mouse(mouse(2, 4, 1, true), 2, 80, Some(1), &history, 1000);
        assert_eq!(ed.selection, Some((0, 4)));
    }

    #[test]
    fn cpr_parse_and_prompt_row() {
        assert_eq!(parse_cpr(b"[12;3R"), Some(12));
        assert_eq!(parse_cpr(b"[1;1R"), Some(1));
        assert_eq!(parse_cpr(b"[A"), None);
        assert_eq!(parse_cpr(b"[0;1R"), None);
        // Kursor na początku linii: wiersz promptu = wiersz kursora.
        assert_eq!(prompt_row_from_cursor(5, 2, 0, 80), 5);
        // Linia zawinięta: prompt 2 + 20 znaków przy 10 kolumnach
        // = kursor 2 wiersze niżej niż prompt.
        assert_eq!(prompt_row_from_cursor(7, 2, 20, 10), 5);
        // Pełen wiersz (odroczone zawijanie) to jeszcze ten sam.
        assert_eq!(prompt_row_from_cursor(5, 2, 8, 10), 5);
    }
}
