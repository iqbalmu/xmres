# Testing Engine

> Asal: `api-tui-full-spec.md` §18–21, §45–48.

## API Testing Engine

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

## Assertion DSL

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

## Test Result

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

## Test Suites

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

## Testing Strategy

Project sendiri harus memiliki test suite yang serius.

### Unit tests

Untuk:

- variable resolver
- parser
- assertion engine
- workflow
- OpenAPI parser
- diff engine
- serialization

### Integration tests

Untuk:

- HTTP execution
- request chaining
- persistence
- CLI

### TUI tests

Gunakan snapshot/state-level testing jika sesuai.

Jangan menjadikan screenshot test sebagai satu-satunya TUI test.

### Fixture server

Buat local mock HTTP server untuk test.

Jangan bergantung pada API internet.

---

## Deterministic Tests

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

## HTTP Mock/Test Server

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

## Security Testing

Minimal:

- secret masking test
- secret persistence test
- malformed input test
- oversized response test
- invalid OpenAPI test
- malicious JSON/path handling
- path traversal protection
- unsafe file path handling
