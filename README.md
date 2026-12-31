# xmres

A fast, keyboard-first API engineering toolkit for exploring, testing, debugging, and automating HTTP APIs from the terminal.

```bash
xmres init                              # initialize .xmres/ in your repo
xmres                                   # launch the interactive TUI
xmres test --env local --format junit   # run assertions in CI
```

## Demo

![xmres TUI demo](demo/hero.gif)

*Direct capture of the terminal UI running against the bundled mock server in [examples/ecommerce-orders](examples/ecommerce-orders): navigating collections, sending `POST /auth/login` with passing assertions (`✓`), filtering requests with `/`, running `GET /products`, browsing linked endpoints in the OpenAPI Explorer (`Ctrl+P`), and inspecting execution history (`H`).*

## Requirements

- Rust toolchain **1.85+** (Rust Edition 2024)

## Quick Start

```bash
# Install via one-liner (Linux / macOS)
curl -fsSL https://raw.githubusercontent.com/iqbalmu/xmres/master/install.sh | sh

# Or build & install from local source
cargo install --path .

# Check for or install updates
xmres update --check
xmres update

# Initialize a project in your repo (creates .xmres/)
xmres init

# Launch the interactive TUI (opens Project Picker if current dir has no .xmres/)
xmres

# Or open a specific project directory directly (with optional --no-color)
xmres open ./examples/jsonplaceholder
xmres --no-color --project ./examples/jsonplaceholder
```

## CLI Usage

```bash
# Import an OpenAPI 3.0 or 3.1 YAML/JSON specification (resolves $ref, schemas, auth; --link attaches spec to project.yaml)
xmres import openapi ./openapi.yaml --collection api --link

# Validate responses against a linked or explicit OpenAPI 3.0/3.1 contract
xmres validate --env local
xmres validate users.list --spec ./openapi.yaml --json

# Compare two OpenAPI specs for breaking / non-breaking / unknown changes
xmres diff ./openapi-v1.yaml ./openapi-v2.yaml --fail-on-breaking

# Import a cURL command (inline, @file, or --stdin)
xmres import curl "curl -X POST https://api.example.com/users -H 'Authorization: Bearer tok' -d '{\"name\":\"Ada\"}'" --collection api
pbpaste | xmres import curl --stdin --collection api

# Execute a saved request with optional runtime --var overrides
xmres request users.list --env local --var page=2

# Print a reproducible cURL command (secrets masked by default; opt-in --show-secrets)
xmres request users.list --curl
xmres request users.list --curl --show-secrets

# Run assertion tests in CI (supports --format text|json|junit; exits non-zero on failure)
xmres test --env local --json
xmres test --env local --format junit > test-results.xml

# Run a chained multi-step workflow (.xmres/workflows/<id>.yaml)
xmres workflow list
xmres run auth-flow --env local --var email=ada@example.com --format junit

# Store a secret safely via hidden prompt or --stdin (in .xmres/.secrets.local or OS keyring)
xmres secret set local api_token
printf '%s' "$API_TOKEN" | xmres secret set local api_token --stdin --keyring

# View, search, compare, or clear masked execution history
xmres history --limit 20
xmres history --search users
xmres history --compare <id1> <id2>
xmres history --clear
```

## Dynamic Variables, Chaining & HTTP Controls

- **Dynamic helpers**: `{{$uuid}}`, `{{$timestamp}}`, `{{$timestampMs}}`, `{{$isoTimestamp}}`, `{{$randomInt}}`, `{{$randomHex}}` (escape literal braces with `\{{literal}}`).
- **Response extractors (`extract:`)**: `$.token`, `$.user.id`, `$.items[0].name`, `headers.x-request-id`, `cookie.sid`, `status` — chain automatically in workflows and live TUI tabs.
- **Assertions**: `status == 200`, `expect status in [200, 201]`, `response.time < 500ms`, `response.ttfb < 100ms`, `body.items[0].id == 42`, `body.items.length > 0`, `body.token exists`.
- **HTTP transport controls** in `.xmres/project.yaml` under `http:`: `cookie_jar`, `proxy_url`, `follow_redirects`, `max_redirects`, `insecure_tls`, `ca_cert_path`, `connect_timeout_ms`, `max_response_bytes`, plus explicit per-request/step `retry:` policies.

## TUI Keybindings

| Key | Action |
|-----|--------|
| `1` / `2` / `3` | Switch focus (Collections / Request / Response) |
| `Tab` / `Shift+Tab` | Switch sub-tabs within active pane |
| `r` / `F5` | Send current request (`Esc` cancels in-flight) |
| `m` / `E` | Cycle HTTP method / Open Environment Manager |
| `i` / `u` / `b` | Enter Insert mode (current field / URL / Body) |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo in Insert mode (`Ctrl+W` deletes word) |
| `Ctrl+F` / `e` | Format JSON Body / Open Body or Response in `$EDITOR` |
| `Left` / `Right` | Cycle Body type (`None`/`JSON`/`Form`/`Multipart`/`Raw`) or Auth type |
| `/` | Filter Collections (in sidebar) or Search Response (in response pane) |
| `y` / `c` / `H` | Copy Response/cURL to clipboard / View masked cURL / Execution History |
| `T` / `z` / `\` | Cycle Theme (`Dark`/`Light`/`ANSI`/`NoColor`) / Zoom pane / Toggle sidebar |
| `o` / `[` `]` / `Ctrl+1..9` | Open Project / Switch open Project tabs (`Ctrl+W` in Normal closes tab) |
| `s` / `Ctrl+S` | Save current request |
| `n` / `R` / `d` | New request / Rename / Delete selected request |
| `Enter` / `Space` / `Y` | Collapse/expand JSON node or copy JSONPath (in Response `Body`) |
| `m` / `c` (in History) | Pin History entry `A` / Compare `A` vs `B` (or vs current response) |
| `Ctrl+P` / `?` / `q` | Command Palette (incl. OpenAPI Explorer & Spec Diff) / Help / Quit |

## Workspace Structure

- `xmres` (`src/main.rs`) — Binary entrypoint (TUI when no subcommand, CLI when subcommands given)
- `crates/core` — Domain models, variables & dynamic helpers, assertions, extractors, workflows, cURL export/import, OpenAPI 3.0/3.1 import
- `crates/http-client` — Async `reqwest` + `rustls` transport with streaming cancel, multipart uploads, cookie jar, proxy/TLS/redirects, TTFB & explicit retries
- `crates/storage` — Atomic `.xmres/` YAML persistence + SQLite WAL execution history + sanitized session state
- `crates/secrets` — `env` → OS `keyring` → atomic `0600` `.secrets.local` resolution & multi-variant masking
- `crates/app` — Shared `WorkspaceService` & `Workflow` runner used by both CLI and TUI
- `crates/cli` — `clap` CLI automation interface
- `crates/tui` — Modular `ratatui` + `crossterm` interactive terminal UI

## Changelog & License

- Release history: [CHANGELOG.md](CHANGELOG.md)
- Licensed under the [MIT License](LICENSE)
