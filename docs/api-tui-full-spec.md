# API TUI — Full Product & Technical Specification

## 0. Executive Summary

API TUI adalah **developer-first API engineering toolkit berbasis terminal/TUI** untuk mengeksplorasi, membuat, menguji, menjalankan workflow, melakukan contract validation, debugging, dan automation terhadap HTTP API.

Produk ini **bukan sekadar Postman versi terminal**.

Prinsip utamanya:

> **Build the API tool around a reusable core engine; make the TUI the primary interactive interface, not the product's entire architecture.**

Target pengguna utama:

- Backend developer
- Frontend developer
- Full-stack developer
- QA / tester
- DevOps / platform engineer
- Developer yang bekerja dengan banyak API
- Developer yang membutuhkan API testing di terminal/SSH/remote environment
- CI/CD pipeline

Produk harus terasa:

- cepat
- keyboard-first
- predictable
- scriptable
- reproducible
- extensible
- aman untuk secret
- nyaman untuk proyek API kecil maupun besar

---

# 1. Product Vision

API TUI harus menjawab kebutuhan berikut:

### Explore

"API apa saja yang tersedia dan bagaimana cara memanggilnya?"

### Request

"Bagaimana cara membuat dan mengirim request dengan cepat?"

### Inspect

"Apa sebenarnya yang terjadi pada request/response?"

### Test

"Apakah API ini memenuhi ekspektasi?"

### Contract

"Apakah implementasi API sesuai schema/contract?"

### Workflow

"Bagaimana menghubungkan beberapa API call menjadi satu flow?"

### Debug

"Kenapa API ini lambat atau menghasilkan response yang salah?"

### Compare

"Apa yang berubah antara API lama dan API baru?"

### Automate

"Bagaimana menjalankan API test secara repeatable di CI?"

---

# 2. Core Product Model

Gunakan model mental:

```text
Project
│
├── Environments
│
├── Collections
│   ├── Requests
│   ├── Tests
│   └── Workflows
│
├── Contracts
│
├── Test Suites
│
└── Settings
```

Request:

```text
Request
│
├── Method
├── URL
├── Query
├── Headers
├── Auth
├── Cookies
├── Body
├── Variables
├── Pre-request
└── Tests
```

Execution:

```text
Request
   ↓
Variable Resolution
   ↓
Pre-request
   ↓
HTTP Client
   ↓
Response
   ↓
Assertions
   ↓
Schema Validation
   ↓
Test Result
   ↓
History / Report
```

---

# 3. Product Principles

## 3.1 Core first

Semua business logic penting harus berada di core.

TUI tidak boleh menjadi tempat logic HTTP, parsing, testing, dan persistence bercampur.

## 3.2 TUI is a frontend

TUI menggunakan core API yang sama dengan CLI dan automation.

## 3.3 Everything reproducible

Request yang dibuat secara interactive harus dapat direplay melalui CLI.

Contoh:

```bash
api-tui request users.list
api-tui run workflow login-flow
api-tui test suite users
```

## 3.4 Explicit over magic

Variable resolution, environment selection, authentication, dan workflow harus mudah dipahami.

## 3.5 Secure by default

Secret tidak boleh masuk Git secara tidak sengaja.

## 3.6 Fast feedback

Developer harus dapat membuat request dan mendapatkan response dengan interaksi minimum.

## 3.7 Offline-friendly

Project configuration dan collection harus dapat digunakan tanpa server khusus.

---

# 4. Technology Stack

Gunakan Rust sebagai bahasa utama.

## Runtime

- Rust stable
- Tokio

## TUI

- ratatui
- crossterm

## HTTP

- reqwest
- rustls

Prefer HTTP/2 support.
HTTP/3 dapat menjadi future capability dan **bukan requirement MVP**.

## Serialization

- serde
- serde_json
- serde_yaml

## CLI

- clap

## Error Handling

- thiserror untuk typed domain errors
- anyhow pada application boundary jika diperlukan

## Async / concurrency

- tokio
- futures bila diperlukan

## Storage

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

## Secrets

