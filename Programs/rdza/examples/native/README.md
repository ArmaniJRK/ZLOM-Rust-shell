# COLA native przykład
Bez Cargo.toml: `cola build`, `cola run` w katalogu app/.
Zależność path budowana rekurencyjnie przez rustc, lockfile cola.lock.rdza.
Workspace: w katalogu examples/native/ `cola build` buduje członków
app+pomoc w kolejności zależności, `cola build -p pomoc` jednego,
`cola doc` pisze wspólną dokumentację z indeksem, `cola doctor`
sprawdza toolchain. Zależność SWAPSRV z wymaganiem semver np.
`modul = "swapsrv:modul@^1.2"` (offline: `--offline`, cache deps).
