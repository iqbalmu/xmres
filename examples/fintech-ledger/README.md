# Multi-Tenant Payment & Webhook Ledger Sample (`fintech-ledger`)

A stateful FinTech mock API + `xmres` workspace demonstrating:
- **Auth Variety**: `X-API-Key` header auth + `Basic` auth for admin reset + `sandbox` environment with `env:` secrets
- **Idempotency**: `Idempotency-Key` creation and `X-Idempotent-Replayed: true` verification
- **Deeply Nested JSON**: Multi-level `account.owner.kyc.*` and `entries[0].metadata.gateway.*` for TUI JSON tree folding & JSONPath copy (`Y`)
- **Form URL Encoded**: `POST /webhooks/simulate` using `form_url_encoded`
- **Intentional Failures & Contract Drift (`negative-tests`)**:
  - `negative.unauthorized_expected_200` intentionally fails `xmres test` & JUnit output
  - `negative.contract_drift` hits `/accounts/acc_drift` returning `balance_cents` as a string instead of integer for `xmres validate`

## 1. Start the Mock Server

```bash
cd examples/fintech-ledger
python3 server.py
```

## 2. Run `xmres` Commands (in another terminal, from `examples/fintech-ledger`)

```bash
cd examples/fintech-ledger

# Run green collections individually
xmres test accounts --env local
xmres test transfers --env local

# Run chained transfer workflow
xmres run transfer-flow --env local

# Run intentional failure suite (exits non-zero, great for JUnit inspection)
xmres test negative-tests --env local --format junit

# Validate contract against specs/openapi.yaml (accounts passes, negative-tests flags drift)
xmres validate accounts --env local
xmres validate negative-tests --env local
```
