# Request, Auth & Variables

> Asal: `api-tui-full-spec.md` §11–13, §17, §33–34.

## Request Builder

Request builder harus mendukung:

### Methods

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

### URL

Variable interpolation:

```text
{{base_url}}/users/{{user_id}}
```

### Query

```text
?page=1
&limit=20
&search={{search}}
```

### Headers

```text
Content-Type: application/json
Authorization: Bearer {{token}}
X-Request-ID: {{request_id}}
```

### Body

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

## Authentication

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

## Variable Engine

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

## Collections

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

## cURL Integration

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

## Import / Export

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
