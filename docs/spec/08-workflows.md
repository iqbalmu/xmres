# Workflow & Chaining

> Asal: `api-tui-full-spec.md` §22–25.

## Request Chaining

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

## Workflow Engine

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

## Conditional Workflow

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

## Retry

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
