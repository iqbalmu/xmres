# Response, History & Replay

> Asal: `api-tui-full-spec.md` §14–16, §64–65.

## Response Viewer

Response viewer memiliki mode:

```text
Pretty
Raw
Headers
Cookies
Timing
Test
```

JSON pretty printer harus mendukung:

- syntax highlighting
- collapsible object
- line navigation
- search
- copy path

Contoh JSON path:

```text
$.data[0].id
$.data[0].email
$.meta.total
```

---

## Request / Response Inspector

Tampilkan:

```text
Status:
200 OK

Latency:
183 ms

Size:
1.42 KB

Protocol:
HTTP/2

Content-Type:
application/json
```

Timing:

```text
DNS          4ms
Connect      8ms
TLS         21ms
TTFB        91ms
Download    59ms
----------------
Total      183ms
```

Jika informasi timing tidak tersedia dari underlying client, jangan mengarang nilai.

---

## History

History menyimpan execution metadata.

```text
History
├── 200 GET /users       183ms
├── 201 POST /users      240ms
├── 401 GET /profile      42ms
└── 500 POST /orders     911ms
```

Action:

```text
Replay
Save as Request
Duplicate
Compare
Convert to Test
Copy cURL
```

History harus memiliki retention/configuration agar tidak tumbuh tanpa batas.

Secret pada history harus direduksi/masked.

---

## Response Compare

Bandingkan dua execution:

```text
Request A
vs
Request B
```

Compare:

- status
- headers
- body
- timing
- size

Body diff harus structural untuk JSON, bukan sekadar text diff.

---

## Replay

Setiap history item:

```text
[Replay]
```

harus menghasilkan request baru dengan environment saat ini.

Jangan menganggap response lama sebagai response baru.