Abstraksikan secret storage:

```text
SecretStore
├── env
├── keyring
└── file fallback
```

Jangan membuat secret management bergantung pada satu OS.

---

# 5. High-Level Architecture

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

# 6. Repository Structure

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

# 7. Domain Model

## Project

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

## Environment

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

## Request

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

## Response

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

## Test

```text
Test
- id
- name
- expression
- expected
- severity
```

## Workflow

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

# 8. TUI UX

## Main Layout

```text
┌──────────────────────────────────────────────────────────────┐
│ API TUI │ project │ environment: staging │ ● Connected       │
├───────────────────────┬──────────────────────────────────────┤
│ Collections           │ Request                              │
│                       │                                      │
│ ▼ Auth                │ POST https://{{base_url}}/login      │
│   Login               │                                      │
│   Refresh             │ Headers  Query  Body  Auth  Tests    │
│                       │                                      │
│ ▼ Users               │ {                                    │
│   List                │   "email": "user@example.com",       │
│   Detail              │   "password": "..."                  │
│   Create              │ }                                    │
│                       │                                      │
├───────────────────────┴──────────────────────────────────────┤
│ Response                                                     │
│ 201 Created   184ms   1.4 KB                                 │
│                                                              │
│ {                                                            │
│   "token": "...",                                            │
│   "user": {...}                                               │
│ }                                                            │
├──────────────────────────────────────────────────────────────┤
│ Enter Send │ Ctrl+S Save │ Ctrl+P Command │ ? Help │ q Quit  │
└──────────────────────────────────────────────────────────────┘
```

TUI harus responsive terhadap terminal kecil.

---

# 9. Navigation Model

Gunakan keyboard-first navigation.

Minimal:

```text
j/k       move
h/l       panel navigation
Enter     select/open
Esc       back/cancel
Ctrl+S    save
Ctrl+R    send/replay
Ctrl+P    command palette
Ctrl+K    quick action
/         search
?         help
q         quit
```

Jangan mengandalkan mouse.

Mouse support boleh tersedia tetapi bukan requirement.

---

# 10. Command Palette

Command palette menjadi fitur penting.

Contoh:

```text
> send request
> create request
> save request
> switch environment
> run test
> run workflow
> import openapi
> export curl
> search request
> replay history
> compare response
> validate contract
```

Semua action penting harus dapat dipanggil melalui command palette.

---

# 11. Request Builder

Request builder harus mendukung:

## Methods

```text
GET
POST
PUT
PATCH
DELETE
HEAD
OPTIONS
TRACE
```

## URL

Variable interpolation:

```text
{{base_url}}/users/{{user_id}}
```

## Query

```text
?page=1
&limit=20
&search={{search}}
```

## Headers

```text
Content-Type: application/json
Authorization: Bearer {{token}}
X-Request-ID: {{request_id}}
```

## Body

MVP:

- JSON
- raw text
- form-urlencoded
- multipart form-data

Future:

- binary file
- GraphQL
- XML helpers

---

# 12. Authentication

Implement:

```text
None
Bearer Token
Basic Auth
API Key
OAuth 2.0
Custom Header
Custom Query Parameter
```

Auth harus dapat mengambil value dari variables/secrets.

Contoh:

```text
Authorization:
Bearer {{access_token}}
```

Secret jangan ditampilkan penuh pada UI.

---

# 13. Variable Engine

Sintaks utama:

```text
{{variable}}
```

Resolution precedence harus deterministic.

Rekomendasi:

```text
local runtime variable
    ↓
request variable
    ↓
workflow variable
    ↓
environment variable
    ↓
project variable
    ↓
system environment
```

Jangan pernah melakukan silent fallback yang membingungkan.

Jika variable tidak ditemukan:

```text
ERROR

Variable "base_url" is not defined.

Available environments:
- local
- staging
- production
```

---

# 14. Response Viewer

Response viewer memiliki mode:

```text
Pretty
Raw
Headers
Cookies
Timing
Test
```

JSON pretty printer harus mendukung:

