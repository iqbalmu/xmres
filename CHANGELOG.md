# Changelog

All notable changes to `xmres` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.3.0] - 2026-12-31

### Added

- **Self-Update, Installer & Release Pipeline**
  - Added `xmres update` (and `--check`) subcommand to check for and install the latest release.
  - Added cross-platform `install.sh` one-liner installer (Linux/macOS with sha256 verification).
  - Added GitHub Actions release workflow building binaries and checksums for `x86_64`/`aarch64` on Linux and macOS on `v*` tag push.
- **TUI Demo & Sample Workspaces**
  - Added VHS recording tape (`demo/demo.tape`), `demo/hero.gif`, and `## Demo` section in `README.md`.
  - Added sample workspaces with local mock servers and specs: `examples/ecommerce-orders`, `examples/fintech-ledger`, and `examples/github-api`.

### Changed

- **Project Tab Shortcut & Keyboard Enhancement (`xmres-tui`)**
  - Switched project tab switching shortcut from `Alt+1..9` to `Ctrl+1..9` (updated Help modal and `README.md`).
  - Enabled Kitty keyboard enhancement flags (`DISAMBIGUATE_ESCAPE_CODES`) on supported terminals (such as Ghostty) with proper restore on exit, panic, and `$EDITOR` suspend.

## [0.2.0] - 2026-11-27

### Added

- **OpenAPI Contract Validation & API Diff (`xmres-core`, `xmres-app`, `xmres-cli`, `xmres-tui`)**
  - Deterministic OpenAPI 3.0 / 3.1 response contract validator (`xmres validate` and automatic validation when `openapi_spec` is linked in `.xmres/project.yaml` via `xmres import openapi --link`).
  - Semantic OpenAPI spec diff (`xmres diff <old> <new> [--json] [--fail-on-breaking]`) classifying `breaking`, `non_breaking`, and `unknown` changes, plus TUI **OpenAPI Spec Diff** modal via Command Palette.
  - Interactive **OpenAPI Explorer** modal in TUI (`Ctrl+P` → `OpenAPI Explorer`) to browse/filter spec endpoints and load request templates directly into the editor.
- **Response Compare, Collapsible JSON & Richer Timing**
  - Structural JSON diff engine (`xmres history --compare <id1> <id2>`) and TUI **Response Compare** modal supporting both History-vs-Current (`c`) and pinned History A-vs-B (`m` then `c`).
  - Collapsible JSON objects/arrays (`Enter` / `Space`) and copy JSONPath (`Y`) in the TUI Response `Body` viewer.
  - `TimingBreakdown` (`dns_ms`, `connect_ms`, `tls_ms`, `ttfb_ms`, `download_ms`, `total_ms`) with a dedicated TUI Response **Timing** tab waterfall view.
- **JUnit CI Output, History Retention & OAuth 2.0**
  - JUnit XML report output (`--format text|json|junit`) on both `xmres test` and `xmres run`.
  - Automatic history retention pruning (`500` most recent runs) and `xmres history --clear`.
  - `AuthConfig::OAuth2` supporting `client_credentials` (with in-memory token caching), `authorization_code` (+ PKCE S256 & local `127.0.0.1` loopback callback), `refresh_token` auto-refresh, session secret sanitization, and TUI Auth form editing.

## [0.1.0] - 2026-11-26

### Added

