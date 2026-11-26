# TUI / UX

> Asal: `api-tui-full-spec.md` §8–10, §57–61, §81.

## TUI UX

### Main Layout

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

## Navigation Model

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

## Command Palette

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

## Offline / SSH Usage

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

## Accessibility / Terminal Compatibility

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

## Color Semantics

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

## Search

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

## Command UX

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

## UX Quality Bar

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