- syntax highlighting
- collapsible object
- line navigation
- search
- copy path

Contoh JSON path:

```text
$.data[0].id
$.data[0].email
$.meta.total
```

---

# 15. Request / Response Inspector

Tampilkan:

```text
Status:
200 OK

Latency:
183 ms

Size:
1.42 KB

Protocol:
HTTP/2

Content-Type:
application/json
```

Timing:

```text
DNS          4ms
Connect      8ms
TLS         21ms
TTFB        91ms
Download    59ms
----------------
Total      183ms
```

Jika informasi timing tidak tersedia dari underlying client, jangan mengarang nilai.

---

# 16. History

History menyimpan execution metadata.

```text
History
├── 200 GET /users       183ms
├── 201 POST /users      240ms
├── 401 GET /profile      42ms
└── 500 POST /orders     911ms
```

Action:

```text
Replay
Save as Request
Duplicate
Compare
Convert to Test
Copy cURL
```

History harus memiliki retention/configuration agar tidak tumbuh tanpa batas.

Secret pada history harus direduksi/masked.

---

# 17. Collections

Collection adalah grouping logical request.

Contoh:

```text
Users
├── List Users
├── Get User
├── Create User
├── Update User
└── Delete User
```

Collection dapat:

- disimpan
- dijalankan sebagai suite
- diekspor
- diimport
- diberi environment
- diberi default auth
- diberi variables

---

# 18. API Testing Engine

Ini adalah salah satu core feature.

Assertion dasar:

```text
status == 200
status in [200, 201]
response.time < 500
body exists
body.email == "..."
body.id exists
body.data.length > 0
header.content-type contains "application/json"
```

Type assertion:

```text
body.id is integer
body.name is string
body.active is boolean
body.items is array
```

---

# 19. Assertion DSL

Buat DSL sederhana, readable, dan deterministic.

Contoh:

```text
expect status == 200
expect response.time < 500
expect body.data exists
expect body.data[0].id is integer
expect body.data[0].email is email
```

Jangan membuat DSL terlalu kompleks pada MVP.

Alternative internal representation:

```text
Assertion
├── Status
├── Header
├── BodyPath
├── Timing
├── Size
└── Schema
```

DSL hanyalah parser di atas model tersebut.

---

# 20. Test Result

```text
GET /users

✓ status == 200
✓ response.time < 500ms
✓ body.data exists
✓ body.data[0].id is integer
✗ body.data[0].email is email

5 assertions
4 passed
1 failed
```

Exit code harus berguna untuk CI.

```text
0 = success
non-zero = failure
```

---

# 21. Test Suites

Test suite:

```text
Users API
├── list-users
├── get-user
├── create-user
├── update-user
└── delete-user
```

Execution:

```bash
api-tui test suite users
```

Output terminal:

```text
Users API
────────────────────────────

✓ list-users       182ms
✓ get-user          93ms
✓ create-user      241ms
✗ update-user      190ms
✓ delete-user      120ms

4 passed
1 failed

Exit code: 1
```

---

# 22. Request Chaining

Response dari request sebelumnya dapat menjadi variable request berikutnya.

Contoh:

```text
POST /login
→ extract $.token
→ save as access_token

GET /me
Authorization: Bearer {{access_token}}

→ extract $.id
→ save as user_id

GET /users/{{user_id}}/orders
```

Extraction:

```text
extract:
  token: $.token
  user_id: $.user.id
```

---

# 23. Workflow Engine

Workflow adalah kumpulan request yang dapat dieksekusi berurutan.

Contoh:

```text
Login
  ↓
Create User
  ↓
Get User
  ↓
Update User
  ↓
Delete User
```

Support:

- sequential steps
- variables
- extraction
- assertions
- conditions
- stop on failure
- continue on failure
- timeout
- retry

Parallel execution dapat menjadi future feature.

---

# 24. Conditional Workflow

Contoh konsep:

```text
POST /login

if status == 200
    GET /me
else
    stop
```

Jangan membuat scripting engine penuh pada MVP.

Gunakan limited expressions terlebih dahulu.

