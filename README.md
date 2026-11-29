# smolkoda

The smallest useful agentic coding harness, in Rust. One binary, six tools, and
a provider layer that speaks both OpenAI-compatible and Anthropic-compatible
APIs.

```bash
cargo build --release
./target/release/smolkoda --setup
./target/release/smolkoda
```

No interpreter or SDKs. The only network dependency is the provider you
configure.

## Install

Prebuilt binaries for Linux (x86_64/aarch64), macOS (x86_64/aarch64), and Windows (x86_64) are available on the [releases page](https://github.com/kyambuthia/smolkoda/releases).

Or install from the repository with Cargo (crates.io publishing is not available yet):

```bash
cargo install --git https://github.com/kyambuthia/smolkoda --locked
smolkoda --setup
```

## Architecture

Three named pieces do the work:

| Piece | File | Responsibility |
|---|---|---|
| **looper** | `src/looper.rs` | The agentic loop (named after the film). Runs a turn, executes tool calls, and commits the feed only when the turn succeeds. Capped at 50 steps. |
| **feed** | `src/feed.rs` | The timeline. Ordered user / assistant / tool-result events, converted to each provider's message format on demand. |
| **router** | `src/router.rs` | Routes model calls. Normalizes Anthropic Messages and OpenAI Chat Completions, and falls back through configured routes on 429, 5xx, and connection errors. |

Supporting modules:

- `src/presets.rs` — built-in provider presets.
- `src/config.rs` — profiles, env overrides, config file, secret references.
- `src/tools.rs` — `read`, `write`, `edit`, `glob`, `grep`, `bash`.
- `src/setup.rs` — interactive provider wizard.
- `src/ui.rs` — terminal output.
- `src/voice.rs` — `/voice` recording, transcription, and speech playback.

## Provider setup

Run `smolkoda --setup` and pick a preset or choose **custom** for any endpoint
that speaks OpenAI Chat Completions or Anthropic Messages. You can also jump
straight to a preset or configure it in one command:

```bash
smolkoda --setup opencode
smolkoda --setup openrouter --api-key env:OPENROUTER_API_KEY --model anthropic/claude-sonnet-4.5
``` Preset setup is a
short flow: choose a provider, paste its API key when needed (the input stays
hidden), then select a model. Presets fill in the endpoint automatically. If a
provider's model list cannot be loaded, smolkoda offers its suggested models.
Provider and model lists use an interactive terminal picker: Up/Down scroll,
PageUp/PageDown move by a page, Home/End jump to either edge, Enter selects,
and Esc cancels. Non-interactive shells keep the numbered prompt fallback.

Built-in presets:

| Hosted | Local | Compatible |
|---|---|---|
| Anthropic, OpenAI, OpenRouter, OpenCode Zen, RunInfra | Ollama, LM Studio, vLLM, llama.cpp | Google Gemini, DeepSeek, xAI, Groq, Mistral, Cohere, Together, Fireworks, Cerebras, Moonshot, GitHub Models, Azure OpenAI |

Each profile stores its own protocol, base URL, model, auth style, headers, and
API key. Add as many profiles as you like and switch with `/provider NAME`.
When a preset's API key environment variable is available, setup uses it
automatically and stores an `env:NAME` reference, so there is no need to paste
the key into the wizard. Setup queries the provider's `/models` endpoint and
lets you choose from the models it returns. If the endpoint is unavailable,
you can still enter a model ID manually.

RunInfra's preset uses `https://api.runinfra.ai/v1` and reads
`RUNINFRA_GATEWAY_KEY` (or `RUNINFRA_API_KEY`). Its Anthropic-compatible
Messages endpoint is the same base URL; use protocol `anthropic` if you prefer
that wire format. RunInfra recommends a larger output budget for reasoning
models; add `"max_tokens": 16384` to the profile if replies get cut off.

### Custom endpoints

- **OpenAI-compatible**: protocol `openai`, base URL such as
  `https://gateway.example.com/v1`, auth `bearer`.
- **Anthropic-compatible**: protocol `anthropic`, base URL such as
  `https://proxy.example.com/v1`, auth `x-api-key` or `bearer`.
- **Azure OpenAI**: use the full deployment endpoint including the query string
  (`.../chat/completions?api-version=...`) and auth `api-key`.
- **Local servers**: auth `none`; no API key is stored.

## Config

Default location: `$SMOLKODA_CONFIG`, or
`$XDG_CONFIG_HOME/smolkoda/config.json`, or `~/.config/smolkoda/config.json`.
The file is written with mode `0600`.

```json
{
  "active": "work",
  "providers": {
    "work": {
      "preset": "openrouter",
      "api_key": "env:OPENROUTER_API_KEY",
      "model": "anthropic/claude-sonnet-4.5",
      "fallbacks": ["local"]
    },
    "local": {
      "protocol": "openai",
      "base_url": "http://localhost:11434/v1",
      "auth": "none",
      "api_key": "",
      "model": "qwen3:8b"
    }
  }
}
```

API keys can be literal, `env:NAME`, or `${NAME}`. Prefer env references so the
secret stays out of the file.

Optional profile fields: `headers` (object), `max_tokens`, `max_tokens_param`
(`max_tokens` or `max_completion_tokens`), `temperature`, `timeout` (seconds),
and `fallbacks` (profile names tried in order for retryable failures).

## Commands

- `/provider [name]` — open a scrollable provider picker or switch by name (opens setup if a key is missing)
- `/model [name]` — open a scrollable model picker (with pricing/cost tier when available) or set the model directly
- `/cost` — show session token usage and estimated or reported cost
- `/config` — show the active route
- `/voice [seconds]` — record a spoken prompt and speak the reply (default: 8 seconds)
- `/clear` — clear the conversation
- `/quit` — quit

Voice mode waits for Enter before recording, then uses OpenRouter's Whisper
Large V3 Turbo for transcription and Fish Audio Drama 3 for speech output. It
needs an OpenRouter API key (the
`OPENROUTER_API_KEY` environment variable or a saved `openrouter` profile) and
the `ffmpeg` and `ffplay` commands available locally.
On Linux it tries PulseAudio and then ALSA for microphone capture. Set
`SMOLKODA_AUDIO_INPUT` to an ffmpeg input such as `alsa:hw:1,0` to choose a
different device. `SMOLKODA_FFMPEG` and `SMOLKODA_FFPLAY` can override the
command names.

## CLI

```bash
smolkoda "explain this repo"          # one-shot
smolkoda --provider local             # start with a profile
smolkoda --model gpt-5.2              # override the model
smolkoda --test                       # test the route and exit
smolkoda --list-providers             # show presets and profiles
smolkoda --config ./smolkoda.json     # use another config file
```

Env overrides: `SMOLKODA_PROVIDER`, `SMOLKODA_MODEL`, `SMOLKODA_BASE_URL`,
`SMOLKODA_API_KEY`, `SMOLKODA_PROTOCOL`, `SMOLKODA_MAX_TOKENS`,
`SMOLKODA_TEMPERATURE`, `SMOLKODA_TIMEOUT`, `SMOLKODA_CONFIG`.

## Tools

| Tool | Description |
|---|---|
| `read` | Read a text file with line numbers and 1-based offset/limit |
| `write` | Write a file, creating parent directories |
| `edit` | Replace a unique string, or all occurrences with `all=true` |
| `glob` | Find files by pattern, newest first |
| `grep` | Regex search, max 100 hits, skips build/VCS directories |
| `bash` | Stream shell output, 30s default timeout, 40k character cap |

## Notes

- The harness uses native tool calling. The model/provider must support it.
- HTTPS provider connections use the operating system certificate store, including custom enterprise or sandbox CA certificates.
- Tools run with your user's permissions: `bash` can execute anything and `write`/`edit` can change any file you can. Use a container or VM for untrusted repositories.
- API keys are stored as plaintext unless you use `env:NAME` or `${NAME}`. The config file is written with mode `0600`.
- The project is intentionally small. Read the modules in order:
  `feed` → `router` → `looper`.

## Development

Requirements: Rust 1.88 or newer (`rust-version` in `Cargo.toml`) and, on Linux
arm64 releases, `gcc-aarch64-linux-gnu` for cross-compiling.

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked --all-targets
```

CI runs the same checks on every push and pull request, plus a Rust 1.88 MSRV
check. See `CONTRIBUTING.md` for the full workflow and `SECURITY.md` for
reporting vulnerabilities. Release builds run on `v*` tags; the tag drives the
archive and release names.
