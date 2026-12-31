#!/usr/bin/env bash
# Buduje assety release ARM64 ekosystemu ZLOM. Dwa cele:
#
#   termux-aarch64  natywnie na telefonie w Termuxie (aarch64,
#                   triple aarch64-linux-android). Tego assetu NIE da
#                   sie uczciwie zbudowac crossem z desktopu bez NDK,
#                   wiec skrypt wymaga uruchomienia na telefonie.
#   linux-aarch64   Linux ARM64 (triple aarch64-unknown-linux-gnu):
#                   natywnie na maszynie aarch64 albo cross z x86_64
#                   (rustup target + linker aarch64-linux-gnu-gcc).
#
# Wynik (domyslnie dist/arm64/):
#   zlom-<wersja>-termux-aarch64.tar.gz
#   zlom-<wersja>-linux-aarch64.tar.gz
#   <asset>.sha256          suma kazdego assetu osobno
#   SHA256SUMS.txt          sumy wszystkich assetow w katalogu
# W srodku tarballa: katalog zlom-<wersja>-<cel>/ z binarkami
# (zlom rdza cola swapsrv mouldc translate), man/, install.sh,
# LICENSE i BUILD-INFO.txt. Binarki linux-aarch64 (glibc) NIE
# dzialaja w Termuxie (bionic) i odwrotnie; install.sh pilnuje
# tego i odmawia instalacji niezgodnego assetu bez
# ZLOM_FORCE_INSTALL=1.
#
# Uzycie: scripts/build-arm64-release.sh [--help] [--dry-run]
#        [--target auto|termux-aarch64|linux-aarch64|all]
#        [--version X] [--out DIR] [--offline] [--no-strip]
#        [--with-translations-pairs]
set -u

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
TARGET=auto
VERSION=""
OUT="dist/arm64"
DRY_RUN=0
OFFLINE=0
STRIP=1
PAIRS=0

usage() {
    cat <<'EOF'
Uzycie: scripts/build-arm64-release.sh [opcje]

Buduje assety release ARM64 ZLOM-a (zlom rdza cola swapsrv mouldc
translate + man + install.sh) jako tar.gz z sumami SHA256.

Opcje:
  --target CEL   auto (domyslnie) | termux-aarch64 | linux-aarch64 | all
                 auto: Termux aarch64 -> termux-aarch64, Linux ->
                 linux-aarch64. all: buduje cele mozliwe na tym
                 hoscie, niemozliwe pomija z komunikatem.
  --version X    wersja w nazwie assetu (domyslnie z
                 Programs/zlom/Cargo.toml)
  --out DIR      katalog wynikowy (domyslnie dist/arm64)
  --dry-run      tylko plan i kontrole wstepne, nic nie buduje
                 ani nie tworzy katalogow
  --offline      cargo build --offline (bez sieci; zaleznosci
                 musza byc juz w cache cargo)
  --no-strip     nie stripuj binarek
  --with-translations-pairs
                 doloz 56 programow jezyk2jezyk z Translations
                 (domyslnie tylko translate, jak w assetcie
                 linux-x86_64)
  -h, --help     ta pomoc

Cele:
  termux-aarch64  tylko natywnie na telefonie (Termux, uname -m
                  = aarch64). Na telefonie: pkg install rust
  linux-aarch64   natywnie na Linuxie aarch64 albo cross z x86_64:
                  rustup target add aarch64-unknown-linux-gnu
                  + linker aarch64-linux-gnu-gcc (Debian/Ubuntu:
                  apt install gcc-aarch64-linux-gnu). Inny linker:
                  CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=...

Assety: zlom-<wersja>-termux-aarch64.tar.gz,
zlom-<wersja>-linux-aarch64.tar.gz, do tego <asset>.sha256
i zbiorczy SHA256SUMS.txt w katalogu wynikowym.
Instalacja: tar xzf <asset> && cd zlom-<wersja>-<cel> && ./install.sh
EOF
}

die() { echo "BLAD: $*" >&2; exit 1; }
warn() { echo "UWAGA: $*" >&2; }
info() { echo "$*"; }

while [ $# -gt 0 ]; do
    case "$1" in
        -h|--help) usage; exit 0 ;;
        --dry-run) DRY_RUN=1 ;;
        --offline) OFFLINE=1 ;;
        --no-strip) STRIP=0 ;;
        --with-translations-pairs) PAIRS=1 ;;
        --target)
            [ $# -ge 2 ] || die "--target wymaga wartosci"
            TARGET=$2; shift ;;
        --target=*) TARGET=${1#--target=} ;;
        --version)
            [ $# -ge 2 ] || die "--version wymaga wartosci"
            VERSION=$2; shift ;;
        --version=*) VERSION=${1#--version=} ;;
        --out)
            [ $# -ge 2 ] || die "--out wymaga wartosci"
            OUT=$2; shift ;;
        --out=*) OUT=${1#--out=} ;;
        *) die "nieznana opcja: $1 (zobacz --help)" ;;
    esac
    shift