---

# 25. Retry

Retry hanya boleh eksplisit/configurable.

Contoh:

```yaml
retry:
  attempts: 3
  backoff: exponential
  retry_on:
    - 429
    - 502
    - 503
    - 504
```

Jangan otomatis retry semua request.

Perhatikan idempotency.

POST tidak boleh otomatis di-retry tanpa konfigurasi eksplisit.

---

# 26. Contract Testing

Support OpenAPI sebagai prioritas.

Import:

```bash
api-tui import openapi ./openapi.yaml
```

Tool harus dapat:

- membaca paths
- methods
- parameters
- request schema
- response schema
- auth/security
- examples

Contract validation:

```text
Response contract

✓ status 200 exists
✓ Content-Type valid
✓ response schema valid
✗ missing required field: email
```

---

# 27. OpenAPI Explorer

Jika project memiliki OpenAPI:

```text
API
├── Auth
│   └── POST /login
├── Users
│   ├── GET /users
│   ├── POST /users
│   └── GET /users/{id}
└── Orders
```

Endpoint dapat dipilih dan request template otomatis dibuat dari schema.

---

# 28. API Diff

Fitur penting untuk versioning.

Input:

```bash
api-tui diff openapi-v1.yaml openapi-v2.yaml
```

Output:

```text
BREAKING CHANGES

✗ GET /users/{id}
  response field "email" removed

✗ POST /users
  field "name" changed from optional → required

NON-BREAKING

+ GET /users/{id}/orders
+ field "avatar" added
```

Klasifikasi:

```text
breaking
non-breaking
unknown
```

Jangan mengklaim perubahan sebagai breaking jika rule belum cukup yakin; gunakan `unknown` jika diperlukan.

---

# 29. Schema Fuzzing

Bukan MVP.

Future capability:

```text
generate invalid payload
generate boundary values
missing required field
wrong type
empty string
null
oversized value
```

Tujuan:

- robustness testing
- validation testing
- negative testing

Harus memiliki safety guard agar tidak digunakan secara sembrono terhadap production.

---

# 30. Security

Security harus menjadi bagian produk, bukan tambahan.

## Secret masking

Jangan menampilkan:

```text
Authorization: Bearer eyJ...
```

secara penuh dalam history/log.

Gunakan:

```text
Authorization: Bearer ********
```

## Secret storage

Prioritas:

```text
OS Keyring
↓
environment variable
↓
explicit encrypted/local secret mechanism
```

Jangan menyimpan token plaintext ke Git project.

## .gitignore

Project harus otomatis menyarankan:

```text
.api-tui/secrets.*
.env
```

sesuai storage strategy yang digunakan.

---

# 31. Dangerous Operation Guard

Tambahkan optional safety confirmation untuk:

```text
DELETE
production environment
bulk workflow
high-volume execution
destructive test
```

Contoh:

```text
WARNING

You are about to execute:

DELETE https://api.example.com/users/123

Environment: production

Continue? [y/N]
```

Guard harus configurable.

---

# 32. Environment Safety

Environment dapat diberi:

```yaml
name: production
safety:
  level: high
```

TUI menampilkan:

```text
● PRODUCTION
```

Dan destructive operation membutuhkan confirmation.

---

# 33. cURL Integration

Request harus dapat dikonversi:

```text
Request
↓
cURL
```

Contoh:

```bash
curl 'https://api.example.com/users' \
  -H 'Authorization: Bearer ***' \
  -H 'Content-Type: application/json'
```

Sebaliknya:

```bash
api-tui import curl 'curl ...'
```

Parser cURL tidak harus mendukung seluruh syntax shell pada MVP.

Support subset yang terdokumentasi dengan baik.

---

# 34. Import / Export

Prioritas:

```text
OpenAPI
cURL
API TUI project
JSON
YAML
```

Postman compatibility dapat menjadi future feature.

Jangan membuat kompatibilitas Postman menjadi architectural dependency.

---

# 35. CLI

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

# 36. CI/CD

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

# 37. Non-Interactive Mode

