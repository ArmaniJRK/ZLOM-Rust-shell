#!/usr/bin/env python3
"""Generuje strony man (sekcja 1) dla wszystkich programów repo ZLOM.

Użycie: python3 scripts/gen-man.py [katalog-wyjściowy]  (domyślnie man/)
"""
import os, sys

DATE = "2026-12-30"
LANGS = [("rust","Rust","rs"),("py","Python","py"),("kotlin","Kotlin","kt"),
         ("node","JavaScript/Node","js"),("c","C","c"),("cpp","C++","cpp"),
         ("ruby","Ruby","rb"),("mould","MOULD","mould")]

MAIN = [
 ("zlom","0.5.1","powłoka w stylu bash/sh, w całości w Rust",
  ["zlom","zlom -c \\fIkomenda\\fR","zlom \\fIskrypt\\fR [argumenty]","zlom mux new|attach|list|kill \\fInazwa\\fR","zlom doctor [--json] [--fix]","zlom watch|session|sysmon","android tools|devices|install|shell|logcat","flash PARTYCJA OBRAZ [--confirm SERIAL] [--dry-run]","serial list|open [PORT] [BAUD]|plink HOST"],
  "ZLOM to powłoka z inteligentnymi podpowiedziami, multiplekserem sesji i paneli, Plugin API 2.0, sandboxem full|limits|off, narzędziami doctor/android/flash/serial (adb/fastboot/heimdall/usb_modeswitch/plink, flash własnego urządzenia z potwierdzeniem serialem, allowlista partycji, bez unlock/FRP), doctor (--fix tworzy brakujące configi/katalogi 0600/0700, naprawia uprawnienia i usuwa martwe sockety mux, bez nadpisywania)/watch/session/sysmon/backup oraz auto-tłumaczeniem skryptów obcych języków na Rust. Mysz i dotyk SGR 1006: edytor klik kursor/zaznaczanie OSC 52/kółko historia, TUI klikalne zakładki, mux przeciąganie granicy panelu i klik okna; ZLOM_MOUSE=0 wyłącza. Konfiguracja: ~/.zlom/config.rdza. W powłoce: help, man <program>.",
  [("-h, --help","krótka pomoc, kod wyjścia 0"),("-V, --version","wersja"),("--platform","wykryta platforma i możliwości"),("--sandbox[=full|limits|off]","piaskownica skryptu"),("--unsafe","wyłącz strażnika destrukcyjnych komend")],
  "ZLOM_THEME, ZLOM_NO_SUGGEST, ZLOM_NO_AUTOTRANSLATE, ZLOM_SANDBOX_MODE, ZLOM_MOUSE, NO_COLOR"),
 ("rdza","0.7.0","menedżer pakietów RDZA",
  ["rdza install|remove|update|upgrade [pakiety]","rdza repo list|add|remove|enable|disable","rdza module search|install|publish|sign|verify","rdza autopsy|meth analyze \\fIplik\\fR","rdza ffi info|call|gen \\fIdeskryptor.rdza\\fR"],
  "RDZA instaluje pakiety i moduły z repozytoriów (main, testing, lokalne SWAPSRV, mirror) z priorytetami, transportem Tor/HTTPS i weryfikacją podpisów. Obsługuje archiwa .deb/.tar/.zip/.rpm/.apk i inne, snapshoty, audyt, Module Registry i Universal FFI. Manifest pakietu: rdza.rdza.",
  [("-h, --help","krótka pomoc, kod wyjścia 0"),("-V, --version","wersja"),("--tor|--no-tor","transport Tor/HTTPS"),("-y","zgoda na instalację (nie na skrypty maintainerów)")],
  "RDZA_HOME, RDZA_TOR, SWAPSRV_URL, SWAPSRV_TOKEN"),
 ("cola","0.7.0","natywny builder w miejscu cargo i make",
  ["cola build|check|test|run|clean [--release]","cola [cel-make] [-j N] [-C katalog]","cola apk build|check|install|run","cola chimera","cola maltego export","cola doctor","cola doc","cola watch [--once] [--interval 500ms] [--command check|build|test|run]","cola apk install|run [-s SERIAL] [--dry-run]","cola android|flash|serial|usb ..."],
  "COLA buduje projekty z manifestem Cola.rdza/Cargo.rdza bezpośrednio przez rustc, bez cargo i bez TOML. Zależności path: i swapsrv:nazwa@wersja (semver), workspace'y, cache przyrostowy, lockfile cola.lock.rdza. cola watch przebudowuje projekt przy zmianie plików. Android-tools: cola apk install/run przez adb, cola flash fastboot/heimdall z potwierdzeniem serialem i allowlistą partycji (bez unlock/FRP), cola serial putty/plink/picocom, cola usb usb_modeswitch; instalacja narzędzi rdza install android-tools. Komendy cargo deleguje do prawdziwego cargo tylko w trybie zgodności.",
  [("-h, --help","krótka pomoc, kod wyjścia 0"),("-V, --version","wersja COLA i delegowanego cargo"),("--release","build zoptymalizowany"),("--target PLATFORMA","platforma docelowa, np. android-arm64"),("--compat-cargo","generuj Cargo.toml (zgodność)")],
  "COLA_REAL_CARGO, SWAPSRV_URL, SWAPSRV_TOKEN"),
 ("swapsrv","0.1.0","dwukierunkowy serwer modułów i artefaktów",
  ["swapsrv serve [--bind 127.0.0.1:7421] [--token T] [--allow-upload]","swapsrv list|info|get <nazwa> [wersja] [--kind RODZAJ]","swapsrv put <nazwa> <wersja> <plik> [--kind RODZAJ]","swapsrv nikto [URL]","swapsrv burp [--bind 127.0.0.1:8080]","swapsrv replicate pull|push|sync"],
  "SWAPSRV udostępnia między programami moduły źródłowe i gotowe artefakty Rust: .rlib, .so, .a, .o, binarki i paczki .rdza, z metadata platformy i wersji rustc, weryfikacją SHA-256 i podpisu HMAC. Publikowanie wymaga tokenu i zgody w configu. Nikto i burp to defensywny audyt własnego serwera i ruchu.",
  [("-h, --help","krótka pomoc, kod wyjścia 0"),("-V, --version","wersja"),("--kind RODZAJ","source|rlib|dylib|staticlib|object|binary|rdza-package"),("--platform P","filtr platformy"),("--force","wymuś nadpisanie przy publikacji")],
  "SWAPSRV_URL, SWAPSRV_TOKEN"),
 ("translate","0.4.0","tłumacz kodu między językami przez wspólny IR",
  ["translate --from \\fIjęzyk\\fR --to \\fIjęzyk\\fR [plik] [-o wyjście]","translate --from \\fIjęzyk\\fR --to \\fIjęzyk\\fR --run [-] [-- argumenty]"],
  "Translations tłumaczy podzbiór kodu między Rust, Python, Kotlin, JavaScript/Node, C, C++, Ruby i MOULD przez wspólny IR z analizą typów. To nie pełna kompatybilność języków; macierz konstrukcji jest w README Translations. Bez pliku albo z - czyta stdin (pipe), -o - pisze na stdout, --run tłumaczy i uruchamia także ze stdin. Programy język2język (py2rust itd.) mają ustaloną parę.",
  [("-h, --help","krótka pomoc, kod wyjścia 0"),("--version","wersja"),("--run","przetłumacz i uruchom wynik"),("-o PLIK","plik wyjściowy zamiast stdout")],
  "brak"),
 ("mouldc","0.1.1","kompilator języka MOULD do Rusta",
  ["mouldc build|run|check|emit \\fIplik.mould\\fR","mouldc fmt \\fIplik.mould\\fR [--check]","mouldc suggest [prefiks] [--file plik.mould]","mouldc repl"],
  "MOULD to język z blokami mould definiującymi kształty danych formowane w structy Rusta, uprawnieniami deklarowanymi w kodzie i manifestem .rdza w źródle. Składnia używa nawiasów kwadratowych: fn main[] { print[42]; }. Kompilacja przez IR Translations do Rusta i rustc. mouldc repl: interaktywna sesja, definicje się kumulują, gołe wyrażenia wypisują wynik, :help/:clear/:quit, działa też z pipe.",
  [("-h, --help","krótka pomoc, kod wyjścia 0"),("--version","wersja"),("--release","build zoptymalizowany"),("-o PLIK","plik wyjściowy")],
  "RUSTC"),
]

