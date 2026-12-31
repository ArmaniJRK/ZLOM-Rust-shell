# Changelog

## 0.1.0

- CX80 knowledge topic (the x8 language): `zlom-ai ask "what is
  CX80?"` answers that it is the all-languages-in-one-program
  package and zlom-ai is its guardian (cx80 check/guard).

- ZLOM-AI: new offline local assistant program, Rust core + MOULD
  core beside it (the swapsrv pattern, `../mould` and
  `../../Translations` dependencies, `zlom-ai mould check|info|emit|run`).
- No network and no telemetry by default: answers from a local
  PL/EN knowledge base and rules (`ask`, `chat`), an honest fallback
  outside the base, an optional user knowledge file
  (`--knowledge-file`, `phrase => answer` lines).
- `explain command`: shell command breakdown (program, flags,
  arguments, pipes, redirections) and warnings about dangerous
  patterns (rm -rf, curl | sh, dd to a device, mkfs, chmod 777,
  git push --force, fork bomb). Nothing is executed.
- `suggest`: next-command hints from error context and
  current-directory markers; `doctor [--probe]`: local diagnostics
  (network/ollama, model, knowledge, history, MOULD core).
- Optional ollama only after explicit configuration and loopback
  only (`--ollama http://127.0.0.1:11434`, `--ollama-model`); other
  addresses rejected before connecting, localhost without DNS. An
  optional local model file (`--model-file`) is validated and
  reported by doctor; inference is done by local ollama (no
  built-in engine).
- Local history `~/.zlom-ai/history.rdza` (0600, directory 0700,
  last 1000 entries, symlinks refused), `--no-history`,
  `history [count]|clear`. `--json` output, Polish aliases,
  `-h`/`--help`, `--version`, man/zlom-ai.1, README and CHANGELOG
  PL+EN, Cargo.toml + Cargo.rdza, examples/asystent.mould example.
