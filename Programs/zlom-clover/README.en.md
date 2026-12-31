# ZLOM-CLOVER — demo slot 5x3

A terminal slot game inspired by Armani's video of the
"CLOVER FRENZY HOLD AND WIN" game in demo mode. Own mechanics
implementation, text/emoji symbols, no producer artwork.

**DEMO MODE: virtual credits only.** No real money, deposits,
withdrawals or casino links. Outcomes are random; real money
can neither be won nor lost.

## Gameplay

- 5 reels x 3 rows, 25 paylines left to right (min. 3 symbols).
- Low symbols 9/10/J/Q/K/A, high symbols beer mug, pipe, hat,
  horseshoe.
- WILD (clover) substitutes ordinary symbols; WILD x2 doubles
  the win of a line it takes part in.
- Clovers collect on a bar: 3 clovers = **+3 free spins**
  (SPINS x/y counter and total bonus win).
- 6+ hammer balls = **HOLD AND WIN**: balls lock on the reels,
  3 respins, every new ball lands and resets the respin counter.
  Ball values are bet multipliers 1..15, demo jackpots
  MINI x10 / MINOR x25 / MAJOR x100 / GRAND x500; a full
  15-ball board adds GRAND.
- Bet 25..2500 credits in steps of 25, starting balance 10,000.
  State: `~/.zlom-clover/state.rdza` (0600), reset explicitly
  with `zlom-clover reset`.

## Commands

```
zlom-clover              play in the terminal (alias: clover)
zlom-clover spin [--bet N] [--seed N] [--json]
zlom-clover sim --spins 10000 [--bet N] [--seed N]
zlom-clover paytable | rules | stats | reset
zlom-clover mould check|info|emit|run <file.mould>
```

Keys: space/enter spin, `+`/`-` bet, `a` demo autoplay
(25 spins, stops on HOLD AND WIN), `h` help, `q` quit.
`--no-anim` disables the reel animation.

`sim` runs offline and is deterministic for a seed; at 100,000
spins RTP comes out around 85%, hit rate around 29%. That is a
simulated demo RTP, not a promise of winning.

Rust core + MOULD core like the other ZLOM ecosystem programs.