done

case "$TARGET" in
    auto|termux-aarch64|linux-aarch64|all) ;;
    *) die "nieznany cel: $TARGET (auto|termux-aarch64|linux-aarch64|all)" ;;
esac

if [ -z "$VERSION" ]; then
    VERSION=$(grep -m1 '^version' "$ROOT/Programs/zlom/Cargo.toml" \
        | sed 's/.*"\([^"]*\)".*/\1/')
    [ -n "$VERSION" ] || die "nie udalo sie odczytac wersji z Programs/zlom/Cargo.toml; podaj --version"
fi

HOST_ARCH=$(uname -m)
IS_TERMUX=0
if [ -n "${TERMUX_VERSION:-}" ]; then IS_TERMUX=1; fi
case "${PREFIX:-}" in *com.termux*) IS_TERMUX=1 ;; esac

is_aarch64() {
    case "$HOST_ARCH" in aarch64|arm64) return 0 ;; *) return 1 ;; esac
}

# Zwraca 0 = cel mozliwy na tym hoscie, 2 = niemozliwy (powod na stderr).
check_target() {
    _t=$1
    if [ "$_t" = "termux-aarch64" ]; then
        if [ "$IS_TERMUX" -ne 1 ]; then
            warn "termux-aarch64 buduje sie tylko natywnie w Termuxie na telefonie (ten host: $(uname -s) $HOST_ARCH, bez Termuxa). Cross aarch64-linux-android z desktopu wymagalby Android NDK i nie bylby assetem Termuxa, wiec skrypt go nie udaje."
            return 2
        fi
        if ! is_aarch64; then
            warn "termux-aarch64 wymaga uname -m = aarch64 (jest: $HOST_ARCH)."
            return 2
        fi
        return 0
    fi
    # linux-aarch64
    if [ "$IS_TERMUX" -eq 1 ]; then
        warn "linux-aarch64 (glibc) nie zbuduje sie w Termuxie (bionic); na telefonie buduj --target termux-aarch64."
        return 2
    fi
    if [ "$(uname -s)" != "Linux" ]; then
        warn "linux-aarch64 wymaga hosta Linux (jest: $(uname -s) $HOST_ARCH)."
        return 2
    fi
    return 0
}

# Kontrole toolchaina dla linux-aarch64 cross. 0 = OK, 1 = braki.
check_linux_cross() {
    _ok=0
    if ! command -v cargo >/dev/null 2>&1; then
        warn "brak cargo w PATH."
        _ok=1
    fi
    if is_aarch64; then
        info "host aarch64: build natywny, bez --target i bez cross-linkera."
        return $_ok
    fi
    # std dla triple
    if command -v rustup >/dev/null 2>&1; then
        if ! rustup target list --installed 2>/dev/null \
                | grep -qx 'aarch64-unknown-linux-gnu'; then
            warn "brak targetu Rusta: rustup target add aarch64-unknown-linux-gnu"
            _ok=1
        fi
    elif command -v rustc >/dev/null 2>&1; then
        _sysroot=$(rustc --print sysroot 2>/dev/null || echo "")
        if [ -z "$_sysroot" ] || [ ! -d "$_sysroot/lib/rustlib/aarch64-unknown-linux-gnu" ]; then
            warn "brak rustup i brak std dla aarch64-unknown-linux-gnu w sysroocie rustc; zainstaluj rustup i: rustup target add aarch64-unknown-linux-gnu"
            _ok=1
        fi
    else
        warn "brak rustc/rustup w PATH."
        _ok=1
    fi
    # linker
    _linker=${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER:-aarch64-linux-gnu-gcc}
    _linker_bin=$(echo "$_linker" | awk '{print $1}')
    if ! command -v "$_linker_bin" >/dev/null 2>&1; then
        warn "brak cross-linkera: $_linker_bin (Debian/Ubuntu: apt install gcc-aarch64-linux-gnu; albo ustaw CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER)."
        _ok=1
    fi
    return $_ok
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        die "brak sha256sum/shasum; nie da sie policzyc sum kontrolnych"
    fi
}

