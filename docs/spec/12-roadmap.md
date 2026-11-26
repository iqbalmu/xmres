# Roadmap & Milestone

> Asal: `api-tui-full-spec.md` §70–73, §78–80.

## MVP Scope

MVP harus fokus pada fondasi yang benar.

### Include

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

### Exclude dari MVP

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

## Phase 2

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

## Phase 3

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

## AI Integration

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

## First Working Milestone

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

## Second Working Milestone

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

## Third Working Milestone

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
