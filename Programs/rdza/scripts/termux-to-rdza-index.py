#!/usr/bin/env python3
"""Konwerter indeksu apt Termuxa (Packages) do indeksu RDZA (index.json).

Pobiera https://packages.termux.dev/apt/termux-main/dists/stable/main/binary-aarch64/Packages
i zapisuje repo/termux-index.json w formacie RegistryIndexWire RDZY:
{"packages": [{name, version, url, sha256, description, depends, conflicts,
               provides, recommends, suggests, source}, ...]}

Użycie:
    python3 scripts/termux-to-rdza-index.py [--arch aarch64] [--out repo/termux-index.json]
    python3 scripts/termux-to-rdza-index.py --input Packages --out repo/termux-index.json

Odświeżanie: uruchom ponownie, zacommituj repo/termux-index.json i wypchnij;
użytkownicy dodają repo raz:
    rdza repo add termux https://raw.githubusercontent.com/ArmaniJRK/ZLOM-Rust-shell/main/repo/termux-index.json --priority 800 --transport https
    rdza update

Uwagi: pakiety to .deb aarch64 z Termuxa; RDZA instaluje .deb z pliku/URL,
zależności mapowane są z pola Depends (pierwsza alternatywa przy "|",
ograniczenie wersji w nawiasie zachowane jako tekst). Indeks niepodpisany,
nie dodawać z --signed.
"""
import argparse
import json
import re
import sys
import urllib.request

BASE = "https://packages.termux.dev/apt/termux-main"
URL_TMPL = BASE + "/dists/stable/main/binary-{arch}/Packages"


def parse_packages(text):
    """Parsuj format Debian control (akapit = pakiet, kontynuacja spacją)."""
    packages = []
    current = {}
    last_key = None
    for line in text.splitlines() + [""]:
        if not line.strip():
            if current:
                packages.append(current)
            current, last_key = {}, None
            continue
        if line[0] in " \t" and last_key:
            current[last_key] += "\n" + line.strip()
            continue
        if ":" in line:
            key, value = line.split(":", 1)
            last_key = key.strip()
            current[last_key] = value.strip()
    return packages


def normalize_version(version):
    """Wersja Debian -> semver wymagany przez RDZA.

    '1:0.16-1' -> '0.16.0-1', '1.4rc5-13' -> '1.4.0-rc5.13',
    '16.0.0.4-4' -> '16.0.0-4.4', '20260817.0' -> '20260817.0.0'.
    Oryginał zachowywany jest w opisie pakietu.
    """
    v = re.sub(r"^\d+:", "", version.strip())  # epoka
    v = v.replace("+", ".").replace("~", "-")
    core, _, revision = v.partition("-")
    parts = re.findall(r"\d+|[A-Za-z]+", core)
    nums, suffix = [], []
    for part in parts:
        if part.isdigit() and not suffix:
            nums.append(str(int(part)))  # bez zer wiodących
        else:
            suffix.append(part.lstrip("0") or "0" if part.isdigit() else part)
    while len(nums) < 3:
        nums.append("0")
    extra = nums[3:]
    pre = suffix + extra
    if revision:
        pre += [p.lstrip("0") or "0" if p.isdigit() else p
                for p in re.findall(r"\d+|[A-Za-z]+", revision)]
    result = ".".join(nums[:3])
    if pre:
        result += "-" + ".".join(pre)
    return result


def normalize_constraint(constraint):
    """'>= 1:4.1.1' -> '>= 4.1.1', '= 8.24.0-1' bez zmian."""
    m = re.match(r"^(<<|<=|>=|>>|=|<|>)?\s*(\S+)$", constraint.strip())
    if not m:
        return constraint
    op, ver = m.group(1) or "", m.group(2)
    op = {"<<": "<", ">>": ">"}.get(op, op)
    return f"{op} {normalize_version(ver)}".strip()


def normalize_name(name):
    """Nazwa Debian -> nazwa RDZA (tylko [A-Za-z0-9_-]).

    'libc++' -> 'libc-plus-plus', 'dotnet8.0' -> 'dotnet8-0'.
    Stosowane konsekwentnie do nazw, zależności i provides.
    """
    return name.replace("+", "-plus").replace(".", "-")


def parse_depends(field):
    """'python (>= 3.11), foo | bar' -> {'python': '>= 3.11', 'foo': ''}"""
    depends = {}
    for part in (field or "").split(","):
        part = part.strip()
        if not part:
            continue
        first = part.split("|")[0].strip()  # pierwsza alternatywa
        m = re.match(r"^([A-Za-z0-9][A-Za-z0-9+.\-]*)\s*(?:\(([^)]*)\))?", first)
        if m:
            depends[normalize_name(m.group(1))] = normalize_constraint(m.group(2) or "")
    return depends


def parse_names(field):
    names = []
    for part in (field or "").split(","):
        part = part.split("|")[0].strip()
        m = re.match(r"^([A-Za-z0-9][A-Za-z0-9+.\-]*)", part)
        if m:
            names.append(normalize_name(m.group(1)))
    return names


def convert(packages, base=BASE):
    out = []
    for p in packages:
        name, version = p.get("Package"), p.get("Version")
        filename, sha256 = p.get("Filename"), p.get("SHA256")
        if not (name and version and filename and sha256):
            continue
        desc = (p.get("Description") or "").splitlines()[0].strip()
        normalized = normalize_version(version)
        if normalized != version or normalize_name(name) != name:
            desc = f"{desc} (Termux {name} {version})"
        out.append({
            "name": normalize_name(name),
            "version": normalized,
            "url": f"{base}/{filename}",
            "sha256": sha256,
            "description": desc,
            "depends": parse_depends(p.get("Depends")),
            "conflicts": parse_names(p.get("Conflicts")),
            "provides": parse_names(p.get("Provides")),
            "recommends": parse_names(p.get("Recommends")),
            "suggests": parse_names(p.get("Suggests")),
            "source": p.get("Homepage") or base,
        })
    out.sort(key=lambda p: p["name"])
    return {"packages": out}


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--arch", default="aarch64")
    ap.add_argument("--input", help="lokalny plik Packages zamiast pobierania")
    ap.add_argument("--out", default="repo/termux-index.json")
    args = ap.parse_args()

    if args.input:
        text = open(args.input, encoding="utf-8", errors="replace").read()
    else:
        url = URL_TMPL.format(arch=args.arch)
        print(f"Pobieram {url}", file=sys.stderr)
        req = urllib.request.Request(url, headers={"User-Agent": "rdza-index-converter"})
        text = urllib.request.urlopen(req, timeout=60).read().decode(errors="replace")

    index = convert(parse_packages(text))
    with open(args.out, "w", encoding="utf-8") as f:
        json.dump(index, f, ensure_ascii=False, indent=1)
        f.write("\n")
    print(f"Zapisano {len(index['packages'])} pakietów do {args.out}", file=sys.stderr)


if __name__ == "__main__":
    main()