write_install_sh() {
    # $1 = plik, $2 = cel
    cat > "$1" <<EOF
#!/bin/sh
# Instalator assetu ZLOM $VERSION ($2): kopiuje binarki do
# \$PREFIX/bin (Termux) albo ~/.local/bin (Linux).
# Nadpisz katalog zmienna ZLOM_INSTALL_DIR.
set -eu
TARGET="$2"
DIR=\$(CDPATH= cd -- "\$(dirname -- "\$0")" && pwd)
ARCH=\$(uname -m)
case "\$ARCH" in
    aarch64|arm64) ;;
    *)
        echo "BLAD: ten asset jest na aarch64, a uname -m to \$ARCH." >&2
        [ "\${ZLOM_FORCE_INSTALL:-}" = "1" ] || exit 1
        ;;
esac
IS_TERMUX=0
[ -n "\${TERMUX_VERSION:-}" ] && IS_TERMUX=1
case "\${PREFIX:-}" in *com.termux*) IS_TERMUX=1 ;; esac
if [ "\$TARGET" = "termux-aarch64" ] && [ "\$IS_TERMUX" -ne 1 ]; then
    echo "BLAD: asset termux-aarch64 (bionic) dziala tylko w Termuxie; na Linuxie wez linux-aarch64." >&2
    [ "\${ZLOM_FORCE_INSTALL:-}" = "1" ] || exit 1
fi
if [ "\$TARGET" = "linux-aarch64" ] && [ "\$IS_TERMUX" -eq 1 ]; then
    echo "BLAD: asset linux-aarch64 (glibc) nie dziala w Termuxie; wez termux-aarch64." >&2
    [ "\${ZLOM_FORCE_INSTALL:-}" = "1" ] || exit 1
fi
DEST=\${ZLOM_INSTALL_DIR:-\${PREFIX:+\$PREFIX/bin}}
DEST=\${DEST:-\$HOME/.local/bin}
mkdir -p "\$DEST"
for b in zlom rdza cola swapsrv mouldc translate; do
    if [ -f "\$DIR/\$b" ]; then
        cp "\$DIR/\$b" "\$DEST/\$b"
        chmod +x "\$DEST/\$b"
        echo "zainstalowano: \$DEST/\$b"
    fi
