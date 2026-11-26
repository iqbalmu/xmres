# xmres

A fast, keyboard-first API engineering toolkit for exploring, testing, debugging, and automating HTTP APIs from the terminal.

## Quick Start

```bash
# Build & install locally
cargo install --path .

# Initialize a project in your repo (creates .xmres/)
xmres init

# Launch the interactive TUI (opens Project Picker if current dir has no .xmres/)
xmres

# Or open a specific project directory directly
xmres open ./examples/jsonplaceholder
```

## CLI Usage

```bash
# Import an OpenAPI 3.0 YAML/JSON specification
xmres import openapi ./openapi.yaml --collection api

# Execute a saved request
xmres request users.list --env local

# Print a reproducible cURL command
xmres request users.list --curl

# Run assertion tests in CI (exits non-zero on failure)
xmres test --env local --json

# Store a secret (in .xmres/.secrets.local or OS keyring)
xmres secret set local api_token "secret-value"
xmres secret set local api_token "secret-value" --keyring

# View or search masked execution history
xmres history --limit 20
xmres history --search users
```

## TUI Keybindings

| Key | Action |
|-----|--------|
| `1` / `2` / `3` | Switch focus (Collections / Request / Response) |
| `Tab` / `Shift+Tab` | Switch sub-tabs within active pane (Body/Headers/Query/Auth/Tests or Response tabs) |
| `r` | Send current request |
| `Esc` | Cancel in-flight request / Exit Insert mode |
| `m` | Cycle HTTP method |
| `E` | Switch environment |
| `i` / `u` / `b` | Enter Insert mode (current field / URL / Body) |
| `e` | Open current Body/Tab in `$EDITOR` |
| `o` | Open / Switch / Init Project |
| `s` / `Ctrl+S` | Save current request |
| `n` / `R` / `d` | New request modal / Rename / Delete selected request |
| `Ctrl+P` / `?` | Open Command Palette / Show Keybindings Help |
| `q` | Quit |

## Workspace Structure

- `xmres` (`src/main.rs`) — Binary entrypoint (TUI when no args, CLI when subcommands given)
- `crates/core` — Domain models, variable interpolation (`{{var}}`), cURL export, assertion engine, OpenAPI 3.0 import
- `crates/http-client` — Async `reqwest` + `rustls` transport with timeout & cancellation
- `crates/storage` — `.xmres/` YAML persistence + SQLite execution history
- `crates/secrets` — `env` → OS `keyring` → `.xmres/.secrets.local` secret resolution & masking
- `crates/cli` — `clap` CLI automation interface
- `crates/tui` — `ratatui` + `crossterm` interactive terminal UI
