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

## Podpisywanie indeksu (Ed25519)

Indeks może nieść pole `signature` (`key_id`, `signature` base64,
opcjonalnie `repository` i `expires_at`). Klient weryfikuje je przy
`rdza update`: repo dodane z `--signed` (albo
`require_signatures = true` w configu) odrzuca indeks bez podpisu,
z nieznanym kluczem, po terminie, związany z inną nazwą repo albo
z niezgodnym podpisem — błąd podpisu jest twardy, inny mirror go
nie maskuje. Klucz publiczny klienta: `rdza key add <ID.pub>
--id ID --trust full` (keyring `~/.rdza/keyring.rdza`).

Wydawca generuje klucz raz i podpisuje każdy nowy indeks:

rdza repo keygen --id main
rdza repo sign repo/index.json --key-file ~/.rdza/keys/main.key --repository main --expires-days 90
rdza repo verify repo/index.json --repository main --key-file ~/.rdza/keys/main.pub

`keygen` zapisuje parę do `~/.rdza/keys/` (`RDZA_HOME/keys`):
`main.key` prywatny (0600, katalog 0700, base64 seeda) i
`main.pub` publiczny (base64, format `rdza key add`). Bez
`--force` istniejący klucz nie jest nadpisywany. Klucz prywatny
nigdy nie trafia do repozytorium: `keygen` odmawia zapisu
w drzewie z `.git` w katalogu nadrzędnym (`--out-dir` tylko poza
checkoutem), a `.gitignore` RDZA ignoruje `*.key`. Publikuj tylko
`main.pub` (np. obok indeksu) i jego odcisk SHA256 z `keygen`;
klient porównuje odcisk poza kanałem pobrania indeksu.

`sign` domyślnie podpisuje plik w miejscu (`-o OUT.json` pisze
gdzie indziej), waliduje wpisy indeksu przed podpisem i sam
weryfikuje wynik przed zapisem. `--key-id` domyślnie bierze nazwę
pliku klucza bez rozszerzenia. `--repository NAME` wiąże podpis
z nazwą, pod jaką klienci dodają repo (`rdza repo add NAME ...`),
a `--expires-days N` (albo `--expires-at UNIX`, wymaga
`--repository`) ogranicza ważność — po terminie klient odrzuca
indeks, więc podpisuj ponownie przed upływem. Bez `--repository`
podpis jest niewiązany i bezterminowy (payload v1): stary
podpisany indeks da się odtworzyć (replay), `sign` ostrzega o tym.
Podpis obejmuje kanoniczną listę pakietów parsera RDZA; nieznane
pola wpisów są przy podpisie odrzucane, brakujące pola domyślne
uzupełniane. Ponowne podpisanie zastępuje poprzedni podpis.

`--key-file` przyjmuje też klucz z
`openssl genpkey -algorithm ed25519` (PEM PKCS8) oraz seed hex.
Na platformach bez `/dev/urandom` `keygen` odmawia i podpowiada
openssl; klucz trzymaj wtedy też poza repozytorium, np.
w `~/.rdza/keys/main.key`.

Klient wymuszający podpis:

rdza key add main.pub --id main --trust full
rdza repo add main https://example.test/index.json --priority 1000 --transport https --signed
rdza update
