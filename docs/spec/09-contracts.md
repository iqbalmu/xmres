# Contract, OpenAPI & API Diff

> Asal: `api-tui-full-spec.md` §26–29, §62–63.

## Contract Testing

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

## OpenAPI Explorer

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

## Import OpenAPI UX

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

## API Diff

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

## API Diff UX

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

## Schema Fuzzing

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
