#!/usr/bin/env python3
"""Stateful Multi-Tenant Payment & Webhook Ledger mock API server for xmres."""

from __future__ import annotations

import argparse
import base64
import copy
import json
import re
import threading
import time
import uuid
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any
from urllib.parse import parse_qs, urlparse


VALID_API_KEYS = {
    "fk_local_tenant_alpha_998877": {"tenant_id": "ten_alpha", "tier": "enterprise"},
}
BASIC_USERS = {
    "ops_admin": "ops-secret-789",
}


def now_iso() -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())


class LedgerStore:
    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.reset()

    def reset(self) -> None:
        with self.lock:
            self.accounts: dict[str, dict[str, Any]] = {
                "acc_operating_01": {
                    "id": "acc_operating_01",
                    "tenant_id": "ten_alpha",
                    "currency": "USD",
                    "status": "active",
                    "balance_cents": 500000,
                    "owner": {
                        "legal_name": "Alpha Commerce PT",
                        "country": "ID",
                        "kyc": {"tier": "tier_3", "verified": True, "reviewed_at": "2026-01-15T00:00:00Z"},
                    },
                },
                "acc_reserve_02": {
                    "id": "acc_reserve_02",
                    "tenant_id": "ten_alpha",
                    "currency": "USD",
                    "status": "active",
                    "balance_cents": 125000,
                    "owner": {
                        "legal_name": "Alpha Reserve Escrow",
                        "country": "ID",
                        "kyc": {"tier": "tier_3", "verified": True, "reviewed_at": "2026-01-15T00:00:00Z"},
                    },
                },
            }
            self.entries: list[dict[str, Any]] = [
                {
                    "id": "led_seed_001",
                    "account_id": "acc_operating_01",
                    "direction": "credit",
                    "amount_cents": 500000,
                    "balance_after_cents": 500000,
                    "reference": "INITIAL_FUNDING",
                    "created_at": now_iso(),
                    "metadata": {
                        "channel": "wire",
                        "gateway": {"provider": "swift", "trace_id": "tr_seed_001"},
                    },
                }
            ]
            self.idempotency: dict[str, tuple[int, dict[str, Any]]] = {}
            self.webhooks: list[dict[str, Any]] = []


