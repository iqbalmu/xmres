# Arsitektur

> Asal: `api-tui-full-spec.md` §4–7, §49–56.

## Technology Stack

Gunakan Rust sebagai bahasa utama.

### Runtime

- Rust stable
- Tokio

### TUI

- ratatui
- crossterm

### HTTP

- reqwest
- rustls

Prefer HTTP/2 support.
HTTP/3 dapat menjadi future capability dan **bukan requirement MVP**.

### Serialization

- serde
- serde_json
- serde_yaml

### CLI

- clap

### Error Handling

- thiserror untuk typed domain errors
- anyhow pada application boundary jika diperlukan

### Async / concurrency

- tokio
- futures bila diperlukan

### Storage

Gunakan file-based project storage untuk MVP.

Direktori:

```text
.api-tui/
├── project.yaml
├── environments/
├── collections/
├── contracts/
├── workflows/
└── history/
```

SQLite dapat ditambahkan kemudian untuk local indexing/history skala besar.

### Secrets

Abstraksikan secret storage:

```text
SecretStore
├── env
├── keyring
└── file fallback
```

Jangan membuat secret management bergantung pada satu OS.

---

## High-Level Architecture

```text
                         ┌─────────────────────┐
                         │        TUI          │
                         └──────────┬──────────┘
                                    │
                         ┌──────────▼──────────┐
                         │   Application Layer │
                         └──────────┬──────────┘
                                    │
              ┌─────────────────────┼─────────────────────┐
              │                     │                     │
       ┌──────▼──────┐      ┌──────▼──────┐      ┌──────▼──────┐
       │ Request Core │      │ Test Engine │      │ Workflow    │
       │              │      │             │      │ Engine      │
       └──────┬──────┘      └──────┬──────┘      └──────┬──────┘
              │                     │                     │
              └─────────────────────┼─────────────────────┘
                                    │
                         ┌──────────▼──────────┐
                         │    Domain / Core    │
                         └──────────┬──────────┘
                                    │
                ┌───────────────────┼───────────────────┐
                │                   │                   │
          HTTP Transport       Persistence          Secrets
                │                   │                   │
             reqwest             filesystem          keyring
```

---

## Repository Structure

Gunakan struktur modular seperti:

```text
api-tui/
├── Cargo.toml
├── Cargo.lock
├── README.md
├── LICENSE
├── docs/
│   ├── architecture.md
│   ├── product.md
│   └── development.md
│
├── crates/
│   ├── core/
│   │   ├── src/
│   │   │   ├── lib.rs
│   │   │   ├── request/
│   │   │   ├── response/
│   │   │   ├── environment/
│   │   │   ├── collection/
│   │   │   ├── workflow/
│   │   │   ├── testing/
│   │   │   ├── contract/
│   │   │   ├── diff/
│   │   │   ├── variables/
│   │   │   └── error.rs
│   │
│   ├── http-client/
│   │   └── src/
│   │
│   ├── storage/
│   │   └── src/
│   │
│   ├── secrets/
│   │   └── src/
│   │
│   ├── cli/
│   │   └── src/
│   │
│   └── tui/
│       └── src/
│           ├── app.rs
│           ├── event.rs
│           ├── keymap.rs
│           ├── state/
│           ├── screens/
│           ├── widgets/
│           └── ui/
│
└── tests/
    ├── integration/
    └── fixtures/
```

Jika workspace multi-crate terbukti terlalu berat pada fase awal, implementasikan sebagai satu crate modular terlebih dahulu, tetapi pertahankan batas module agar ekstraksi crate mudah dilakukan.

---

## Domain Model

### Project

```text
Project
- id
- name
- version
- environments
- collections
- contracts
- workflows
- settings
```

### Environment

```text
Environment
- id
- name
- variables
- secrets
```

Contoh:

```yaml
name: staging

variables:
  base_url: https://staging.example.com
  api_version: v1

secrets:
  api_token:
    source: keyring
```

### Request

```text
Request
- id
- name
- method
- url
- query
- headers
- cookies
- auth
- body
- pre_request
- tests
```

### Response

```text
Response
- status
- headers
- body
- size
- timing
- protocol
- cookies
```

### Test

```text
Test
- id
- name
- expression
- expected
- severity
```

### Workflow

```text
Workflow
- id
- name
- steps
- variables
- conditions
- outputs
```

---

## Persistence Format

Prioritaskan format yang:

- human readable
- git friendly
- deterministic
- diffable
- versionable

YAML cocok untuk project definitions.

JSON dapat digunakan untuk data machine-generated tertentu.

Jangan menyimpan history besar ke project Git secara default.

---

## Example Project

```text
my-api/
├── .api-tui/
│   ├── project.yaml
│   ├── environments/
│   │   ├── local.yaml
│   │   └── staging.yaml
│   ├── collections/
│   │   ├── auth.yaml
│   │   └── users.yaml
│   ├── workflows/
│   │   └── login-flow.yaml
│   └── contracts/
│       └── openapi.yaml
│
├── src/
└── ...
```

Project API tool harus dapat hidup berdampingan dengan source code aplikasi.

---

## Example Request Definition

Contoh konseptual:

```yaml
id: users.list
name: List Users
method: GET
url: "{{base_url}}/users"

query:
  page: "1"
  limit: "20"

headers:
  Accept: application/json

auth:
  type: bearer
  token: "{{access_token}}"

tests:
  - expect: status == 200
  - expect: response.time < 500
  - expect: body.data exists
```

Format final boleh disesuaikan selama semantics tetap sama.

---

## Example Workflow

```yaml
id: create-user-flow

steps:

  - id: login
    request: auth.login
    extract:
      access_token: "$.token"

  - id: create-user
    request: users.create
    variables:
      access_token: "{{login.access_token}}"
    extract:
      user_id: "$.id"

  - id: get-user
    request: users.get
    variables:
      user_id: "{{create-user.user_id}}"
```

---

## Observability Model

Response execution menghasilkan:

```text
ExecutionResult
├── request
├── response
├── timing
├── assertions
├── schema_validation
├── extracted_variables
└── errors
```

Ini penting karena satu execution result dapat digunakan oleh:

- TUI
- CLI
- history
- reports
- workflow engine
- CI

---

## Event Architecture

Core dapat menggunakan domain events seperti:

```text
RequestStarted
RequestCompleted
RequestFailed
AssertionPassed
AssertionFailed
WorkflowStarted
WorkflowCompleted
```

Tujuan:

- TUI update
- logging
- progress
- future plugins

Jangan over-engineer dengan message broker.

Internal async channels sudah cukup.

---

## Plugin / Extension Architecture

Jangan implement plugin system kompleks pada MVP.

Namun core harus memiliki abstraction boundary yang memungkinkan future extension.

Potential extensions:

```text
HTTP transports
Auth providers
Importers
Exporters
Assertion functions
Report formats
```

---

## GraphQL / WebSocket / gRPC

Jangan menjadikan semuanya requirement MVP.

Roadmap:

### Phase 1

HTTP/HTTPS REST.

### Phase 2

GraphQL.

### Phase 3

WebSocket.

### Phase 4

gRPC.

Transport abstraction harus cukup baik agar penambahan protocol tidak merusak HTTP core.
