//! Silnik gry ZLOM-CLOVER — automat demo 5x3, 25 linii.
//!
//! WYŁĄCZNIE tryb demo na wirtualne kredyty: zero prawdziwych
//! pieniędzy, depozytów, wypłat i linków do kasyn. Mechanika
//! własna (inspirowana wideo Armaniego), symbole tekstowe/emoji.
//!
//! Zasady w skrócie:
//! - 5 bębnów x 3 rzędy, 25 linii wypłat od lewej (patrz `LINES`),
//! - WILD (koniczyna) zastępuje zwykłe symbole, WILD x2 podwaja
//!   wygraną linii, w której bierze udział,
//! - koniczynka (symbol zbierany) na pasku: 3 koniczynki = +3
//!   darmowe spiny (free spins, licznik i łączna wygrana bonusu),
//! - 6+ kul bonusowych = HOLD AND WIN: kule blokują się, 3 respiny,
//!   każda nowa kula resetuje licznik respinów; wartości kul i
//!   jackpoty demo (mini/minor/major/grand) jako mnożniki zakładu.

use std::path::{Path, PathBuf};

pub const REELS: usize = 5;
pub const ROWS: usize = 3;
pub const LINE_COUNT: usize = 25;
pub const START_BALANCE: i64 = 10_000;
pub const MIN_BET: i64 = 25;
pub const MAX_BET: i64 = 2_500;
pub const BET_STEP: i64 = 25;
pub const DEFAULT_BET: i64 = 100;
pub const CLOVERS_FOR_FREE_SPINS: u32 = 3;
pub const FREE_SPINS_AWARD: u32 = 3;
pub const HOLD_TRIGGER_BALLS: usize = 6;
pub const HOLD_RESPINS: u32 = 3;

/// Jackpoty demo: (nazwa, mnożnik całkowitego zakładu).
pub const JACKPOTS: [(&str, i64); 4] =
    [("MINI", 10), ("MINOR", 25), ("MAJOR", 100), ("GRAND", 500)];

