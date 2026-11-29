# Changelog

## 0.3.2

- Render a compact 4×4 Braille pixel-orbit loading animation directly inside `PromptDock`, restoring full `FeedView` viewport height.
- Add `Shift+↑/↓`, `Ctrl+↑/↓`, `Alt+↑/↓`, `Ctrl+B`/`Ctrl+F`, and `Ctrl+Home`/`Ctrl+End` feed scrolling with a `· ↑ scrolled` indicator.
- Visually differentiate user prompts (`▌ you › ...` in cyan) from assistant responses (`◆ ...` in green with fenced code blocks).

## 0.3.1

- Add `opencode-go` (`https://opencode.ai/zen/go/v1`) preset, `opencode-zen` / `opencode-go` aliases, and `public` free-tier fallback for OpenCode Zen.
- Treat empty `config.json` files as default without warnings.
- Offer connection testing inside `--setup` for all providers, add `/test` and `/setup` commands inside the REPL, and prompt to start chatting directly after `--setup`.
- Cache `available_models` per active route in `Router` and show a loading spinner while `/cost` fetches pricing.

## 0.3.0

- Streamline provider setup for `opencode`, `openrouter`, and all built-in presets:
  - Support direct `smolkoda --setup [PROVIDER]` (skipping the provider picker when a preset is named).
  - Support non-interactive one-command setup with `--setup [PROVIDER] --api-key ... --model ...`.
  - Show `[env]`, `[saved]`, and `[local]` readiness badges in setup and `/provider` pickers, and preserve existing keys on blank input.
- Replace the dither loading bar with a 6×6 pixel-orbit loading animation above the prompt dock.

## 0.2.0

- Add CI for formatting, Clippy, tests, and the declared Rust 1.88 MSRV.
- Add contributor, security, and agent guidance plus build/test documentation.
- Add tests for provider configuration, response parsing, and file tools.
- Add scrollable terminal pickers for provider and model selection.
- Add `opencode` (OpenCode Zen) provider preset with `cost.text` pricing support.
- Add pinned bottom `PromptDock` with scrollable `FeedView`, collapsible tool bursts, square-wave status animation, and clean `Ctrl-C` interrupt handling.
- Consolidate model selection under `/model`; the separate `/models` command is removed.
- Show model pricing and cost tiers (`free`, `cheap`, `standard`, `expensive`) in setup and `/model` when provided by `/models`, and add `/cost` for session token usage and cost.
- Use the operating system certificate store for HTTPS provider connections.
- Fix the documented install command to use the Git repository until the crate is published.

## 0.1.0

- Voice mode: `/voice [seconds]` records a spoken prompt, transcribes it (OpenRouter Whisper), runs the agent turn, and speaks the reply (Fish Audio).

## 0.0.1

Initial release of smolkoda as a Rust command-line coding harness.

- OpenAI Chat Completions and Anthropic Messages provider protocols, with configurable provider profiles and fallback routes.
- Six tools for reading, writing, editing, finding files, searching text, and running shell commands.
- Interactive setup, model discovery, one-shot prompts, and an interactive terminal session.
