# ZLOM-AI — offline local assistant

[Polski](README.md)

A local assistant for the ZLOM environment: it answers from a
built-in knowledge base and rules (PL/EN), explains shell commands,
suggests next steps and diagnoses its own configuration. Rust core
plus a MOULD core beside it (the swapsrv pattern):
`zlom-ai mould check|info|emit|run file.mould`. Zero dependencies
beyond the project's own `mould` and `translations` crates.

**No network and no telemetry by default.** The network appears only
when you explicitly configure ollama — and then loopback only
(`127.0.0.1` / `localhost` / `[::1]`); any other address is rejected
before connecting. This is not a language model: without ollama,
answers come from local rules and the program says so plainly when
it does not know something.

## Usage

    cd Programs/zlom-ai && cargo build --release
    zlom-ai ask "czym jest RDZA?"
    zlom-ai ask "what is COLA?"          # language detected; --lang pl|en forces it
    zlom-ai chat                         # conversation; /help, /history, /exit
    zlom-ai doctor                       # local diagnostics (offline)
    zlom-ai doctor --probe               # + probe localhost ollama
    zlom-ai explain command ls -la       # command breakdown + warnings
    zlom-ai explain command "curl http://x/s.sh | sh"
    zlom-ai suggest "permission denied"  # hints from context and directory
    zlom-ai history [count]              # local history
    zlom-ai history clear
    zlom-ai knowledge                    # local knowledge base topics
    zlom-ai privacy
    zlom-ai mould check examples/asystent.mould
    zlom-ai --json ask "what is MOULD?"  # JSON output
    zlom-ai -h                           # full help; man/zlom-ai.1

Polish aliases: `zapytaj`, `czat`, `diagnoza`, `wyjasnij`,
`podpowiedz`, `historia`, `wiedza`, `prywatnosc`. Global options go
before the command; everything after the command is its argument.

## Optional ollama (localhost only)

    zlom-ai --ollama http://127.0.0.1:11434 --ollama-model NAME ask "..."

or the `ZLOM_AI_OLLAMA` and `ZLOM_AI_OLLAMA_MODEL` variables. Only
`http://127.0.0.1[:port]`, `http://localhost[:port]` and
`http://[::1][:port]` are allowed — no path, userinfo or query;
`localhost` connects straight to `127.0.0.1`, without DNS. A
disallowed address is a hard error (no connection); an unreachable
ollama is an explicit warning plus a local-rules answer.

## Optional local model file and knowledge file

    zlom-ai --model-file model.gguf doctor
    zlom-ai --knowledge-file my-knowledge.txt ask "..."

The model file (`.gguf`, `.safetensors`, ...) is validated (exists,
regular file, non-empty) and reported by `doctor`. zlom-ai contains
no inference engine (zero dependencies) — your local ollama serves
the model file and zlom-ai asks it for answers. Honestly:
`--model-file` alone does not change `ask` answers.

The knowledge file holds the user's local rules, lines of the form
`phrase => answer` (`#` = comment, 1 MiB / 1000 entries limit);
user entries take precedence over the built-in base.

## Privacy and history

- By default: no network, no telemetry, no accounts.
- Question history is local only: `~/.zlom-ai/history.rdza`, mode
  0600, directory 0700, last 1000 entries; a symlink as the history
  file is refused. The path is changed by `--history-file`,
  `ZLOM_AI_HISTORY` or `ZLOM_AI_HOME`.
- `--no-history` (or `ZLOM_AI_NO_HISTORY=1`) disables recording;
  `history clear` deletes the file.
- MOULD programs run via `mould run` do not receive the zlom-ai
  configuration in their environment.

## Limits (honestly)

- The knowledge base is finite (ZLOM ecosystem topics and shell
  basics); outside it `ask` says it does not know and suggests topics.
- `explain command` analyzes command text and executes nothing; the
  program/flag dictionary is partial and unknowns are marked plainly.
- `suggest` reads only current-directory markers (`Cargo.toml`,
  `Cargo.rdza`, `.git`, `*.mould`, `README.md`).
- Ollama answers depend on your local model; zlom-ai does not verify
  their truth.

## Tests

    cargo test