/// 25 linii wypłat: dla każdego bębna numer rzędu (0=góra, 1=środek,
/// 2=dół). Wygrana liczy się od lewego bębna, min. 3 symbole.
pub const LINES: [[usize; REELS]; LINE_COUNT] = [
    [1, 1, 1, 1, 1],
    [0, 0, 0, 0, 0],
    [2, 2, 2, 2, 2],
    [0, 1, 2, 1, 0],
    [2, 1, 0, 1, 2],
    [0, 0, 1, 0, 0],
    [2, 2, 1, 2, 2],
    [1, 0, 0, 0, 1],
    [1, 2, 2, 2, 1],
    [1, 0, 1, 0, 1],
    [1, 2, 1, 2, 1],
    [0, 1, 1, 1, 0],
    [2, 1, 1, 1, 2],
    [0, 1, 0, 1, 0],
    [2, 1, 2, 1, 2],
    [1, 1, 0, 1, 1],
    [1, 1, 2, 1, 1],
    [0, 2, 0, 2, 0],
    [2, 0, 2, 0, 2],
    [0, 2, 2, 2, 0],
    [2, 0, 0, 0, 2],
    [1, 0, 2, 0, 1],
    [1, 2, 0, 2, 1],
    [0, 0, 2, 0, 0],
    [2, 2, 0, 2, 2],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Symbol {
    Nine,
    Ten,
    Jack,
    Queen,
    King,
    Ace,
    Mug,
    Pipe,
    Hat,
    Horseshoe,
    Wild,
    Wild2,
    Ball,
    Clover,
}

impl Symbol {
    pub const PAYING: [Symbol; 10] = [
        Symbol::Nine,
        Symbol::Ten,
        Symbol::Jack,
        Symbol::Queen,
        Symbol::King,
        Symbol::Ace,
        Symbol::Mug,
        Symbol::Pipe,
        Symbol::Hat,
        Symbol::Horseshoe,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Symbol::Nine => "9",
            Symbol::Ten => "10",
            Symbol::Jack => "J",
            Symbol::Queen => "Q",
            Symbol::King => "K",
            Symbol::Ace => "A",
            Symbol::Mug => "kufel",
            Symbol::Pipe => "fajka",
            Symbol::Hat => "kapelusz",
            Symbol::Horseshoe => "podkowa",
            Symbol::Wild => "WILD",
            Symbol::Wild2 => "WILD x2",
            Symbol::Ball => "kula",
            Symbol::Clover => "koniczynka",
        }
    }

    /// Etykieta do siatki terminalowej (stała szerokość wizualna ~4).
    pub fn label(self) -> &'static str {
        match self {
            Symbol::Nine => " 9  ",
            Symbol::Ten => " 10 ",
            Symbol::Jack => " J  ",
            Symbol::Queen => " Q  ",
            Symbol::King => " K  ",
            Symbol::Ace => " A  ",
            Symbol::Mug => "🍺  ",
            Symbol::Pipe => "🪈  ",
            Symbol::Hat => "🎩  ",
            Symbol::Horseshoe => "🧲  ",
            Symbol::Wild => "☘️W ",
            Symbol::Wild2 => "☘️x2",
            Symbol::Ball => "🔨  ",
            Symbol::Clover => "🍀  ",
        }
    }

    pub fn is_wild(self) -> bool {
        matches!(self, Symbol::Wild | Symbol::Wild2)
    }

    /// Wypłata za 3/4/5 symboli jako mnożnik zakładu na linię
    /// (zakład całkowity / 25 linii). Tylko symbole płacące.
    pub fn paytable(self) -> Option<[i64; 3]> {
        Some(match self {
            Symbol::Nine | Symbol::Ten => [8, 24, 60],
            Symbol::Jack | Symbol::Queen => [12, 36, 88],
            Symbol::King | Symbol::Ace => [16, 48, 120],
            Symbol::Mug => [24, 64, 180],
            Symbol::Pipe => [32, 88, 272],
            Symbol::Hat => [48, 136, 448],
            Symbol::Horseshoe => [80, 240, 760],
            _ => return None,
        })
    }

    /// Waga losowania na jedną komórkę (suma 106). Strojenie pod
    /// symulowany RTP demo ok. 88% (patrz `simulate`).
    fn weight(self) -> u32 {
        match self {
            Symbol::Nine => 14,
            Symbol::Ten => 13,
            Symbol::Jack => 12,
            Symbol::Queen => 11,
            Symbol::King => 10,
            Symbol::Ace => 9,
            Symbol::Mug => 7,
            Symbol::Pipe => 6,
            Symbol::Hat => 5,
            Symbol::Horseshoe => 4,
            Symbol::Wild => 3,
            Symbol::Wild2 => 1,
            Symbol::Ball => 10,
            Symbol::Clover => 1,
        }
    }

    const ALL: [Symbol; 14] = [
        Symbol::Nine,
        Symbol::Ten,
        Symbol::Jack,
        Symbol::Queen,
        Symbol::King,
        Symbol::Ace,
        Symbol::Mug,
        Symbol::Pipe,
        Symbol::Hat,
        Symbol::Horseshoe,
        Symbol::Wild,
        Symbol::Wild2,
        Symbol::Ball,
        Symbol::Clover,
    ];
}

/// Siatka: `grid[bęben][rząd]`.
pub type Grid = [[Symbol; ROWS]; REELS];

/// Własny RNG (xoshiro256** na ziarnie splitmix64), zero zależności.
/// Seed z systemu (czas + pid + /dev/urandom), `--seed` do testów.
pub struct Rng {
    s: [u64; 4],
}

impl Rng {
    pub fn from_seed(seed: u64) -> Self {
        let mut z = seed;
        let mut next = move || {
            z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = z;
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            x ^ (x >> 31)
        };
        Rng {
            s: [next(), next(), next(), next()],
        }
    }