Jika stdin bukan TTY atau `--non-interactive` diberikan, jangan mencoba membuka TUI.

Contoh:

```bash
api-tui test --suite smoke --non-interactive
```

---

# 38. Logging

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

# 39. Configuration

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

# 40. Performance Requirements

Target:

- startup cepat
- idle memory rendah
- TUI tidak blocking saat HTTP request
- response besar tidak membuat UI hang
- JSON parsing dilakukan secara efisien
- request dapat dibatalkan
- workflow execution tidak memblokir event loop TUI

Request HTTP berjalan async.

UI thread/event loop tidak boleh menunggu blocking network call.

---

# 41. Large Response Handling

Response besar harus ditangani aman.

Jangan langsung memuat file/response berukuran sangat besar seluruhnya ke UI memory tanpa batas.

Gunakan:

- configurable response size limit
- lazy rendering
- truncation pada UI
- full response storage opsional

Contoh:

```text
Response: 48.2 MB

UI preview limited to 2 MB.

[Open full response]
```

---

# 42. Timeout

Default timeout harus reasonable dan configurable.

Per request:

```yaml
timeout: 30s
```

Global default:

```yaml
http:
  timeout: 30s
```

Connect timeout dan request timeout dapat dipisahkan jika transport layer mendukung.

---

# 43. Cancellation

Saat request sedang berjalan:

```text
POST /orders

Sending...

[Esc] Cancel
```

Cancellation harus benar-benar membatalkan request ketika underlying transport mendukung.

---

# 44. Error UX

Error harus actionable.

Buruk:

```text
request failed
```

Bagus:

```text
Connection failed

URL:
https://api.example.com/users

Reason:
Connection refused

Possible causes:
- server is not running
- wrong port
- network unavailable

[Retry] [Edit Request] [View Details]
```

---

# 45. Testing Strategy

Project sendiri harus memiliki test suite yang serius.

## Unit tests

Untuk:

- variable resolver
- parser
- assertion engine
- workflow
- OpenAPI parser
- diff engine
- serialization

## Integration tests

Untuk:

- HTTP execution
- request chaining
- persistence
- CLI

## TUI tests

Gunakan snapshot/state-level testing jika sesuai.

Jangan menjadikan screenshot test sebagai satu-satunya TUI test.

## Fixture server

Buat local mock HTTP server untuk test.

Jangan bergantung pada API internet.

---

# 46. Deterministic Tests

Semua test harus dapat dijalankan:

```bash
cargo test --workspace
```

Tanpa:

- internet
- external API
- credentials
- user interaction

---

# 47. HTTP Mock/Test Server

Sediakan test fixture server internal untuk:

```text
200
201
400
401
404
429
500
slow response
redirect
large response
malformed JSON
```

Ini penting untuk menguji error handling.

---

# 48. Security Testing

Minimal:

- secret masking test
- secret persistence test
- malformed input test
- oversized response test
- invalid OpenAPI test
- malicious JSON/path handling
- path traversal protection
- unsafe file path handling

---

# 49. Persistence Format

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

# 50. Example Project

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

# 51. Example Request Definition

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

# 52. Example Workflow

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

# 53. Observability Model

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

# 54. Event Architecture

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

# 55. Plugin / Extension Architecture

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

# 56. GraphQL / WebSocket / gRPC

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

---

# 57. Offline / SSH Usage

Salah satu value utama TUI:

```text
SSH server
↓
api-tui
↓
internal API
```

Tidak membutuhkan browser.

Harus nyaman digunakan pada:

- SSH
- tmux
- minimal Linux server
- CI runner
- container

---

# 58. Accessibility / Terminal Compatibility

Support terminal umum.

Perhatikan:

- terminal width
- terminal height
- Unicode capability
- color support
- no-color mode

Fallback:

```bash
api-tui --no-color
```

Jika terminal terlalu kecil, gunakan layout adaptif.

---

# 59. Color Semantics

Jangan bergantung pada warna saja.

Status:

```text
✓ PASS
✗ FAIL
⚠ WARN
● INFO
```

