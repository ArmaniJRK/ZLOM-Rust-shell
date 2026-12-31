//! ZLOM-CLOVER — automat demo 5x3 w terminalu (ekosystem ZLOM).
//!
//! WYŁĄCZNIE tryb demo na wirtualne kredyty: zero prawdziwych
//! pieniędzy, depozytów, wypłat i linków do kasyn. Mechanika
//! własna inspirowana wideo Armaniego („CLOVER FRENZY HOLD AND
//! WIN” w demo): 25 linii, WILD/WILD x2, koniczynki +3 darmowe
//! spiny, HOLD AND WIN z kulami i jackpotami demo.
//!
//! Rdzeń Rust: silnik gry (`game`). Rdzeń MOULD obok
//! (`mould_core`, jak w innych programach): komenda
//! `zlom-clover mould check|info|emit|run`.

pub mod game;
pub mod mould_core;
pub mod swapsrv_autostart;

pub use game::{
    ball_value, clamp_bet, count_symbol, evaluate, play_hold_and_win, play_spin, simulate,
    BallValue, Grid, HoldOutcome, LineWin, Rng, SimReport, SpinOutcome, State, Symbol, JACKPOTS,
    LINES,
};