STORE = LedgerStore()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format: str, *args: Any) -> None:
        return

    def send_json(
        self,
        status: int,
        payload: Any,
        extra_headers: dict[str, str] | None = None,
    ) -> None:
        raw = json.dumps(payload, indent=2).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.send_header("X-Request-Id", f"fin_{uuid.uuid4().hex[:12]}")
        self.send_header("X-RateLimit-Remaining", "98")
        if extra_headers:
            for k, v in extra_headers.items():
                self.send_header(k, v)
        self.end_headers()
        self.wfile.write(raw)

    def read_body(self) -> bytes:
        length = int(self.headers.get("Content-Length", "0") or "0")
        return self.rfile.read(length) if length > 0 else b""

    def read_json(self) -> dict[str, Any]:
        raw = self.read_body()
        if not raw:
            return {}
        data = json.loads(raw.decode("utf-8"))
        if not isinstance(data, dict):
            raise ValueError("JSON body must be an object")
        return data

    def check_api_key(self) -> dict[str, Any] | None:
        key = self.headers.get("X-API-Key", "").strip()
        return VALID_API_KEYS.get(key)

    def check_basic_auth(self) -> bool:
        auth = self.headers.get("Authorization", "")
        if not auth.startswith("Basic "):
            return False
        try:
            decoded = base64.b64decode(auth[6:].strip()).decode("utf-8")
            user, pwd = decoded.split(":", 1)
            return BASIC_USERS.get(user) == pwd
        except Exception:
            return False

    def do_GET(self) -> None:
        parsed = urlparse(self.path)
        path = parsed.path

        if path == "/health":
            self.send_json(HTTPStatus.OK, {"status": "ok", "service": "fintech-ledger"})
            return

        if path == "/accounts/acc_drift":
            # Deliberate contract-drift endpoint: balance_cents is a string instead of integer!
            self.send_json(
                HTTPStatus.OK,
                {
                    "account": {
                        "id": "acc_drift",
                        "tenant_id": "ten_alpha",
                        "currency": "USD",
                        "status": "active",
                        "balance_cents": "99900",
                    }
                },
            )
            return

        tenant = self.check_api_key()
        if not tenant:
            self.send_json(HTTPStatus.UNAUTHORIZED, {"error": "invalid_api_key", "message": "Missing or invalid X-API-Key"})
            return

        if path == "/accounts":
            with STORE.lock:
                accounts = list(STORE.accounts.values())
            self.send_json(HTTPStatus.OK, {"accounts": accounts, "count": len(accounts)})
            return

        m_ledger = re.fullmatch(r"/accounts/([A-Za-z0-9_-]+)/ledger", path)
        if m_ledger:
            acc_id = m_ledger.group(1)
            with STORE.lock:
                acc = STORE.accounts.get(acc_id)
                if not acc:
                    self.send_json(HTTPStatus.NOT_FOUND, {"error": "account_not_found"})
                    return
                entries = [e for e in STORE.entries if e["account_id"] == acc_id]
            self.send_json(
                HTTPStatus.OK,
                {
                    "account": acc,
                    "summary": {
                        "entry_count": len(entries),
                        "balances": {
                            "available_cents": acc["balance_cents"],
                            "pending_cents": 0,
                            "currency": acc["currency"],
                        },
                    },
                    "entries": entries,
                },
            )
            return

        m_acc = re.fullmatch(r"/accounts/([A-Za-z0-9_-]+)", path)
        if m_acc:
            acc_id = m_acc.group(1)
            with STORE.lock:
                acc = STORE.accounts.get(acc_id)
            if not acc:
                self.send_json(HTTPStatus.NOT_FOUND, {"error": "account_not_found"})
                return
            self.send_json(HTTPStatus.OK, {"account": acc})
            return

        self.send_json(HTTPStatus.NOT_FOUND, {"error": "not_found", "path": path})

    def do_POST(self) -> None:
        parsed = urlparse(self.path)
        path = parsed.path

        if path == "/admin/reset":
            if not self.check_basic_auth():
                self.send_json(HTTPStatus.UNAUTHORIZED, {"error": "basic_auth_required"})
                return
            STORE.reset()
            self.send_json(HTTPStatus.OK, {"reset": True, "timestamp": now_iso()})
            return

        if path == "/webhooks/simulate":
            ct = self.headers.get("Content-Type", "")
            raw = self.read_body().decode("utf-8", errors="replace")
            if "application/x-www-form-urlencoded" in ct:
                parsed_form = {k: v[0] for k, v in parse_qs(raw).items()}
            else:
                parsed_form = {"raw": raw}
            event = {
                "webhook_id": f"wh_{uuid.uuid4().hex[:10]}",
                "received_at": now_iso(),
                "payload": parsed_form,
            }
            with STORE.lock:
                STORE.webhooks.append(event)
            self.send_json(HTTPStatus.ACCEPTED, event)
            return

        tenant = self.check_api_key()
        if not tenant:
            self.send_json(HTTPStatus.UNAUTHORIZED, {"error": "invalid_api_key"})
            return

        if path == "/transfers":
            idem_key = self.headers.get("Idempotency-Key", "").strip()
            if not idem_key:
                self.send_json(HTTPStatus.BAD_REQUEST, {"error": "missing_idempotency_key"})
                return

            with STORE.lock:
                if idem_key in STORE.idempotency:
                    prev_status, prev_payload = STORE.idempotency[idem_key]
                    self.send_json(
                        prev_status,
                        copy.deepcopy(prev_payload),
                        extra_headers={"X-Idempotent-Replayed": "true"},
                    )
                    return

            try:
                body = self.read_json()
            except Exception as exc:
                self.send_json(HTTPStatus.BAD_REQUEST, {"error": "bad_request", "message": str(exc)})
                return

            from_id = body.get("from_account_id")
            to_id = body.get("to_account_id")
            amount = int(body.get("amount_cents", 0))
            reference = body.get("reference", "TRANSFER")

            with STORE.lock:
                src = STORE.accounts.get(from_id)
                dst = STORE.accounts.get(to_id)
                if not src or not dst:
                    self.send_json(HTTPStatus.NOT_FOUND, {"error": "account_not_found"})
                    return
                if amount <= 0 or src["balance_cents"] < amount:
                    self.send_json(HTTPStatus.UNPROCESSABLE_ENTITY, {"error": "insufficient_funds"})
                    return

                src["balance_cents"] -= amount
                dst["balance_cents"] += amount

                transfer_id = f"trf_{uuid.uuid4().hex[:10]}"
                ts = now_iso()
                trace_id = f"tr_{uuid.uuid4().hex[:8]}"

                STORE.entries.append(
                    {
                        "id": f"led_{uuid.uuid4().hex[:10]}",
                        "account_id": src["id"],
                        "direction": "debit",
                        "amount_cents": amount,
                        "balance_after_cents": src["balance_cents"],
                        "reference": reference,
                        "created_at": ts,
                        "metadata": {"channel": "internal", "gateway": {"provider": "ledger", "trace_id": trace_id}},
                    }
                )
                STORE.entries.append(
                    {
                        "id": f"led_{uuid.uuid4().hex[:10]}",
                        "account_id": dst["id"],
                        "direction": "credit",
                        "amount_cents": amount,
                        "balance_after_cents": dst["balance_cents"],
                        "reference": reference,
                        "created_at": ts,
                        "metadata": {"channel": "internal", "gateway": {"provider": "ledger", "trace_id": trace_id}},
                    }
                )

                payload = {
                    "transfer": {
                        "id": transfer_id,
                        "from_account_id": src["id"],
                        "to_account_id": dst["id"],
                        "amount_cents": amount,
                        "currency": "USD",
                        "status": "settled",
                        "reference": reference,
                        "idempotency_key": idem_key,
                        "created_at": ts,
                    }
                }
                STORE.idempotency[idem_key] = (HTTPStatus.CREATED, payload)

            self.send_json(
                HTTPStatus.CREATED,
                payload,
                extra_headers={"X-Idempotent-Replayed": "false"},
            )
            return

        self.send_json(HTTPStatus.NOT_FOUND, {"error": "not_found", "path": path})


def main() -> None:
    parser = argparse.ArgumentParser(description="FinTech Ledger mock API server for xmres")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8782)
    args = parser.parse_args()

    server = ThreadingHTTPServer((args.host, args.port), Handler)
    print(f"fintech-ledger mock server listening on http://{args.host}:{args.port}")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("\nShutting down fintech-ledger mock server.")
        server.server_close()


if __name__ == "__main__":
    main()
