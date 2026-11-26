# Performa & Keandalan Runtime

> Asal: `api-tui-full-spec.md` §40–44, §82–83.

## Performance Requirements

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

## Large Response Handling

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

## Timeout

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

## Cancellation

Saat request sedang berjalan:

```text
POST /orders

Sending...

[Esc] Cancel
```

Cancellation harus benar-benar membatalkan request ketika underlying transport mendukung.

---

## Error UX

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

## Performance Quality Bar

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

## Reliability Quality Bar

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
