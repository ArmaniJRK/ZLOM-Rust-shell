//! zlom-clover — automat demo 5x3 w terminalu (rdzeń Rust + MOULD).
//!
//! TRYB DEMO: wirtualne kredyty, zero prawdziwych pieniędzy.

use std::io::{IsTerminal, Read, Write};
use std::process::{Command, ExitCode};
use std::time::Duration;
use zlom_clover::game::{
    clamp_bet, play_spin, simulate, Grid, Rng, SpinOutcome, State, Symbol, BET_STEP,
    CLOVERS_FOR_FREE_SPINS, HOLD_TRIGGER_BALLS, JACKPOTS, LINE_COUNT, MAX_BET, MIN_BET, REELS,
    ROWS, START_BALANCE,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> String {
    format!(
        "zlom-clover {VERSION} — automat DEMO 5x3, 25 linii (rdzeń Rust + rdzeń MOULD)\n\
         TRYB DEMO: wirtualne kredyty, zero prawdziwych pieniędzy.\n\n\
         Użycie: zlom-clover [komenda] [opcje]\n\n\
         GRA:\n  \
         play [--bet N] [--seed N] [--no-anim]   gra w terminalu (domyślnie)\n  \
         spin [--bet N] [--seed N] [--json]      jeden spin bez TUI\n  \
         sim --spins N [--bet N] [--seed N]      symulacja RTP offline\n  \
         paytable                                tabela wypłat\n  \
         rules                                   zasady gry\n  \
         stats                                   statystyki i stan\n  \
         reset                                   reset balansu demo do {START_BALANCE}\n\n\
         RDZEŃ MOULD:\n  \
         mould check|info|emit|run <plik.mould>\n\n\
         INNE:\n  \
         -h, --help    --version\n\n\
         Klawisze w grze: spacja/enter spin, +/- zakład, a autoplay demo,\n\
         h pomoc, q wyjście. Zakład {MIN_BET}..{MAX_BET} co {BET_STEP} kredytów demo.\n\
         Stan: ~/.zlom-clover/state.rdza (0600)."
    )
}

fn rules_text() -> String {
    format!(
        "ZLOM-CLOVER — zasady (TRYB DEMO, wirtualne kredyty)\n\n\
         - 5 bębnów x 3 rzędy, {LINE_COUNT} linii wypłat od lewej, min. 3 symbole.\n\
         - Symbole niskie 9/10/J/Q/K/A, wysokie kufel/fajka/kapelusz/podkowa.\n\
         - WILD (koniczyna) zastępuje zwykłe symbole; WILD x2 podwaja\n  \
         wygraną linii, w której bierze udział.\n\
         - Koniczynki 🍀 zbierają się na pasku: {CLOVERS_FOR_FREE_SPINS} koniczynki = +3 darmowe\n  \
         spiny (free spins z licznikiem i łączną wygraną bonusu).\n\
         - {HOLD_TRIGGER_BALLS}+ kul 🔨 = HOLD AND WIN: kule blokują się na bębnach,\n  \
         3 respiny, każda nowa kula dokłada się i resetuje licznik.\n  \
         Wartości kul to mnożniki zakładu; jackpoty demo: {}.\n  \
         Pełna plansza 15 kul dokłada GRAND.\n\
         - Zakład {MIN_BET}..{MAX_BET} kredytów co {BET_STEP}, balans startowy {START_BALANCE}.\n\
         - To gra demo: wynik jest losowy, RTP pokazuje symulacja\n  \
         (zlom-clover sim), prawdziwych pieniędzy nie da się wygrać\n  \
         ani przegrać.",
        JACKPOTS
            .iter()
            .map(|(name, mult)| format!("{name} x{mult}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn paytable_text(bet: i64) -> String {
    let line_bet = (bet / LINE_COUNT as i64).max(1);
    let mut out = format!(
        "Tabela wypłat (zakład {bet}, na linię {line_bet}; mnożniki zakładu na linię)\n\
         symbol        x3     x4     x5\n"
    );
    for sym in Symbol::PAYING {
        let pay = sym.paytable().unwrap();
        out.push_str(&format!(
            "{:<12} {:>5}  {:>5}  {:>5}   (kredyty: {} / {} / {})\n",
            sym.name(),
            pay[0],
            pay[1],
            pay[2],
            pay[0] * line_bet,
            pay[1] * line_bet,
            pay[2] * line_bet
        ));
    }
    out.push_str(
        "WILD zastępuje zwykłe symbole, WILD x2 podwaja wygraną linii.\n\
         Kule HOLD AND WIN: mnożniki zakładu 1..15, jackpoty demo ",
    );
    out.push_str(
        &JACKPOTS
            .iter()
            .map(|(name, mult)| format!("{name} x{mult}"))
            .collect::<Vec<_>>()
            .join(", "),
    );
    out.push('\n');
    out
}

fn render_grid(grid: &Grid, locked: Option<&[(usize, usize)]>) -> String {
    let mut out = String::new();
    out.push_str("┌──────┬──────┬──────┬──────┬──────┐\n");
    for row in 0..ROWS {
        out.push('│');
        for (reel, column) in grid.iter().enumerate() {
            let is_locked = locked
                .map(|cells| cells.contains(&(reel, row)))
                .unwrap_or(false);
            let label = column[row].label();
            if is_locked {
                out.push_str(&format!("\x1b[1;43m {label} \x1b[0m│"));
            } else {
                out.push_str(&format!(" {label} │"));
            }
        }
        out.push('\n');
        if row + 1 < ROWS {
            out.push_str("├──────┼──────┼──────┼──────┼──────┤\n");
        }
    }
    out.push_str("└──────┴──────┴──────┴──────┴──────┘\n");
    out
}

fn header(state: &State) -> String {
    let jackpots = JACKPOTS
        .iter()
        .map(|(name, mult)| format!("{name} {}", mult * state.bet))
        .collect::<Vec<_>>()
        .join("  ");
    let clovers = "🍀".repeat(state.clovers as usize)
        + &"·".repeat((CLOVERS_FOR_FREE_SPINS - state.clovers.min(2)) as usize);
    let free =
        if state.free_spins_total > 0 && (state.free_spins_left > 0 || state.free_spins_win > 0) {
            let done = state.free_spins_total - state.free_spins_left;
            format!(
                "  SPINY {done}/{}  wygrana bonusu {}",
                state.free_spins_total, state.free_spins_win
            )
        } else {
            String::new()
        };
    format!(
        "\x1b[1;32m☘ ZLOM-CLOVER ☘  TRYB DEMO\x1b[0m\n{jackpots}\n\
         balans {}  zakład {}  koniczynki [{clovers}] +3 SPINY{free}\n",
        state.balance, state.bet
    )
}

fn outcome_text(outcome: &SpinOutcome, state: &State) -> String {
    let mut out = String::new();
    if outcome.was_free {
        out.push_str("Darmowy spin. ");
    }
    for win in &outcome.line_wins {
        out.push_str(&format!(
            "linia {}: {} x{}{} = {}  ",
            win.line,
            win.symbol.name(),
            win.count,
            if win.multiplier == 2 {
                " (WILD x2)"
            } else {
                ""
            },
            win.amount
        ));
    }
    if outcome.clovers_found > 0 {
        out.push_str(&format!("koniczynki +{}  ", outcome.clovers_found));
    }
    if outcome.free_spins_awarded > 0 {
        out.push_str(&format!(
            "\x1b[1;32m+{} SPINY!\x1b[0m  ",
            outcome.free_spins_awarded
        ));
    }
    if let Some(hold) = &outcome.hold {
        out.push_str(&format!(
            "\x1b[1;33mHOLD AND WIN: {} kul, x{} = {}\x1b[0m  ",
            hold.locked.len(),
            hold.total_multiplier,
            hold.amount
        ));
        for (_, _, value) in &hold.locked {
            if let Some(name) = value.jackpot {
                out.push_str(&format!("[{name} x{}] ", value.multiplier));
            }
        }
    }
    out.push_str(&format!(
        "\nwygrana {}  balans {}",
        outcome.total_win, state.balance
    ));
    out
}

fn grid_json(grid: &Grid) -> String {
    let rows: Vec<String> = (0..ROWS)
        .map(|row| {
            let cells: Vec<String> = (0..REELS)
                .map(|reel| format!("\"{}\"", grid[reel][row].name()))
                .collect();
            format!("[{}]", cells.join(","))
        })
        .collect();
    format!("[{}]", rows.join(","))
}

fn outcome_json(outcome: &SpinOutcome, state: &State) -> String {
    let wins: Vec<String> = outcome
        .line_wins
        .iter()
        .map(|w| {
            format!(
                "{{\"line\":{},\"symbol\":\"{}\",\"count\":{},\"multiplier\":{},\"amount\":{}}}",
                w.line,
                w.symbol.name(),
                w.count,
                w.multiplier,
                w.amount
            )
        })
        .collect();
    let hold = match &outcome.hold {
        Some(h) => format!(
            "{{\"balls\":{},\"total_multiplier\":{},\"amount\":{},\"filled_all\":{}}}",
            h.locked.len(),
            h.total_multiplier,
            h.amount,
            h.filled_all
        ),
        None => "null".into(),
    };
    format!(
        "{{\"demo\":true,\"grid\":{},\"bet\":{},\"was_free\":{},\"line_wins\":[{}],\
         \"clovers_found\":{},\"free_spins_awarded\":{},\"hold_and_win\":{},\
         \"total_win\":{},\"balance\":{},\"clovers\":{},\"free_spins_left\":{}}}",
        grid_json(&outcome.grid),
        outcome.bet,
        outcome.was_free,
        wins.join(","),
        outcome.clovers_found,
        outcome.free_spins_awarded,
        hold,
        outcome.total_win,
        state.balance,
        state.clovers,
        state.free_spins_left
    )
}

struct Opts {
    bet: Option<i64>,
    seed: Option<u64>,
    spins: Option<u64>,
    json: bool,
    no_anim: bool,
    args: Vec<String>,
}

fn parse_opts(argv: &[String]) -> Result<Opts, String> {
    let mut opts = Opts {
        bet: None,
        seed: None,
        spins: None,
        json: false,
        no_anim: false,
        args: Vec::new(),
    };
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--bet" => {
                i += 1;
                opts.bet = Some(
                    argv.get(i)
                        .ok_or("--bet wymaga liczby")?
                        .parse()
                        .map_err(|_| "--bet: nie liczba".to_string())?,
                );
            }
            "--seed" => {
                i += 1;
                opts.seed = Some(
                    argv.get(i)
                        .ok_or("--seed wymaga liczby")?
                        .parse()
                        .map_err(|_| "--seed: nie liczba".to_string())?,
                );
            }
            "--spins" => {
                i += 1;
                opts.spins = Some(
                    argv.get(i)
                        .ok_or("--spins wymaga liczby")?
                        .parse()
                        .map_err(|_| "--spins: nie liczba".to_string())?,
                );
            }
            "--json" => opts.json = true,
            "--no-anim" => opts.no_anim = true,
            other => opts.args.push(other.to_string()),
        }
        i += 1;
    }
    Ok(opts)
}

fn rng_from(opts: &Opts) -> Rng {
    match opts.seed {
        Some(seed) => Rng::from_seed(seed),
        None => Rng::from_system(),
    }
}

/// Tryb raw terminala przez `stty` (jak zlom-edit); przywraca przy dropie.
struct RawGuard(Option<String>);
impl RawGuard {
    fn enable() -> RawGuard {
        if !std::io::stdin().is_terminal() {
            return RawGuard(None);
        }
        let saved = Command::new("stty")
            .arg("-g")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        if saved.is_some() {
            let _ = Command::new("stty").args(["raw", "-echo"]).status();
        }
        RawGuard(saved)
    }
}
impl Drop for RawGuard {
    fn drop(&mut self) {
        if let Some(saved) = &self.0 {
            let _ = Command::new("stty").arg(saved).status();
        }
    }
}

fn play(opts: &Opts) -> Result<(), String> {
    let mut state = State::load();
    if let Some(bet) = opts.bet {
        state.bet = clamp_bet(bet);
    }
    let mut rng = rng_from(opts);
    let tty = std::io::stdin().is_terminal();
    let _raw = RawGuard::enable();
    let mut stdout = std::io::stdout();
    let mut message = "spacja/enter = spin, +/- zakład, a autoplay, h pomoc, q wyjście".to_string();
    let mut autoplay: u32 = 0;
    let mut last_grid: Option<Grid> = None;

    loop {
        let mut frame = String::new();
        if tty {
            frame.push_str("\x1b[H\x1b[2J");
        }
        frame.push_str(&header(&state));
        match &last_grid {
            Some(grid) => frame.push_str(&render_grid(grid, None)),
            None => frame.push_str(&render_grid(&rng.grid(), None)),
        }
        frame.push_str(&message);
        frame.push('\n');
        let _ = stdout.write_all(frame.as_bytes());
        let _ = stdout.flush();

        let key = if autoplay > 0 {
            autoplay -= 1;
            std::thread::sleep(Duration::from_millis(350));
            b' '
        } else if tty {
            let mut buf = [0u8; 1];
            match std::io::stdin().read(&mut buf) {
                Ok(0) => break,
                Ok(_) => buf[0],
                Err(_) => break,
            }
        } else {
            // Bez TTY: linia z stdin, enter = spin, q = koniec.
            let mut line = String::new();
            match std::io::stdin().read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => line.trim().bytes().next().unwrap_or(b' '),
                Err(_) => break,
            }
        };

        match key {
            b'q' | 3 | 27 => break,
            b'+' | b'=' => {
                state.bet = clamp_bet(state.bet + BET_STEP);
                message = format!("zakład {}", state.bet);
                let _ = state.save();
            }
            b'-' | b'_' => {
                state.bet = clamp_bet(state.bet - BET_STEP);
                message = format!("zakład {}", state.bet);
                let _ = state.save();
            }
            b'h' => {
                message = rules_text();
            }
            b'a' => {
                autoplay = 25;
                message = "autoplay demo: 25 spinów (q przerywa po spinie)".into();
            }
            b' ' | b'\r' | b'\n' => {
                if tty && !opts.no_anim {
                    // Animacja: bębny zatrzymują się po kolei.
                    for stop in 0..REELS {
                        let mut frame = String::from("\x1b[H\x1b[2J");
                        frame.push_str(&header(&state));
                        let mut anim = last_grid.unwrap_or_else(|| rng.grid());
                        for column in anim.iter_mut().skip(stop) {
                            for cell in column.iter_mut() {
                                *cell = rng.symbol();
                            }
                        }
                        frame.push_str(&render_grid(&anim, None));
                        frame.push_str("kręci się…\n");
                        let _ = stdout.write_all(frame.as_bytes());
                        let _ = stdout.flush();
                        std::thread::sleep(Duration::from_millis(90));
                    }
                }
                match play_spin(&mut state, &mut rng) {
                    Ok(outcome) => {
                        last_grid = Some(outcome.grid);
                        message = outcome_text(&outcome, &state);
                        if outcome.hold.is_some() {
                            autoplay = 0; // stop przy bonusie
                        }
                        let _ = state.save();
                    }
                    Err(e) => {
                        message = e;
                        autoplay = 0;
                    }
                }
            }
            _ => {}
        }
    }
    let _ = state.save();
    println!("\nKoniec gry demo. Balans {} kredytów.", state.balance);
    Ok(())
}

