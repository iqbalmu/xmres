# Security & Safety

> Asal: `api-tui-full-spec.md` §30–32, §66, §68.

## Security

Security harus menjadi bagian produk, bukan tambahan.

### Secret masking

Jangan menampilkan:

```text
Authorization: Bearer eyJ...
```

secara penuh dalam history/log.

Gunakan:

```text
Authorization: Bearer ********
```

### Secret storage

Prioritas:

```text
OS Keyring
↓
environment variable
↓
explicit encrypted/local secret mechanism
```

Jangan menyimpan token plaintext ke Git project.

### .gitignore

Project harus otomatis menyarankan:

```text
.api-tui/secrets.*
.env
```

sesuai storage strategy yang digunakan.

---

## Dangerous Operation Guard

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

## Environment Safety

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

## Security Rule: No Accidental Production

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

## Telemetry

MVP:

**Tidak mengirim telemetry secara default.**

Jika telemetry kelak ditambahkan:

- opt-in
- documented
- anonymous
- no request body
- no credentials
- no URLs containing secrets