    pub fn from_system() -> Self {
        let mut seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x0C10_FE12);
        seed ^= (std::process::id() as u64) << 32;
        if let Ok(bytes) = std::fs::read("/dev/urandom") {
            if bytes.len() >= 8 {
                seed ^= u64::from_le_bytes(bytes[..8].try_into().unwrap());
            }
        }
        Self::from_seed(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        let result = (self.s[1].wrapping_mul(5)).rotate_left(7).wrapping_mul(9);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        result
    }

    /// Liczba z przedziału `0..n` (n > 0), odrzucanie reszty modulo.
    pub fn below(&mut self, n: u32) -> u32 {
        let n = n as u64;
        let zone = u64::MAX - (u64::MAX % n);
        loop {
            let x = self.next_u64();
            if x < zone {
                return (x % n) as u32;
            }
        }
    }

    pub fn symbol(&mut self) -> Symbol {
        let total: u32 = Symbol::ALL.iter().map(|s| s.weight()).sum();
        let mut roll = self.below(total);
        for sym in Symbol::ALL {
            if roll < sym.weight() {
                return sym;
            }
            roll -= sym.weight();
        }
        Symbol::Nine
    }

    pub fn grid(&mut self) -> Grid {
        let mut grid = [[Symbol::Nine; ROWS]; REELS];
        for reel in grid.iter_mut() {
            for cell in reel.iter_mut() {
                *cell = self.symbol();
            }
        }
        grid
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LineWin {
    pub line: usize, // 1..=25
    pub symbol: Symbol,
    pub count: usize,
    pub multiplier: i64, // 1 albo 2 (WILD x2)
    pub amount: i64,     // kredyty
}

/// Ewaluacja 25 linii: od lewej, min. 3, WILD zastępuje zwykłe
/// symbole, WILD x2 w wygrywającym ciągu podwaja wygraną linii.
/// Na linię płaci tylko najlepszy symbol.
pub fn evaluate(grid: &Grid, bet: i64) -> Vec<LineWin> {
    let line_bet = (bet / LINE_COUNT as i64).max(1);
    let mut wins = Vec::new();
    for (idx, line) in LINES.iter().enumerate() {
        let cells: Vec<Symbol> = (0..REELS).map(|r| grid[r][line[r]]).collect();
        let mut best: Option<LineWin> = None;
        for sym in Symbol::PAYING {
            let mut count = 0;
            let mut multiplier = 1;
            for cell in &cells {
                if *cell == sym || cell.is_wild() {
                    count += 1;
                    if *cell == Symbol::Wild2 {
                        multiplier = 2;
                    }
                } else {
                    break;
                }
            }
            if count >= 3 {
                let amount = sym.paytable().unwrap()[count - 3] * line_bet * multiplier;
                if best.as_ref().map(|b| amount > b.amount).unwrap_or(true) {
                    best = Some(LineWin {
                        line: idx + 1,
                        symbol: sym,
                        count,
                        multiplier,
                        amount,
                    });
                }
            }
        }
        if let Some(win) = best {
            wins.push(win);
        }
    }
    wins
}

pub fn count_symbol(grid: &Grid, sym: Symbol) -> usize {
    grid.iter().flatten().filter(|c| **c == sym).count()
}

/// Wartość kuli HOLD AND WIN: mnożnik zakładu albo jackpot demo.
#[derive(Debug, Clone, PartialEq)]
pub struct BallValue {
    pub multiplier: i64,
    pub jackpot: Option<&'static str>,
}

pub fn ball_value(rng: &mut Rng) -> BallValue {
    // Rzadkie jackpoty, reszta zwykłe mnożniki 1..15.
    let roll = rng.below(1000);
    let jackpot = match roll {
        0..=4 => Some(JACKPOTS[3]),    // GRAND 0,5%
        5..=19 => Some(JACKPOTS[2]),   // MAJOR 1,5%
        20..=59 => Some(JACKPOTS[1]),  // MINOR 4%
        60..=139 => Some(JACKPOTS[0]), // MINI 8%
        _ => None,
    };
    if let Some((name, mult)) = jackpot {
        return BallValue {
            multiplier: mult,
            jackpot: Some(name),
        };
    }
    const VALUES: [i64; 11] = [1, 1, 2, 2, 3, 3, 5, 5, 8, 10, 15];
    BallValue {
        multiplier: VALUES[rng.below(VALUES.len() as u32) as usize],
        jackpot: None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HoldOutcome {
    /// Zablokowane kule: (bęben, rząd, wartość) w kolejności wypadnięcia.
    pub locked: Vec<(usize, usize, BallValue)>,
    /// Siatki kolejnych respinów (tylko nowe kule mają znaczenie).
    pub respin_grids: Vec<Grid>,
    pub filled_all: bool,
    pub total_multiplier: i64,
    pub amount: i64,
}

/// HOLD AND WIN: startowe kule z siatki blokują się, 3 respiny,
/// każda nowa kula dokłada się i resetuje licznik respinów do 3.
/// Pełna plansza (15 kul) dokłada GRAND.
pub fn play_hold_and_win(grid: &Grid, bet: i64, rng: &mut Rng) -> HoldOutcome {
    let mut locked: Vec<(usize, usize, BallValue)> = Vec::new();
    for (reel, column) in grid.iter().enumerate() {
        for (row, cell) in column.iter().enumerate() {
            if *cell == Symbol::Ball {
                locked.push((reel, row, ball_value(rng)));
            }
        }
    }
    let mut respin_grids = Vec::new();
    let mut respins = HOLD_RESPINS;
    while respins > 0 && locked.len() < REELS * ROWS {
        respins -= 1;
        let fresh = rng.grid();
        let mut landed = false;
        for (reel, column) in fresh.iter().enumerate() {
            for (row, cell) in column.iter().enumerate() {
                if *cell == Symbol::Ball && !locked.iter().any(|(r, w, _)| *r == reel && *w == row)
                {
                    locked.push((reel, row, ball_value(rng)));
                    landed = true;
                }
            }
        }
        respin_grids.push(fresh);
        if landed {
            respins = HOLD_RESPINS;
        }
    }
    let filled_all = locked.len() >= REELS * ROWS;
    let mut total_multiplier: i64 = locked.iter().map(|(_, _, v)| v.multiplier).sum();
    if filled_all {
        total_multiplier += JACKPOTS[3].1;
    }
    HoldOutcome {
        locked,
        respin_grids,
        filled_all,
        total_multiplier,
        amount: total_multiplier * bet,
    }
}

/// Trwały stan gry demo (`~/.zlom-clover/state.rdza`, 0600).
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub balance: i64,
    pub bet: i64,
    pub clovers: u32, // pasek koniczynek 0..2 (3 = +3 spiny i reset)
    pub free_spins_left: u32,
    pub free_spins_total: u32, // w bieżącym bonusie (do licznika x/y)
    pub free_spins_win: i64,   // łączna wygrana bieżącego bonusu
    pub total_spins: u64,
    pub total_wagered: i64,
    pub total_won: i64,
    pub biggest_win: i64,
}

impl Default for State {
    fn default() -> Self {
        State {
            balance: START_BALANCE,
            bet: DEFAULT_BET,
            clovers: 0,
            free_spins_left: 0,
            free_spins_total: 0,
            free_spins_win: 0,
            total_spins: 0,
            total_wagered: 0,
            total_won: 0,
            biggest_win: 0,
        }
    }
}

impl State {
    pub fn state_path() -> PathBuf {
        if let Ok(p) = std::env::var("ZLOM_CLOVER_STATE") {
            return PathBuf::from(p);
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        Path::new(&home).join(".zlom-clover").join("state.rdza")
    }

    pub fn load() -> State {
        Self::load_from(&Self::state_path())
    }

    pub fn load_from(path: &Path) -> State {
        let Ok(text) = std::fs::read_to_string(path) else {
            return State::default();
        };
        let mut state = State::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "balance" => state.balance = value.parse().unwrap_or(state.balance),
                "bet" => state.bet = clamp_bet(value.parse().unwrap_or(state.bet)),
                "clovers" => state.clovers = value.parse().unwrap_or(0),
                "free_spins_left" => state.free_spins_left = value.parse().unwrap_or(0),
                "free_spins_total" => state.free_spins_total = value.parse().unwrap_or(0),
                "free_spins_win" => state.free_spins_win = value.parse().unwrap_or(0),
                "total_spins" => state.total_spins = value.parse().unwrap_or(0),
                "total_wagered" => state.total_wagered = value.parse().unwrap_or(0),
                "total_won" => state.total_won = value.parse().unwrap_or(0),
                "biggest_win" => state.biggest_win = value.parse().unwrap_or(0),
                _ => {}
            }
        }
        state
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&Self::state_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            set_perms(dir, 0o700);
        }
        let text = format!(
            "# zlom-clover stan gry DEMO (wirtualne kredyty)\nbalance={}\nbet={}\nclovers={}\nfree_spins_left={}\nfree_spins_total={}\nfree_spins_win={}\ntotal_spins={}\ntotal_wagered={}\ntotal_won={}\nbiggest_win={}\n",
            self.balance,
            self.bet,
            self.clovers,
            self.free_spins_left,
            self.free_spins_total,
            self.free_spins_win,
            self.total_spins,
            self.total_wagered,
            self.total_won,
            self.biggest_win
        );
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
        set_perms(&tmp, 0o600);
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))?;
        set_perms(path, 0o600);
        Ok(())
    }
}