done
# programy jezyk2jezyk, jesli asset je zawiera
for f in "\$DIR"/*2*; do
    [ -f "\$f" ] || continue
    b=\$(basename "\$f")
    cp "\$f" "\$DEST/\$b"
    chmod +x "\$DEST/\$b"
    echo "zainstalowano: \$DEST/\$b"
done
if [ -d "\$DIR/man" ]; then
    MANDEST=\${PREFIX:+\$PREFIX/share/man/man1}
    MANDEST=\${MANDEST:-\$HOME/.local/share/man/man1}
    mkdir -p "\$MANDEST"
    cp "\$DIR"/man/*.1 "\$MANDEST/" 2>/dev/null || true
    echo "strony man: \$MANDEST"
fi
echo "Gotowe. Sprawdz: zlom --version; rdza -h; cola -h"
EOF
    chmod +x "$1"
}

# Buduje jeden cel. Zwraca 0 = zbudowano, 2 = cel niemozliwy tu.
build_one() {
    _target=$1
    case "$_target" in
        termux-aarch64) _triple="aarch64-linux-android" ;;
        linux-aarch64)  _triple="aarch64-unknown-linux-gnu" ;;
    esac
    _name="zlom-$VERSION-$_target"
    _asset="$_name.tar.gz"

    info "== cel: $_target (triple $_triple, host $(uname -s) $HOST_ARCH$([ "$IS_TERMUX" -eq 1 ] && echo ', Termux'))"
    info "   asset: $OUT/$_asset (+ $_asset.sha256, SHA256SUMS.txt)"

    if ! check_target "$_target"; then
        return 2
    fi

    # argumenty cargo wspolne dla wszystkich crate'ow
    _cargo_target_args=""
    if [ "$_target" = "linux-aarch64" ]; then
        if ! check_linux_cross; then
            if [ "$DRY_RUN" -eq 1 ]; then
                warn "[dry-run] toolchain niekompletny (wyzej); prawdziwy build tu by sie zatrzymal."
            else
                die "toolchain cross linux-aarch64 niekompletny (wyzej); nic nie zbudowano."
            fi
        fi
        if ! is_aarch64; then
            _cargo_target_args="--target $_triple"
            _linker=${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER:-aarch64-linux-gnu-gcc}
            CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=$_linker
            export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER
            # crate'y z build scriptami w C (cc) tez potrzebuja cross CC
            CC_aarch64_unknown_linux_gnu=${CC_aarch64_unknown_linux_gnu:-$_linker}
            export CC_aarch64_unknown_linux_gnu
        fi
    else
        # Termux: host Rusta to juz aarch64-linux-android, build
        # natywny bez --target (nie wymaga dodatkowego std).
        if ! command -v cargo >/dev/null 2>&1; then
            if [ "$DRY_RUN" -eq 1 ]; then
                warn "[dry-run] brak cargo; na telefonie: pkg install rust"
            else
                die "brak cargo w PATH; na telefonie: pkg install rust"
            fi
        fi
    fi

    _offline_arg=""
    [ "$OFFLINE" -eq 1 ] && _offline_arg="--offline"

    # crate'y i ich binarki: katalog:binarka1,binarka2
    _crates="Programs/zlom:zlom
Programs/rdza:rdza,cola
Programs/swapsrv:swapsrv
Programs/mould:mouldc
Translations:translate"
    if [ "$PAIRS" -eq 1 ]; then
        _pair_bins=""
        for _f in "$ROOT"/Translations/src/bin/*.rs; do
            _b=$(basename "$_f" .rs)
            _pair_bins="${_pair_bins:+$_pair_bins,}$_b"
        done
        _crates="Programs/zlom:zlom
Programs/rdza:rdza,cola
Programs/swapsrv:swapsrv
Programs/mould:mouldc
Translations:translate,$_pair_bins"
    fi

    if [ "$DRY_RUN" -eq 1 ]; then
        echo "$_crates" | while IFS=: read -r _dir _bins; do
            [ -n "$_dir" ] || continue
            _bin_args=$(echo "$_bins" | tr ',' '\n' | sed 's/^/--bin /' | tr '\n' ' ')
            info "   [dry-run] (cd $_dir && cargo build --release $_cargo_target_args $_offline_arg $_bin_args)"
        done
        info "   [dry-run] pakowanie: $_name/ (binarki, man/, install.sh, LICENSE, BUILD-INFO.txt) -> $OUT/$_asset"
        info "   [dry-run] sumy: $OUT/$_asset.sha256 i $OUT/SHA256SUMS.txt"
        return 0
    fi

    command -v cargo >/dev/null 2>&1 || die "brak cargo w PATH"
    command -v tar >/dev/null 2>&1 || die "brak tar w PATH"

    mkdir -p "$OUT" || die "nie moge utworzyc katalogu $OUT"
    _out_abs=$(CDPATH= cd -- "$OUT" && pwd)
    _work=$(mktemp -d "${TMPDIR:-/tmp}/zlom-arm64.XXXXXX") \
        || die "mktemp nie dziala"
    # sprzatanie katalogu roboczego takze przy bledzie
    trap 'rm -rf "$_work"' EXIT INT TERM
    _stage="$_work/$_name"
    mkdir -p "$_stage/man"

    echo "$_crates" | while IFS=: read -r _dir _bins; do
        [ -n "$_dir" ] || continue
        _bin_args=$(echo "$_bins" | tr ',' '\n' | sed 's/^/--bin /' | tr '\n' ' ')
        info "   buduje $_dir ($_bins)"
        # celowe rozbicie $_cargo_target_args/$_bin_args na slowa
        # shellcheck disable=SC2086
        ( cd "$ROOT/$_dir" && cargo build --release $_cargo_target_args $_offline_arg $_bin_args ) \
            || { echo "BLAD: cargo build w $_dir nie przeszedl" >&2; exit 1; }
        if [ -n "$_cargo_target_args" ]; then
            _rel="$ROOT/$_dir/target/$_triple/release"
        else
            _rel="$ROOT/$_dir/target/release"
        fi
        echo "$_bins" | tr ',' '\n' | while read -r _b; do
            [ -n "$_b" ] || continue
            [ -f "$_rel/$_b" ] || { echo "BLAD: brak binarki $_rel/$_b po buildzie" >&2; exit 1; }
            cp "$_rel/$_b" "$_stage/$_b"
            chmod +x "$_stage/$_b"
        done || exit 1
    done || die "build $_target nie powiodl sie; assetu nie utworzono"

    # weryfikacja architektury, jesli jest `file`
    if command -v file >/dev/null 2>&1; then
        for _f in "$_stage"/zlom "$_stage"/rdza; do
            # -b: bez nazwy pliku (sama sciezka zawiera "aarch64")
            _desc=$(file -b "$_f")
            case "$_desc" in
                *aarch64*|*ARM64*|*"ARM aarch64"*) info "   file: $_desc" ;;
                *x86-64*|*x86_64*|*Intel*)
                    die "binarka $_f nie jest aarch64: $_desc" ;;
                *) warn "nie rozpoznano architektury z file: $_desc" ;;
            esac
        done
    else
        warn "brak komendy file; architektury binarek nie zweryfikowano"
    fi

    # strip: natywny strip albo cross-strip, brak = tylko uwaga
    if [ "$STRIP" -eq 1 ]; then
        _strip=""
        if [ "$_target" = "linux-aarch64" ] && ! is_aarch64; then
            command -v aarch64-linux-gnu-strip >/dev/null 2>&1 \
                && _strip=aarch64-linux-gnu-strip
        else
            command -v strip >/dev/null 2>&1 && _strip=strip
        fi
        if [ -n "$_strip" ]; then
            for _f in "$_stage"/*; do
                [ -f "$_f" ] || continue
                case "$(basename "$_f")" in
                    install.sh|LICENSE) continue ;;
                esac
                "$_strip" "$_f" 2>/dev/null || true
            done
            info "   strip: $_strip"
        else
            warn "brak strip dla tego celu; binarki zostaja niestripowane"
        fi
    fi

    # strony man: rdzen + ewentualne pary jezykowe
    for _m in zlom rdza cola swapsrv mouldc translate; do
        [ -f "$ROOT/man/$_m.1" ] && cp "$ROOT/man/$_m.1" "$_stage/man/"
    done
    if [ "$PAIRS" -eq 1 ]; then
        for _f in "$ROOT"/Translations/src/bin/*.rs; do
            _b=$(basename "$_f" .rs)
            [ -f "$ROOT/man/$_b.1" ] && cp "$ROOT/man/$_b.1" "$_stage/man/"
        done
    fi

    cp "$ROOT/LICENSE" "$_stage/LICENSE"
    write_install_sh "$_stage/install.sh" "$_target"

    _date=$(date -u '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null || date)
    if [ -n "${SOURCE_DATE_EPOCH:-}" ]; then
        _date=$(date -u -d "@$SOURCE_DATE_EPOCH" '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null || echo "$_date")
    fi
    {
        echo "name: $_name"
        echo "version: $VERSION"
        echo "target: $_target"
        echo "rust-triple: $_triple"
        echo "build-host: $(uname -s) $HOST_ARCH$([ "$IS_TERMUX" -eq 1 ] && echo ' (Termux)')"
        echo "rustc: $(rustc --version 2>/dev/null || echo 'nieznany')"
        echo "cargo: $(cargo --version 2>/dev/null || echo 'nieznany')"
        echo "built: $_date"
        echo "translations-pairs: $([ "$PAIRS" -eq 1 ] && echo yes || echo no)"
    } > "$_stage/BUILD-INFO.txt"

    ( cd "$_work" && tar -czf "$_out_abs/$_asset" "$_name" ) \
        || die "tar nie utworzyl $_asset"
    _sum=$(sha256_of "$_out_abs/$_asset")
    echo "$_sum  $_asset" > "$_out_abs/$_asset.sha256"

    # zbiorczy SHA256SUMS.txt ze wszystkich assetow w katalogu
    : > "$_out_abs/SHA256SUMS.txt"
    for _a in "$_out_abs"/zlom-*.tar.gz; do
        [ -f "$_a" ] || continue
        echo "$(sha256_of "$_a")  $(basename "$_a")" >> "$_out_abs/SHA256SUMS.txt"
    done

    trap - EXIT INT TERM
    rm -rf "$_work"
    info "   gotowe: $_out_abs/$_asset"
    info "   sha256: $_sum"
    info "   instalacja: tar xzf $_asset && cd $_name && ./install.sh"
    return 0
}

case "$TARGET" in
    auto)
        if [ "$IS_TERMUX" -eq 1 ] && is_aarch64; then
            build_one termux-aarch64 || exit $?
        elif [ "$(uname -s)" = "Linux" ]; then
            build_one linux-aarch64 || exit $?
        else
            die "auto nie wie, co budowac na $(uname -s) $HOST_ARCH; podaj --target termux-aarch64 (telefon) albo linux-aarch64 (Linux/cross)"
        fi
        ;;
    all)
        _built=0
        for _t in termux-aarch64 linux-aarch64; do
            if build_one "$_t"; then
                _built=$((_built + 1))
            else
                _rc=$?
                if [ "$_rc" -eq 2 ]; then
                    info "   pominieto $_t na tym hoscie (powod wyzej)"
                else
                    exit "$_rc"
                fi
            fi
        done
        [ "$_built" -gt 0 ] || die "zaden cel ARM64 nie jest mozliwy na tym hoscie"
        ;;
    *)
        build_one "$TARGET" || exit $?
        ;;
esac
