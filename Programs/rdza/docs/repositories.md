# Repozytoria RDZA

Domyślny zestaw czterech repozytoriów (blok `repositories`
w `~/.rdza/config.rdza`; generowany przy pierwszej komendzie
`rdza repo add|remove|enable|disable`, gdy config nie ma repozytoriów):

| nazwa | priorytet | stan | transport | podpis |
|---|---|---|---|---|
| main | 1000 | włączone, placeholder | auto | wymagany |
| swapsrv | 900 | włączone, http://127.0.0.1:7421/index.json | direct | opcjonalny |
| testing | 700 | wyłączone, placeholder | auto | wymagany |
| mirror | 100 | włączone, placeholder | auto | wymagany |

Adresy oficjalnych repozytoriów (`*.example.invalid`) to
PLACEHOLDERY: nie istnieją publicznie i są pomijane przy
pobieraniu. Podmień je na prawdziwe adresy, gdy powstaną.
Lokalny SWAPSRV działa od razu, jeśli serwer modułów słucha
na 127.0.0.1:7421.

Wyższy priorytet wygrywa przy wyborze kandydata pakietu.
Pobieranie indeksów idzie od najwyższego priorytetu do
najniższego; błąd sieci jednego repo nie blokuje pozostałych
(fallback, mirror na końcu), ale błąd podpisu jest twardy.

Transport per repo: `auto` (globalne Tor/HTTPS), `tor`
(zawsze Tor, fail-closed), `https`/`direct` (bezpośrednio).
URL: HTTPS, http tylko dla .onion i loopback.

Komendy:

rdza repo list
rdza repo add NAZWA URL [--priority N] [--transport auto|tor|https|direct] [--signed]
rdza repo remove NAZWA
rdza repo enable|disable NAZWA

Legacy blok `registries { nazwa = "url" }` i `priorities`
nadal działają.
