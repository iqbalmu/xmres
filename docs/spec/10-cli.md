# CLI & Automation

> Asal: `api-tui-full-spec.md` §35–39, §67.

## CLI

Command structure:

```text
api-tui
├── init
├── request
├── send
├── test
├── run
├── import
├── export
├── diff
├── validate
├── env
└── history
```

Contoh:

```bash
api-tui
```

interactive TUI.

```bash
api-tui init
```

buat project.

```bash
api-tui request users.list
```

jalankan request.

```bash
api-tui test users
```

jalankan test suite.

```bash
api-tui run login-flow
```

jalankan workflow.

```bash
api-tui diff old.yaml new.yaml
```

API contract diff.

---

## CI/CD

CLI harus dapat bekerja tanpa TUI.

Contoh:

```bash
api-tui test --project . --suite smoke
```

Output harus human-readable secara default.

Future:

```bash
--format json
--format junit
```

Contoh:

```bash
api-tui test --format junit > test-results.xml
```

CI harus memiliki deterministic exit codes.

---

## Non-Interactive Mode

Jika stdin bukan TTY atau `--non-interactive` diberikan, jangan mencoba membuka TUI.

Contoh:

```bash
api-tui test --suite smoke --non-interactive
```

---

## Logging

Gunakan structured logging.

Default:

```text
quiet / clean
```

Debug:

```bash
api-tui --debug
```

Trace:

```bash
RUST_LOG=debug api-tui
```

Jangan log secrets.

---

## Configuration

Global config:

```text
~/.config/api-tui/config.toml
```

Project config:

```text
.api-tui/project.yaml
```

Project config harus portable.

---

## CLI Security

CI secrets harus dapat berasal dari:

```text
environment variables
CI secret manager
stdin
```

Jangan require interactive secret input dalam CI.
