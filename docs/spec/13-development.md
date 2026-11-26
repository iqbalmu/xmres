# Aturan Development

> Asal: `api-tui-full-spec.md` §69, §74–77, §87.

## Documentation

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

## Architecture Rules for Coding Agent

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

## Coding Style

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

## Definition of Done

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

## Development Order

Coding agent harus mengimplementasikan dalam urutan:

### Step 1 — Workspace

- Cargo project
- modules
- error model
- config

### Step 2 — Domain

- Request
- Response
- Environment
- Collection
- Test

### Step 3 — HTTP

- reqwest transport
- timeout
- cancellation
- response metadata

### Step 4 — Storage

- project persistence
- collections
- environments

### Step 5 — Variable engine

- interpolation
- resolution
- validation

### Step 6 — TUI shell

- event loop
- navigation
- screens
- request editor

### Step 7 — Response viewer

- JSON pretty
- headers
- timing
- status

### Step 8 — History

- persistence
- replay
- masking

### Step 9 — Test engine

- assertions
- suite
- CLI execution

### Step 10 — OpenAPI

- import
- explorer
- request generation

### Step 11 — Workflow

- chaining
- extraction
- execution

### Step 12 — API Diff

- schema diff
- breaking change detection

### Step 13 — CI

- non-interactive mode
- exit codes
- JSON/JUnit report

---

## Instruksi Final untuk AI Coding Agent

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
