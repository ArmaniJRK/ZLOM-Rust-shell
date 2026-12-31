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
  ["zlom","zlom -c \\fIkomenda\\fR","zlom \\fIskrypt\\fR [argumenty]","zlom mux new|attach|list|kill \\fInazwa\\fR","zlom doctor [--json] [--fix]","zlom watch|session|sysmon","zlom cron add --every \\fIczas\\fR|--schedule \\fIharmonogram\\fR [--script \\fIplik\\fR] -- \\fIkomenda\\fR","zlom cron list|run|run-due|daemon [--detach|--stop]","zlom queue add [--priority \\fIN\\fR] [--retries \\fIN\\fR] -- \\fIkomenda\\fR","zlom queue list|run|worker [--detach|--stop]","zlom notify on|off|status|send|test|log","zlom notify run -- \\fIkomenda\\fR","zlom wrapper list|run|status|stop \\fImodul\\fR","zlom wrapper discover|publish|subscribe","android tools|devices|install|shell|logcat","flash PARTYCJA OBRAZ [--confirm SERIAL] [--dry-run]","serial list|open [PORT] [BAUD]|plink HOST"],
  "ZLOM to powłoka z inteligentnymi podpowiedziami, multiplekserem sesji i paneli, Plugin API 2.0, sandboxem full|limits|off, narzędziami doctor/android/flash/serial (adb/fastboot/heimdall/usb_modeswitch/plink, flash własnego urządzenia z potwierdzeniem serialem, allowlista partycji, bez unlock/FRP), doctor (--fix tworzy brakujące configi/katalogi 0600/0700, naprawia uprawnienia i usuwa martwe sockety mux, bez nadpisywania)/watch/session/sysmon/backup, automatyzacją cron (zadania cykliczne --every i harmonogram 5-polowy, daemon/run-due, ~/.zlom/cron.rdza 0600)/queue (kolejka sekwencyjna z priorytetami i ponowieniami, worker, ~/.zlom/queue.rdza)/notify (powiadomienia o błędach opt-in: log ~/.zlom/notifications.log, dzwonek, notify-send; watch --notify-on-error) oraz auto-tłumaczeniem skryptów obcych języków na Rust. Mysz i dotyk SGR 1006: edytor klik kursor/zaznaczanie OSC 52/kółko historia, TUI klikalne zakładki, mux przeciąganie granicy panelu i klik okna; ZLOM_MOUSE=0 wyłącza. Konfiguracja: ~/.zlom/config.rdza. W powłoce: help, man <program>.",
  [("-h, --help","krótka pomoc, kod wyjścia 0"),("-V, --version","wersja"),("--platform","wykryta platforma i możliwości"),("--sandbox[=full|limits|off]","piaskownica skryptu"),("--unsafe","wyłącz strażnika destrukcyjnych komend")],
  "ZLOM_THEME, ZLOM_NO_SUGGEST, ZLOM_NO_AUTOTRANSLATE, ZLOM_SANDBOX_MODE, ZLOM_MOUSE, ZLOM_NOTIFY, ZLOM_AUTOMATION_DIR, NO_COLOR"),
 ("rdza","0.7.0","menedżer pakietów RDZA",
  ["rdza install|remove|update|upgrade [pakiety]","rdza install ./\\fIplik.img\\fR|./\\fIplik.iso\\fR","rdza repo list|add|remove|enable|disable","rdza module search|install|publish|sign|verify","rdza autopsy|meth analyze \\fIplik\\fR","rdza ffi info|call|gen \\fIdeskryptor.rdza\\fR"],
  "RDZA instaluje pakiety i moduły z repozytoriów (main, testing, lokalne SWAPSRV, mirror) z priorytetami, transportem Tor/HTTPS i weryfikacją podpisów. Obsługuje archiwa .deb/.tar/.zip/.rpm/.apk i obrazy dyskowe .img/.iso budowane przez cola img/iso (FAT/ISO9660 natywnie, ext4 przez debugfs), snapshoty, audyt, Module Registry i Universal FFI. Manifest pakietu: rdza.rdza.",
  [("-h, --help","krótka pomoc, kod wyjścia 0"),("-V, --version","wersja"),("--tor|--no-tor","transport Tor/HTTPS"),("-y","zgoda na instalację (nie na skrypty maintainerów)")],
  "RDZA_HOME, RDZA_TOR, SWAPSRV_URL, SWAPSRV_TOKEN"),
 ("cola","0.7.0","natywny builder w miejscu cargo i make",
  ["cola build|check|test|run|clean [--release]","cola [cel-make] [-j N] [-C katalog]","cola apk build|check|install|run","cola chimera","cola maltego export","cola doctor","cola doc","cola watch [--once] [--interval 500ms] [--command check|build|test|run]","cola apk install|run [-s SERIAL] [--dry-run]","cola android|flash|serial|usb ...","cola img build \\fIkatalog\\fR -o \\fIplik.img\\fR [--fs fat16|fat32|ext4] [--bootable]","cola iso build \\fIkatalog\\fR -o \\fIplik.iso\\fR [--bootable] [--boot-image \\fIplik\\fR] [--efi-image \\fIplik\\fR]","cola img|iso verify|info \\fIplik\\fR [--sha256 \\fIsuma\\fR]"],
  "COLA buduje projekty z manifestem Cola.rdza/Cargo.rdza bezpośrednio przez rustc, bez cargo i bez TOML. Zależności path: i swapsrv:nazwa@wersja (semver), workspace'y, cache przyrostowy, lockfile cola.lock.rdza. cola watch przebudowuje projekt przy zmianie plików. Android-tools: cola apk install/run przez adb, cola flash fastboot/heimdall z potwierdzeniem serialem i allowlistą partycji (bez unlock/FRP), cola serial putty/plink/picocom, cola usb usb_modeswitch; instalacja narzędzi rdza install android-tools. Obrazy dyskowe: cola img buduje FAT16/FAT32 natywnie w Rust i ext4 przez mke2fs, z tabelą MBR i opcją bootable; cola iso buduje ISO9660+Joliet z El Torito (BIOS/UEFI); verify sprawdza strukturę i SHA-256, rdza install instaluje zawartość .img/.iso. Komendy cargo deleguje do prawdziwego cargo tylko w trybie zgodności.",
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
 ("zlom-edit","0.1.0","edytor tekstu i kodu ZLOM-EDIT",["zlom-edit [plik]","zlom-edit cat|highlight|find|replace plik","zlom-edit mould check|info|emit|run plik.mould"],"Edytor TUI z kolorowaniem składni wielu języków, integracja MOULD i Rust, bezpieczny zapis atomowy.",[("-h, --help","pomoc"),("--version","wersja")],"brak"),
 ("zlom-proc","0.1.0","menedżer procesów ZLOM-PROC",["zlom-proc list|tree|top|show","zlom-proc start|stop|kill|renice","zlom-proc service list|status|start|stop"],"Procesy z /proc, drzewo, priorytety, usługi, bezpieczeństwo kill/renice.",[("-h, --help","pomoc"),("--json","JSON")],"brak"),
 ("zlom-db","0.1.0","lokalna baza ZLOM-DB",["zlom-db set|get|delete|list|search","zlom-db table|config|service|ns","zlom-db export|import|backup|restore"],"Konfiguracja, historia, rejestr usług i dane aplikacji, transakcje 0600.",[("-h, --help","pomoc"),("--json","JSON")],"ZLOM_DB_PATH, ZLOM_DB_NS"),
 ("zlom-dev","0.1.0","centrum programistyczne ZLOM-DEV",["zlom-dev info|doctor","zlom-dev git status|log|branch","zlom-dev build|test|check|fmt|clippy","zlom-dev rdza|cola ..."],"Git, Rust, testy, diagnostyka, RDZA/COLA; push i install tylko z --yes.",[("-h, --help","pomoc"),("--json","JSON")],"ZLOM_DEV_GIT, ZLOM_DEV_COLA"),
 ("zlom-ai","0.1.0","offline asystent ZLOM-AI",["zlom-ai ask|chat|doctor","zlom-ai explain command ...","zlom-ai suggest"],"Offline baza wiedzy PL/EN, opcjonalna ollama tylko loopback, historia 0600.",[("-h, --help","pomoc"),("--json","JSON")],"ZLOM_AI_OLLAMA, ZLOM_AI_NO_HISTORY"),
 ("zlom-usb","0.1.0","zarządzanie USB ZLOM-USB",["zlom-usb list|info|block|detect","zlom-usb mount|umount|eject|modeswitch","zlom-usb format --confirm-device /dev/..."],"USB z sysfs, mount/eject/modeswitch, wykrywanie adb/fastboot/heimdall, format tylko removable z potwierdzeniem.",[("-h, --help","pomoc"),("--json","JSON")],"ZLOM_USB_SYSFS"),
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