- **Interactive Terminal UI (`xmres-tui`)**
  - Three-pane keyboard-first workspace (`[1] Collections`, `[2] Request`, `[3] Response`) with mouse click, border-drag resizing, pane zoom (`z`/`f`), responsive narrow-terminal layout, and session persistence across restarts.
  - Multi-project tabs (`o`, `[`/`]`, `Alt+1..9`, `Ctrl+W`) plus Scratchpad quick-test mode with promote-to-project on save.
  - Collapsible collection tree with quick sidebar filter (`/`), unsaved dirty indicator (`●`), and unsaved-changes confirmation guard.
  - Structured request editing: URL bar with live resolved-variable preview and `{{var}}` autocomplete, `Body` type selector (`None`/`JSON`/`Form`/`Multipart`/`Raw`), `Headers`/`Query` tables, `Auth` forms (`None`/`Bearer`/`Basic`/`API Key` with reveal toggle), `Tests` editor, and `$EDITOR` fallback (`e`).
  - Clean inline editor with bracketed paste, undo/redo (`Ctrl+Z`/`Ctrl+Y`), word navigation/deletion, horizontal/vertical viewport scrolling, and on-demand JSON formatting/validation (`Ctrl+F`).
  - Response viewer with cached JSON syntax highlighting, animated loading spinner & elapsed timer, TTFB + total duration, human-readable byte sizes, `[TRUNCATED]` cap badge, wrap/horizontal scroll, Unicode-safe search (`/`/`n`/`N`), `✓ PASS`/`✗ FAIL` assertion badges, masked `cURL` preview, and clipboard copy (`y`, system clipboard + OSC 52).
  - Theme system (`T`) with `Dark`, `Light`, `ANSI` (terminal-native transparent), and `NoColor` (`NO_COLOR` / `--no-color`).
  - Built-in **Environment Manager (`E`)**, **Execution History viewer (`H`)** with search & replay, **Project Picker (`o`)** with recent projects and folder browser, **Command Palette (`Ctrl+P`)**, and scrollable **Help (`?`)**.
- **HTTP Runtime & Core Engine (`xmres-core`, `xmres-http-client`)**
  - Async `reqwest` + `rustls` transport with cancelable streaming body download, configurable max response size cap (default 10 MB), and TTFB measurement.
  - `multipart/form-data` uploads (text fields + async file attachments) and configurable `http:` transport controls (`cookie_jar`, `proxy_url`, redirect policy, `insecure_tls`, custom PEM `ca_cert_path`, `connect_timeout_ms`), plus explicit per-request/step `retry:` policies (`fixed`/`exponential`).
  - Variable interpolation with `{{var}}`, nested expansion, escape syntax (`\{{literal}}`), and dynamic helpers (`{{$uuid}}`, `{{$timestamp}}`, `{{$timestampMs}}`, `{{$isoTimestamp}}`, `{{$randomInt}}`, `{{$randomHex}}`).
  - Strict, quote-aware assertion engine supporting `expect`, `exists`/`not exists`, `==`/`!=`/`<`/`<=`/`>`/`>=`, `contains`, `matches`, `in [...]`, duration units (`500ms`), `body.items[0].id`, `.length`, `response.ttfb`, and `response.size`.
  - Response extractors (`$.token`, `$.items[0].id`, `headers.*`, `cookie.*`, `status`) and sequential multi-step **Workflow** engine (`.xmres/workflows/*.yaml`) with chaining, conditional `when` guards, and live TUI chaining.
  - **cURL importer** (`xmres import curl`) and **OpenAPI 3.0 / 3.1 importer** (`xmres import openapi`) with `$ref` resolution, path-level shared parameters, `{param}` → `{{param}}` conversion, schema/example body synthesis, and security-scheme detection.
- **CLI, Storage & Security (`xmres-cli`, `xmres-app`, `xmres-storage`, `xmres-secrets`)**
  - Shared `WorkspaceService` application layer used by both CLI and TUI.
  - CLI commands: `init`, `request` (`--curl`, `--show-secrets`, `--var`, `--json`), `test`, `run`, `workflow list`, `import openapi|curl`, `history`, `secret set` (with hidden prompt / `--stdin`), and `env` CRUD.
  - Secret resolution (`Env` → OS `Keyring` → atomic `0600` `.xmres/.secrets.local`), multi-variant secret masking (raw, URL-encoded, Base64) across `--curl`, CLI output, TUI status bar, and SQLite WAL history, plus session credential sanitization and storage path-traversal validation.

[0.2.0]: https://github.com/iqbalmu/xmres/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/iqbalmu/xmres/releases/tag/v0.1.0