def esc(s): return s.replace("\\","\\e").replace("-","\\-")
def page(name, ver, short, synopsis, desc, opts, env, seealso):
    out=[f'.TH {name.upper()} 1 "{DATE}" "{name} {ver}" "ZLOM"',
         ".SH NAZWA", f"{esc(name)} \\- {esc(short)}",
         ".SH SKŁADNIA"]
    for s in synopsis: out.append(f".B {s}\n.br")
    out += [".SH OPIS", esc(desc), ".SH OPCJE"]
    for o,d in opts: out += [".TP", f".B {esc(o)}", esc(d)]
    out += [".SH ŚRODOWISKO", esc(env),
            ".SH KODY WYJŚCIA","0 sukces, 1 błąd, 2 błąd użycia.",
            ".SH ZOBACZ TAKŻE", ", ".join(f"{esc(x)}(1)" for x in seealso), ""]
    return "\n".join(out)

def main():
    outdir = sys.argv[1] if len(sys.argv)>1 else "man"
    os.makedirs(outdir, exist_ok=True)
    names=[m[0] for m in MAIN]
    pairs=[f"{a}2{b}" for a,_,_ in LANGS for b,_,_ in LANGS if a!=b]
    for name,ver,short,syn,desc,opts,env in MAIN:
        see=[n for n in names if n!=name]
        open(os.path.join(outdir,f"{name}.1"),"w").write(page(name,ver,short,syn,desc,opts,env,see))
    for a,an,ae in LANGS:
        for b,bn,be in LANGS:
            if a==b: continue
            name=f"{a}2{b}"
            syn=[f"{name} [plik.{ae}] [-o wyjście.{be}]", f"{name} [plik.{ae}] --run [-- argumenty]"]
            desc=(f"Tłumaczy podzbiór kodu {an} na {bn} przez wspólny IR Translations. "
                  f"Bez pliku wejściowego czyta stdin, bez -o pisze na stdout. "
                  f"--run tłumaczy i uruchamia wynik. To nie pełna kompatybilność języków.")
            opts=[("-h, --help","krótka pomoc, kod wyjścia 0"),("--version","wersja"),
                  ("-o PLIK","plik wyjściowy"),("--run","przetłumacz i uruchom")]
            open(os.path.join(outdir,f"{name}.1"),"w").write(
                page(name,"0.4.0",f"tłumacz kodu {an} -> {bn}",syn,desc,opts,"brak",["translate","zlom"]))
    print(f"wygenerowano {len(names)+len(pairs)} stron man w {outdir}/")

if __name__=="__main__": main()
