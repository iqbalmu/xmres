# Produk & Visi

> Asal: `api-tui-full-spec.md` §0–3, §84–86, §88.

## Executive Summary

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

## Product Vision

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

## Core Product Model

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

## Product Principles

### Core first

Semua business logic penting harus berada di core.

TUI tidak boleh menjadi tempat logic HTTP, parsing, testing, dan persistence bercampur.

### TUI is a frontend

TUI menggunakan core API yang sama dengan CLI dan automation.

### Everything reproducible

Request yang dibuat secara interactive harus dapat direplay melalui CLI.

Contoh:

```bash
api-tui request users.list
api-tui run workflow login-flow
api-tui test suite users
```

### Explicit over magic

Variable resolution, environment selection, authentication, dan workflow harus mudah dipahami.

### Secure by default

Secret tidak boleh masuk Git secara tidak sengaja.

### Fast feedback

Developer harus dapat membuat request dan mendapatkan response dengan interaksi minimum.

### Offline-friendly

Project configuration dan collection harus dapat digunakan tanpa server khusus.

---

## What This Product Is Not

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

## Long-Term Positioning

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

## Success Criteria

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

## Final Product Definition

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