fn run(opts: Opts) -> Result<(), String> {
    let command = opts.args.first().map(|s| s.as_str()).unwrap_or("play");
    match command {
        "-h" | "--help" | "help" => {
            println!("{}", usage());
            Ok(())
        }
        "--version" | "version" => {
            println!("zlom-clover {VERSION}");
            Ok(())
        }
        "play" => play(&opts),
        "spin" => {
            let mut state = State::load();
            if let Some(bet) = opts.bet {
                state.bet = clamp_bet(bet);
            }
            let mut rng = rng_from(&opts);
            let outcome = play_spin(&mut state, &mut rng)?;
            state.save()?;
            if opts.json {
                println!("{}", outcome_json(&outcome, &state));
            } else {
                print!("{}", header(&state));
                print!("{}", render_grid(&outcome.grid, None));
                println!("{}", outcome_text(&outcome, &state));
            }
            Ok(())
        }
        "sim" => {
            let spins = opts.spins.unwrap_or(10_000);
            if spins == 0 || spins > 10_000_000 {
                return Err("--spins: zakres 1..10000000".into());
            }
            let bet = clamp_bet(opts.bet.unwrap_or(zlom_clover::game::DEFAULT_BET));
            let seed = opts.seed.unwrap_or(0x0C10_FE12);
            let report = simulate(spins, bet, seed);
            if opts.json {
                println!(
                    "{{\"demo\":true,\"spins\":{},\"total_spins\":{},\"bet\":{},\"seed\":{},\
                     \"wagered\":{},\"returned\":{},\"rtp_percent\":{:.2},\"hit_rate_percent\":{:.2},\
                     \"free_spins\":{},\"free_triggers\":{},\"hold_triggers\":{},\"biggest_win\":{}}}",
                    report.spins,
                    report.total_spins,
                    bet,
                    seed,
                    report.wagered,
                    report.returned,
                    report.rtp_percent,
                    report.hit_rate_percent,
                    report.free_spins,
                    report.free_triggers,
                    report.hold_triggers,
                    report.biggest_win
                );
            } else {
                println!(
                    "Symulacja DEMO: {} płatnych spinów (razem {} z darmowymi), zakład {}, seed {}",
                    report.spins, report.total_spins, bet, seed
                );
                println!(
                    "postawiono {}  zwrócono {}  RTP {:.2}%  hit rate {:.2}%",
                    report.wagered, report.returned, report.rtp_percent, report.hit_rate_percent
                );
                println!(
                    "free spiny: {} (wyzwolenia {})  HOLD AND WIN: {}  największa wygrana {}",
                    report.free_spins,
                    report.free_triggers,
                    report.hold_triggers,
                    report.biggest_win
                );
                println!("RTP symulowany offline; gra demo, prawdziwych pieniędzy brak.");
            }
            Ok(())
        }
        "paytable" => {
            let bet = clamp_bet(opts.bet.unwrap_or(State::load().bet));
            print!("{}", paytable_text(bet));
            Ok(())
        }
        "rules" => {
            println!("{}", rules_text());
            Ok(())
        }
        "stats" => {
            let state = State::load();
            if opts.json {
                println!(
                    "{{\"demo\":true,\"balance\":{},\"bet\":{},\"clovers\":{},\
                     \"free_spins_left\":{},\"total_spins\":{},\"total_wagered\":{},\
                     \"total_won\":{},\"biggest_win\":{}}}",
                    state.balance,
                    state.bet,
                    state.clovers,
                    state.free_spins_left,
                    state.total_spins,
                    state.total_wagered,
                    state.total_won,
                    state.biggest_win
                );
            } else {
                println!(
                    "TRYB DEMO  balans {}  zakład {}  koniczynki {}/{}  free spiny do rozegrania {}",
                    state.balance,
                    state.bet,
                    state.clovers,
                    CLOVERS_FOR_FREE_SPINS,
                    state.free_spins_left
                );
                println!(
                    "spiny {}  postawiono {}  wygrano {}  największa wygrana {}",
                    state.total_spins, state.total_wagered, state.total_won, state.biggest_win
                );
            }
            Ok(())
        }
        "reset" => {
            let state = State::default();
            state.save()?;
            println!(
                "Reset demo: balans {} kredytów, zakład {}.",
                state.balance, state.bet
            );
            Ok(())
        }
        "mould" => {
            let out = zlom_clover::mould_core::mould_command(&opts.args[1..])?;
            print!("{out}");
            if !out.ends_with('\n') {
                println!();
            }
            Ok(())
        }
        other => Err(format!("nieznana komenda: {other}\n\n{}", usage())),
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    zlom_clover::swapsrv_autostart::ensure_for_args(&argv, "zlom-clover");
    match parse_opts(&argv).and_then(run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("zlom-clover: {e}");
            ExitCode::FAILURE
        }
    }
}