fn set_perms(path: &Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
}

pub fn clamp_bet(bet: i64) -> i64 {
    let snapped = (bet / BET_STEP) * BET_STEP;
    snapped.clamp(MIN_BET, MAX_BET)
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpinOutcome {
    pub grid: Grid,
    pub bet: i64,
    pub was_free: bool,
    pub line_wins: Vec<LineWin>,
    pub line_win_total: i64,
    pub clovers_found: usize,
    pub free_spins_awarded: u32,
    pub hold: Option<HoldOutcome>,
    pub total_win: i64,
}

/// Jeden spin na stanie: pobiera zakład (poza free spinem),
/// ewaluuje linie, zbiera koniczynki (+3 spiny za 3), odpala
/// HOLD AND WIN przy 6+ kulach, aktualizuje balans i statystyki.
pub fn play_spin(state: &mut State, rng: &mut Rng) -> Result<SpinOutcome, String> {
    let bet = clamp_bet(state.bet);
    state.bet = bet;
    let was_free = state.free_spins_left > 0;
    if was_free {
        state.free_spins_left -= 1;
    } else {
        if state.balance < bet {
            return Err(format!(
                "brak kredytów demo: balans {}, zakład {} (reset: zlom-clover reset)",
                state.balance, bet
            ));
        }
        state.balance -= bet;
        state.total_wagered += bet;
    }
    state.total_spins += 1;

    let grid = rng.grid();
    let line_wins = evaluate(&grid, bet);
    let line_win_total: i64 = line_wins.iter().map(|w| w.amount).sum();

    let clovers_found = count_symbol(&grid, Symbol::Clover);
    state.clovers += clovers_found as u32;
    let mut free_spins_awarded = 0;
    while state.clovers >= CLOVERS_FOR_FREE_SPINS {
        state.clovers -= CLOVERS_FOR_FREE_SPINS;
        free_spins_awarded += FREE_SPINS_AWARD;
    }
    if free_spins_awarded > 0 {
        if state.free_spins_left == 0 && !was_free {
            state.free_spins_total = 0;
            state.free_spins_win = 0;
        }
        state.free_spins_left += free_spins_awarded;
        state.free_spins_total += free_spins_awarded;
    }

    let balls = count_symbol(&grid, Symbol::Ball);
    let hold = if balls >= HOLD_TRIGGER_BALLS {
        Some(play_hold_and_win(&grid, bet, rng))
    } else {
        None
    };
    let hold_win = hold.as_ref().map(|h| h.amount).unwrap_or(0);
    let total_win = line_win_total + hold_win;

    state.balance += total_win;
    state.total_won += total_win;
    if total_win > state.biggest_win {
        state.biggest_win = total_win;
    }
    if was_free || free_spins_awarded > 0 {
        state.free_spins_win += total_win;
    }

    Ok(SpinOutcome {
        grid,
        bet,
        was_free,
        line_wins,
        line_win_total,
        clovers_found,
        free_spins_awarded,
        hold,
        total_win,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct SimReport {
    pub spins: u64,       // płatne spiny
    pub total_spins: u64, // płatne + darmowe
    pub wagered: i64,
    pub returned: i64,
    pub rtp_percent: f64,
    pub hit_rate_percent: f64, // % spinów z jakąkolwiek wygraną
    pub free_spins: u64,
    pub free_triggers: u64,
    pub hold_triggers: u64,
    pub biggest_win: i64,
}

/// Symulacja offline na świeżym stanie (bez zapisu): RTP, hit rate,
/// częstość bonusów. Deterministyczna przy danym seedzie.
pub fn simulate(spins: u64, bet: i64, seed: u64) -> SimReport {
    let mut rng = Rng::from_seed(seed);
    let mut state = State {
        balance: i64::MAX / 4,
        bet: clamp_bet(bet),
        ..State::default()
    };
    let mut paid = 0u64;
    let mut hits = 0u64;
    let mut free_spins = 0u64;
    let mut free_triggers = 0u64;
    let mut hold_triggers = 0u64;
    while paid < spins {
        let was_free = state.free_spins_left > 0;
        let outcome = play_spin(&mut state, &mut rng).expect("symulacja: balans nieskończony");
        if was_free {
            free_spins += 1;
        } else {
            paid += 1;
        }
        if outcome.total_win > 0 {
            hits += 1;
        }
        if outcome.free_spins_awarded > 0 {
            free_triggers += 1;
        }
        if outcome.hold.is_some() {
            hold_triggers += 1;
        }
    }
    // Dokończ wiszące free spiny, żeby RTP był kompletny.
    while state.free_spins_left > 0 {
        let outcome = play_spin(&mut state, &mut rng).expect("symulacja: balans nieskończony");
        free_spins += 1;
        if outcome.total_win > 0 {
            hits += 1;
        }
        if outcome.hold.is_some() {
            hold_triggers += 1;
        }
    }
    let total_spins = paid + free_spins;
    SimReport {
        spins: paid,
        total_spins,
        wagered: state.total_wagered,
        returned: state.total_won,
        rtp_percent: if state.total_wagered > 0 {
            state.total_won as f64 * 100.0 / state.total_wagered as f64
        } else {
            0.0
        },
        hit_rate_percent: if total_spins > 0 {
            hits as f64 * 100.0 / total_spins as f64
        } else {
            0.0
        },
        free_spins,
        free_triggers,
        hold_triggers,
        biggest_win: state.biggest_win,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid_from(rows: [[Symbol; REELS]; ROWS]) -> Grid {
        let mut grid = [[Symbol::Nine; ROWS]; REELS];
        for (row, cells) in rows.iter().enumerate() {
            for (reel, sym) in cells.iter().enumerate() {
                grid[reel][row] = *sym;
            }
        }
        grid
    }

    #[test]
    fn line_win_three_of_a_kind() {
        use Symbol::*;
        let grid = grid_from([
            [Nine, Ten, Jack, Queen, King],
            [Ace, Ace, Ace, Nine, Ten],
            [Jack, Queen, King, Nine, Ten],
        ]);
        let wins = evaluate(&grid, 100);
        let middle = wins.iter().find(|w| w.line == 1).expect("linia 1");
        assert_eq!(middle.symbol, Ace);
        assert_eq!(middle.count, 3);
        assert_eq!(middle.amount, 16 * 4); // paytable A x3 * zakład na linię 4
    }

    #[test]
    fn wild_substitutes_and_wild2_doubles() {
        use Symbol::*;
        let grid = grid_from([
            [Nine, Ten, Jack, Queen, King],
            [Horseshoe, Wild2, Horseshoe, Horseshoe, Nine],
            [Jack, Queen, King, Nine, Ten],
        ]);
        let wins = evaluate(&grid, 100);
        let middle = wins.iter().find(|w| w.line == 1).expect("linia 1");
        assert_eq!(middle.symbol, Horseshoe);
        assert_eq!(middle.count, 4);
        assert_eq!(middle.multiplier, 2);
        assert_eq!(middle.amount, 240 * 4 * 2);
    }

    #[test]
    fn paytable_covers_paying_symbols_only() {
        for sym in Symbol::PAYING {
            let pay = sym.paytable().expect("płacący");
            assert!(pay[0] < pay[1] && pay[1] < pay[2]);
        }
        assert!(Symbol::Wild.paytable().is_none());
        assert!(Symbol::Ball.paytable().is_none());
        assert_eq!(LINES.len(), 25);
    }

    #[test]
    fn clovers_award_three_free_spins() {
        // Seed szukany deterministycznie: spin z 3+ koniczynkami jest
        // rzadki, więc testujemy logikę paska na stanie ręcznie przez
        // wielokrotne spiny z seedem i sprawdzamy niezmienniki.
        let mut rng = Rng::from_seed(42);
        let mut state = State::default();
        let mut awarded = 0;
        for _ in 0..20_000 {
            state.balance = START_BALANCE;
            let out = play_spin(&mut state, &mut rng).unwrap();
            awarded += out.free_spins_awarded;
            assert!(state.clovers < CLOVERS_FOR_FREE_SPINS);
            if out.free_spins_awarded > 0 {
                assert_eq!(out.free_spins_awarded % FREE_SPINS_AWARD, 0);
            }
        }
        assert!(awarded >= FREE_SPINS_AWARD, "bonus free spins wystąpił");
    }

    #[test]
    fn hold_and_win_locks_balls_and_respins() {
        use Symbol::*;
        let grid = grid_from([
            [Ball, Ball, Nine, Ten, Jack],
            [Ball, Ball, Queen, King, Ace],
            [Ball, Ball, Mug, Pipe, Hat],
        ]);
        let mut rng = Rng::from_seed(7);
        let hold = play_hold_and_win(&grid, 100, &mut rng);
        assert!(hold.locked.len() >= 6);
        assert!(hold.amount > 0);
        assert_eq!(hold.amount, hold.total_multiplier * 100);
        // Brak duplikatów pozycji.
        let mut pos: Vec<(usize, usize)> = hold.locked.iter().map(|(r, w, _)| (*r, *w)).collect();
        pos.sort();
        pos.dedup();
        assert_eq!(pos.len(), hold.locked.len());
    }

    #[test]
    fn bet_clamped_and_balance_enforced() {
        assert_eq!(clamp_bet(1), MIN_BET);
        assert_eq!(clamp_bet(99_999), MAX_BET);
        assert_eq!(clamp_bet(110), 100);
        let mut rng = Rng::from_seed(1);
        let mut state = State {
            balance: 10,
            bet: 100,
            ..State::default()
        };
        assert!(play_spin(&mut state, &mut rng).is_err());
    }

    #[test]
    fn state_roundtrip() {
        let dir = std::env::temp_dir().join(format!("zlom-clover-test-{}", std::process::id()));
        let path = dir.join("state.rdza");
        let state = State {
            balance: 12_345,
            bet: 250,
            clovers: 2,
            total_spins: 77,
            ..State::default()
        };
        state.save_to(&path).unwrap();
        assert_eq!(State::load_from(&path), state);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn simulation_rtp_reasonable_and_deterministic() {
        let a = simulate(20_000, 100, 1234);
        let b = simulate(20_000, 100, 1234);
        assert_eq!(a, b);
        assert!(
            a.rtp_percent > 50.0 && a.rtp_percent < 130.0,
            "RTP {} poza przedziałem",
            a.rtp_percent
        );
        assert!(a.hit_rate_percent > 5.0 && a.hit_rate_percent < 80.0);
        assert!(a.free_spins > 0);
    }
}
