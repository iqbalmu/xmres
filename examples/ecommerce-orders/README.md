# E-Commerce & Order Fulfillment Sample (`ecommerce-orders`)

A full-featured local mock API + `xmres` workspace demonstrating:
- **Authentication**: JWT Bearer token + `Set-Cookie: sid=...` session cookie jar + token refresh
- **Dynamic Variables**: `{{$uuid}}`, `{{$isoTimestamp}}`, `{{$randomHex}}`
- **Multipart File Upload**: Uploading `assets/receipt-sample.txt` to `/products/{id}/attachment`
- **HTTP Redirects**: `GET /orders/latest` returns `302 Found` followed automatically
- **Retry Policy**: `POST /orders/{id}/pay` simulates 2x `503 Service Unavailable` before succeeding on attempt 3
- **Chained Workflows**: `checkout-flow` and `refund-flow` with `extract:` and `when:` conditions
- **OpenAPI Validate & Diff**: Linked `specs/openapi-v1.yaml` plus `specs/openapi-v2.yaml` with breaking & non-breaking changes

## 1. Start the Mock Server

```bash
cd examples/ecommerce-orders
python3 server.py
```

## 2. Run `xmres` Commands (in another terminal, from `examples/ecommerce-orders`)

```bash
cd examples/ecommerce-orders

# Launch interactive TUI
xmres

# Run all collection assertion tests (JSON or JUnit)
xmres test --env local
xmres test --env local --format junit

# Run chained multi-step workflows
xmres workflow list
xmres run checkout-flow --env local
xmres run refund-flow --env local

# Validate live responses against linked specs/openapi-v1.yaml
xmres validate --env local

# Compare v1 vs v2 OpenAPI specs (exits non-zero due to intentional breaking changes)
xmres diff specs/openapi-v1.yaml specs/openapi-v2.yaml --fail-on-breaking
```