Color menjadi enhancement, bukan satu-satunya informasi.

---

# 60. Search

Global search:

```text
/
```

Cari:

- request
- collection
- workflow
- environment
- history
- endpoint

Search harus cepat.

---

# 61. Command UX

Semua fitur harus discoverable.

Tekanan:

```text
Ctrl+P
```

menampilkan commands dan shortcut.

Help:

```text
?
```

menampilkan contextual help.

---

# 62. Import OpenAPI UX

Flow:

```text
Import OpenAPI
      ↓
Select file / URL
      ↓
Parse
      ↓
Review endpoints
      ↓
Select endpoints
      ↓
Generate collection
      ↓
Save project
```

Jika schema invalid, tampilkan error dengan path:

```text
components.schemas.User.required

Expected array
Found string
```

---

# 63. API Diff UX

TUI:

```text
API Diff

BREAKING CHANGES
✗ /users/{id}
  removed response field: email

WARNINGS
⚠ /users
  response schema changed

ADDITIONS
+ /users/{id}/orders
```

User dapat membuka detail setiap change.

---

# 64. Response Compare

Bandingkan dua execution:

```text
Request A
vs
Request B
```

Compare:

- status
- headers
- body
- timing
- size

Body diff harus structural untuk JSON, bukan sekadar text diff.

---

# 65. Replay

Setiap history item:

```text
[Replay]
```

harus menghasilkan request baru dengan environment saat ini.

Jangan menganggap response lama sebagai response baru.

---

# 66. Security Rule: No Accidental Production

Jika environment production:

```text
PRODUCTION
```

harus sangat jelas.

Optional:

```yaml
safety:
  require_confirmation_for:
    - DELETE
    - PATCH
    - POST
```

---

# 67. CLI Security

CI secrets harus dapat berasal dari:

```text
environment variables
CI secret manager
stdin
```

Jangan require interactive secret input dalam CI.

---

# 68. Telemetry

MVP:

**Tidak mengirim telemetry secara default.**

Jika telemetry kelak ditambahkan:

- opt-in
- documented
- anonymous
- no request body
- no credentials
- no URLs containing secrets

---

# 69. Documentation

Dokumentasi wajib:

```text
README
Installation
Quick Start
Project Structure
Request Builder
Environments
Testing
Workflows
OpenAPI
API Diff
CI/CD
Security
Configuration
CLI Reference
Troubleshooting
Architecture
Contributing
```

README harus dapat membuat developer menjalankan request pertama dalam beberapa menit.

---

# 70. MVP Scope

MVP harus fokus pada fondasi yang benar.

## Include

- Rust
- TUI
- HTTP/HTTPS
- GET/POST/PUT/PATCH/DELETE/HEAD/OPTIONS
- URL
- query
- headers
- JSON body
- auth dasar
- environment
- variables
- response viewer
- history
- collections
- save/load project
- basic assertions
- test suite
- CLI
- cURL export
- OpenAPI import
- cancellation
- timeout
- secret masking

## Exclude dari MVP

- GraphQL
- gRPC
- WebSocket
- plugin marketplace
- cloud sync
- team collaboration server
- advanced fuzzing
- full Postman importer
- browser automation
- AI assistant

---

# 71. Phase 2

Setelah MVP stabil:

- workflow engine
- request chaining
- response extraction
- OpenAPI contract validation
- API diff
- JSON response structural diff
- JUnit output
- richer timing
- multipart/file upload
- OAuth 2.0 improvements

---

# 72. Phase 3

Advanced:

- fuzz testing
- load/smoke execution
- mock server
- generated tests
- GraphQL
- WebSocket
- plugin API
- advanced reports

---

# 73. AI Integration

AI **bukan dependency core**.

Jika kelak ditambahkan, AI harus berada di layer terpisah.

Potential capabilities:

```text
Explain API error
Generate assertion
Generate test cases
Generate request from description
Analyze response
Suggest contract changes
Generate workflow
```

Tetapi:

```text
Core API engine
        ↓
deterministic
        ↓
AI optional
```

