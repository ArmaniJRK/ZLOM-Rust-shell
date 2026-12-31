# ZLOM-CLOVER — automat demo 5x3

Gra slotowa w terminalu, inspirowana wideo Armaniego z grą
„CLOVER FRENZY HOLD AND WIN” w trybie demo. Własna implementacja
mechaniki, symbole tekstowe/emoji, zero grafik producenta.

**TRYB DEMO: wyłącznie wirtualne kredyty.** Zero prawdziwych
pieniędzy, depozytów, wypłat i linków do kasyn. Wynik jest
losowy; prawdziwych pieniędzy nie da się wygrać ani przegrać.

## Rozgrywka

- 5 bębnów x 3 rzędy, 25 linii wypłat od lewej (min. 3 symbole).
- Symbole niskie 9/10/J/Q/K/A, wysokie kufel 🍺, fajka, kapelusz
  🎩, podkowa.
- WILD (koniczyna ☘) zastępuje zwykłe symbole, WILD x2 podwaja
  wygraną linii, w której bierze udział.
- Koniczynki 🍀 zbierają się na pasku: 3 koniczynki = **+3
  darmowe spiny** (licznik SPINY x/y i łączna wygrana bonusu).
- 6+ kul 🔨 = **HOLD AND WIN**: kule blokują się na bębnach,
  3 respiny, każda nowa kula dokłada się i resetuje licznik
  respinów. Wartości kul to mnożniki zakładu 1..15, jackpoty
  demo MINI x10 / MINOR x25 / MAJOR x100 / GRAND x500; pełna
  plansza 15 kul dokłada GRAND.
- Zakład 25..2500 kredytów co 25, balans startowy 10 000.
  Stan: `~/.zlom-clover/state.rdza` (0600), reset świadomie
  komendą `zlom-clover reset`.

## Komendy

```
zlom-clover              gra w terminalu (alias: clover)
zlom-clover spin [--bet N] [--seed N] [--json]
zlom-clover sim --spins 10000 [--bet N] [--seed N]
zlom-clover paytable | rules | stats | reset
zlom-clover mould check|info|emit|run <plik.mould>
```

Klawisze: spacja/enter spin, `+`/`-` zakład, `a` autoplay demo
(25 spinów, stop przy HOLD AND WIN), `h` pomoc, `q` wyjście.
Animację wyłącza `--no-anim`.

Symulacja `sim` jest offline i deterministyczna przy seedzie;
przy 100 000 spinów RTP wychodzi ok. 85%, hit rate ok. 29%.
To RTP symulowany gry demo, nie obietnica wygranej.

Rdzeń Rust + rdzeń MOULD jak inne programy ekosystemu ZLOM.