AI tidak boleh menentukan hasil test secara authoritative.

Contoh:

```text
AI suggests:
expect body.data exists

Developer confirms.

Actual assertion engine:
deterministic.
```

---

# 74. Architecture Rules for Coding Agent

Coding agent **WAJIB** mengikuti:

1. Jangan mencampur UI logic dengan domain logic.
2. Jangan hardcode environment.
3. Jangan hardcode API URL.
4. Jangan menyimpan secret plaintext tanpa explicit opt-in.
5. Jangan menggunakan global mutable state tanpa alasan kuat.
6. Jangan melakukan blocking network operation di TUI event loop.
7. Jangan membuat feature besar tanpa abstraction boundary.
8. Jangan over-engineer plugin system.
9. Jangan menambahkan dependency jika standard library/core crate sudah cukup.
10. Semua public domain API harus memiliki error semantics yang jelas.
11. Semua asynchronous operation harus cancellable jika memungkinkan.
12. Semua fitur harus dapat diuji tanpa internet.
13. Jangan mengorbankan CLI/automation hanya demi UX TUI.
14. Jangan mengubah persistence format tanpa migration/versioning strategy.
15. Jangan menambahkan AI ke core.

---

# 75. Coding Style

Rust:

- idiomatic Rust
- clippy clean
- rustfmt
- explicit error types
- avoid unnecessary clones
- avoid unnecessary allocations
- prefer ownership yang sederhana daripada lifetime complexity yang tidak perlu
- dokumentasikan public APIs

Commands:

```bash
cargo fmt --all
cargo clippy --workspace --all-targets --all-features
cargo test --workspace
```

CI harus menjalankan semuanya.

---

# 76. Definition of Done

Feature dianggap selesai jika:

- architecture boundary benar
- unit tests tersedia
- integration test jika relevan
- error handling selesai
- TUI state tidak corrupt
- keyboard navigation tersedia
- no panic pada expected user input
- documentation diperbarui
- cargo fmt clean
- clippy clean
- cargo test pass
- tidak ada secret leak
- tidak ada blocking network call di UI loop

---

# 77. Development Order

Coding agent harus mengimplementasikan dalam urutan:

## Step 1 — Workspace

- Cargo project
- modules
- error model
- config

## Step 2 — Domain

- Request
- Response
- Environment
- Collection
- Test

## Step 3 — HTTP

- reqwest transport
- timeout
- cancellation
- response metadata

## Step 4 — Storage

- project persistence
- collections
- environments

## Step 5 — Variable engine

- interpolation
- resolution
- validation

## Step 6 — TUI shell

- event loop
- navigation
- screens
- request editor

## Step 7 — Response viewer

- JSON pretty
- headers
- timing
- status

## Step 8 — History

- persistence
- replay
- masking

## Step 9 — Test engine

- assertions
- suite
- CLI execution

## Step 10 — OpenAPI

- import
- explorer
- request generation

## Step 11 — Workflow

- chaining
- extraction
- execution

## Step 12 — API Diff

- schema diff
- breaking change detection

## Step 13 — CI

- non-interactive mode
- exit codes
- JSON/JUnit report

---

# 78. First Working Milestone

Target pertama bukan "TUI cantik".

Target:

```bash
api-tui
```

lalu developer dapat:

1. membuat request
2. memasukkan URL
3. menambahkan headers
4. memasukkan JSON body
5. memilih environment
6. mengirim request
7. melihat status
8. melihat latency
9. melihat response JSON
10. menyimpan request
11. replay request

Jika 11 hal ini stabil, fondasi produk sudah benar.

---

# 79. Second Working Milestone

Tambahkan:

```text
Assertions
↓
Test Suite
↓
CLI execution
↓
CI
```

Contoh:

```bash
api-tui test users
```

harus benar-benar usable tanpa TUI.

---

# 80. Third Working Milestone

Tambahkan:

```text
OpenAPI
↓
Explorer
↓
Generated requests
↓
Contract validation
↓
API diff
```

Ini mulai menjadi API engineering tool yang serius.

---

# 81. UX Quality Bar

Jangan mengejar banyak fitur jika UX buruk.

Setiap action harus memiliki:

```text
Current context
↓
Available action
↓
Feedback
↓
Recovery
```

Contoh request failure:

```text
FAILED

POST /users
401 Unauthorized

[Edit Auth]
[Retry]
[Inspect Response]
[Back]
```

Jangan membuat user menebak langkah berikutnya.

---

# 82. Performance Quality Bar

Target subjektif:

- startup terasa instant
- keyboard interaction tidak lag
- request berjalan asynchronous
- large response tidak membekukan TUI
- switching collection cepat
- search cepat
- history tidak memperlambat startup secara signifikan

Benchmark formal dapat ditambahkan setelah MVP.

---

# 83. Reliability Quality Bar

Tool harus:

- tidak panic karena response API normal
- tidak crash karena malformed JSON
- tidak kehilangan project karena invalid request
- tidak overwrite file tanpa strategy yang jelas
- menangani network timeout
- menangani disconnect
- menangani redirect
- menangani HTTP error
- menangani invalid configuration

---

# 84. What This Product Is Not

Jangan mengubah produk menjadi:

- full IDE
- browser
- general HTTP proxy
- full load testing platform
- API gateway
- cloud collaboration SaaS
- generic terminal framework

Fokus:

> **Developer tool untuk API exploration, testing, debugging, contract validation, workflow, dan automation.**

---

# 85. Long-Term Positioning

Arsitektur jangka panjang:

```text
                       API TUI
                          │
                  ┌───────┴───────┐
                  │   API Core    │
                  └───────┬───────┘
                          │
        ┌─────────────────┼─────────────────┐
        │                 │                 │
       TUI               CLI             Library
        │                 │                 │
 Interactive          Automation        Integrations
        │                 │                 │
        └─────────────────┼─────────────────┘
                          │
                    API Ecosystem
```

Core dapat berkembang menjadi reusable API engine tanpa harus mengubah produk menjadi server/cloud platform.

---

# 86. Success Criteria

Produk dianggap berhasil jika developer dapat:

### Dalam beberapa detik

Membuat dan mengirim request.

### Dalam beberapa menit

Membuat collection + environment + test.

### Dalam satu sesi

Mengeksplorasi API melalui OpenAPI.

### Dalam CI

Menjalankan API regression tests tanpa TUI.

### Saat debugging

Memahami status, response, headers, latency, dan error tanpa berpindah tool.

### Saat API berubah

Mengetahui breaking changes sebelum deployment.

---

# 87. Instruksi Final untuk AI Coding Agent

Kamu bertindak sebagai **senior Rust architect + product engineer**.

Jangan langsung mengimplementasikan seluruh roadmap sekaligus.

Ikuti prinsip:

```text
Understand
→ Design
→ Implement
→ Test
→ Review
→ Refactor
```

Sebelum coding:

1. inspeksi repository
2. buat architecture plan
3. identifikasi dependency
4. identifikasi risiko
5. implementasikan fondasi
6. jalankan tests
7. lanjut ke milestone berikutnya

Jangan mengarang requirement yang tidak ada di dokumen ini.

Jika terdapat ambiguity:

- pilih solusi paling sederhana
- tetap extensible
- jangan over-engineer
- dokumentasikan keputusan

Prioritas:

```text
Correctness
>
Architecture
>
Reliability
>
UX
>
Performance
>
Feature count
```

Jangan mengejar jumlah fitur.

Produk harus terasa seperti tool yang benar-benar ingin digunakan developer setiap hari.

---

# 88. Final Product Definition

API TUI adalah:

> **A fast, keyboard-first API engineering toolkit for exploring, testing, debugging, validating, and automating HTTP APIs from the terminal.**

Core value:

```text
Explore
Test
Debug
Validate
Workflow
Automate
```

TUI adalah interface utama.

CLI adalah automation interface.

Core engine adalah fondasi produk.

Semua fitur baru harus memperkuat salah satu dari enam value tersebut.
