#!/usr/bin/env python3
"""Stateful E-Commerce & Order Fulfillment mock API server for xmres."""

from __future__ import annotations

import argparse
import copy
import json
import re
import threading
import time
import uuid
from http import HTTPStatus
from http.cookies import SimpleCookie
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any
from urllib.parse import parse_qs, urlparse


USERS = {
    "customer@xmres.dev": {
        "id": "usr_cust_01",
        "email": "customer@xmres.dev",
        "password": "demo-password-123",
        "role": "customer",
        "name": "Ada Customer",
    },
    "admin@xmres.dev": {
        "id": "usr_admin_01",
        "email": "admin@xmres.dev",
        "password": "admin-password-456",
        "role": "admin",
        "name": "Grace Admin",
    },
}

INITIAL_PRODUCTS = [
    {
        "id": "prod_kb_01",
        "sku": "KB-MECH-75",
        "name": "Mechanical Keyboard 75%",
        "category": "peripherals",
        "price_cents": 12900,
        "stock": 25,
    },
    {
        "id": "prod_ms_02",
        "sku": "MS-ERGO-PRO",
        "name": "Ergonomic Wireless Mouse",
        "category": "peripherals",
        "price_cents": 7900,
        "stock": 40,
    },
    {
        "id": "prod_mon_03",
        "sku": "MON-4K-27",
        "name": "27-inch 4K IPS Monitor",
        "category": "displays",
        "price_cents": 38900,
        "stock": 12,
    },
    {
        "id": "prod_cbl_04",
        "sku": "CBL-USBC-2M",
        "name": "USB-C Braided Cable 2m",
        "category": "accessories",
        "price_cents": 1900,
        "stock": 100,
    },
    {
        "id": "prod_hub_05",
        "sku": "HUB-TB4-8P",
        "name": "Thunderbolt 4 8-Port Dock",
        "category": "accessories",
        "price_cents": 18900,
        "stock": 18,
    },
]


def now_iso() -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())


class Store:
    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.reset()

    def reset(self) -> None:
        with self.lock:
            self.products: dict[str, dict[str, Any]] = {
                p["id"]: copy.deepcopy(p) for p in INITIAL_PRODUCTS
            }
            self.orders: dict[str, dict[str, Any]] = {
                "ord_seed_01": {
                    "id": "ord_seed_01",
                    "user_id": "usr_cust_01",
                    "status": "pending",
                    "items": [
                        {
                            "product_id": "prod_kb_01",
                            "sku": "KB-MECH-75",
                            "name": "Mechanical Keyboard 75%",
                            "quantity": 1,
                            "unit_price_cents": 12900,
                            "line_total_cents": 12900,
                        }
                    ],
                    "total_cents": 12900,
                    "shipping_address": "123 Demo St, Jakarta",
                    "note": "Seeded order for standalone collection tests",
                    "created_at": now_iso(),
                    "paid_at": None,
                    "refunded_at": None,
                }
            }
            self.order_sequence: list[str] = ["ord_seed_01"]
            self.tokens: dict[str, dict[str, Any]] = {
                "tok_demo_customer": {k: v for k, v in USERS["customer@xmres.dev"].items() if k != "password"},
                "tok_demo_admin": {k: v for k, v in USERS["admin@xmres.dev"].items() if k != "password"},
            }
            self.refresh_tokens: dict[str, dict[str, Any]] = {
                "rtok_demo_customer": {k: v for k, v in USERS["customer@xmres.dev"].items() if k != "password"},
            }
            self.sessions: dict[str, dict[str, Any]] = {}
            self.flaky_attempts: dict[str, int] = {}
            self.attachments: list[dict[str, Any]] = []


STORE = Store()


def parse_multipart(content_type: str, body: bytes) -> tuple[dict[str, str], list[dict[str, Any]]]:
    match = re.search(r'boundary=(?:"([^"]+)"|([^\s;]+))', content_type)
    if not match:
        raise ValueError("missing multipart boundary")
    boundary = (match.group(1) or match.group(2)).encode("utf-8")
    delimiter = b"--" + boundary
    fields: dict[str, str] = {}
    files: list[dict[str, Any]] = []

    for part in body.split(delimiter)[1:]:
        if part.startswith(b"--"):
            break
        part = part.lstrip(b"\r\n")
        if b"\r\n\r\n" not in part:
            continue
        raw_headers, raw_payload = part.split(b"\r\n\r\n", 1)
        payload = raw_payload.rstrip(b"\r\n")
        headers_text = raw_headers.decode("utf-8", errors="replace")

        name_match = re.search(r'name="([^"]+)"', headers_text)
        if not name_match:
            continue
        field_name = name_match.group(1)
        filename_match = re.search(r'filename="([^"]*)"', headers_text)
        ct_match = re.search(r"Content-Type:\s*([^\r\n]+)", headers_text, re.IGNORECASE)
        part_ct = ct_match.group(1).strip() if ct_match else "application/octet-stream"

        if filename_match:
            files.append(
                {
                    "field": field_name,
                    "filename": filename_match.group(1),
                    "content_type": part_ct,
                    "size_bytes": len(payload),
                }
            )
        else:
            fields[field_name] = payload.decode("utf-8", errors="replace")
    return fields, files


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
        self.send_header("X-Request-Id", f"req_{uuid.uuid4().hex[:12]}")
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

    def current_user(self) -> dict[str, Any] | None:
        auth = self.headers.get("Authorization", "")
        if auth.startswith("Bearer "):
            token = auth[len("Bearer ") :].strip()
            with STORE.lock:
                user = STORE.tokens.get(token)
                if user:
                    return user

        cookie_header = self.headers.get("Cookie", "")
        if cookie_header:
            cookie = SimpleCookie()
            cookie.load(cookie_header)
            if "sid" in cookie:
                sid = cookie["sid"].value
                with STORE.lock:
                    user = STORE.sessions.get(sid)
                    if user:
                        return user
        return None

    def do_GET(self) -> None:
        parsed = urlparse(self.path)
        path = parsed.path
        qs = parse_qs(parsed.query)

        if path == "/health":
            self.send_json(
                HTTPStatus.OK,
                {
                    "status": "ok",
                    "service": "ecommerce-orders",
                    "version": "1.0.0",
                    "timestamp": now_iso(),
                },
            )
            return

        if path == "/auth/me":
            user = self.current_user()
            if not user:
                self.send_json(HTTPStatus.UNAUTHORIZED, {"error": "unauthorized", "message": "Valid bearer token or session cookie required"})
                return
            self.send_json(HTTPStatus.OK, {"user": user})
            return

        if path == "/products":
            category = qs.get("category", [None])[0]
            query_text = (qs.get("q", [""])[0] or "").strip().lower()
            sort_mode = qs.get("sort", ["name"])[0]
            page = max(1, int(qs.get("page", ["1"])[0]))
            limit = max(1, min(50, int(qs.get("limit", ["10"])[0])))

            with STORE.lock:
                items = list(STORE.products.values())

            if category:
                items = [p for p in items if p["category"] == category]
            if query_text:
                items = [
                    p
                    for p in items
                    if query_text in p["name"].lower() or query_text in p["sku"].lower()
                ]
            if sort_mode == "price_asc":
                items.sort(key=lambda p: p["price_cents"])
            elif sort_mode == "price_desc":
                items.sort(key=lambda p: p["price_cents"], reverse=True)
            else:
                items.sort(key=lambda p: p["name"])

            total = len(items)
            start = (page - 1) * limit
            paged = items[start : start + limit]
            self.send_json(
                HTTPStatus.OK,
                {
                    "items": paged,
                    "pagination": {"page": page, "limit": limit, "total": total},
                },
                extra_headers={"X-Total-Count": str(total)},
            )
            return

        if path == "/orders/latest":
            user = self.current_user()
            if not user:
                self.send_json(HTTPStatus.UNAUTHORIZED, {"error": "unauthorized"})
                return
            with STORE.lock:
                if not STORE.order_sequence:
                    self.send_json(HTTPStatus.NOT_FOUND, {"error": "not_found", "message": "No orders created yet"})
                    return
                latest_id = STORE.order_sequence[-1]
            self.send_response(HTTPStatus.FOUND)
            self.send_header("Location", f"/orders/{latest_id}")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return

        m_order = re.fullmatch(r"/orders/([A-Za-z0-9_-]+)", path)
        if m_order:
            user = self.current_user()
            if not user:
                self.send_json(HTTPStatus.UNAUTHORIZED, {"error": "unauthorized"})
                return
            order_id = m_order.group(1)
            with STORE.lock:
                order = STORE.orders.get(order_id)
            if not order:
                self.send_json(HTTPStatus.NOT_FOUND, {"error": "not_found", "message": f"Order {order_id} not found"})
                return
            self.send_json(HTTPStatus.OK, {"order": order})
            return

        self.send_json(HTTPStatus.NOT_FOUND, {"error": "not_found", "path": path})

    def do_POST(self) -> None:
        parsed = urlparse(self.path)
        path = parsed.path

        if path == "/admin/reset":
            STORE.reset()
            self.send_json(HTTPStatus.OK, {"reset": True, "timestamp": now_iso()})
            return

        if path == "/auth/login":
            try:
                body = self.read_json()
            except Exception as exc:
                self.send_json(HTTPStatus.BAD_REQUEST, {"error": "bad_request", "message": str(exc)})
                return
            email = body.get("email", "")
            password = body.get("password", "")
            user_record = USERS.get(email)
            if not user_record or user_record["password"] != password:
                self.send_json(HTTPStatus.UNAUTHORIZED, {"error": "invalid_credentials", "message": "Invalid email or password"})
                return

            public_user = {k: v for k, v in user_record.items() if k != "password"}
            access_token = f"tok_{uuid.uuid4().hex}"
            refresh_token = f"rtok_{uuid.uuid4().hex}"
            sid = f"sess_{uuid.uuid4().hex[:16]}"
            with STORE.lock:
                STORE.tokens[access_token] = public_user
                STORE.refresh_tokens[refresh_token] = public_user
                STORE.sessions[sid] = public_user

            self.send_json(
                HTTPStatus.OK,
                {
                    "access_token": access_token,
                    "refresh_token": refresh_token,
                    "token_type": "Bearer",
                    "expires_in": 3600,
                    "user": public_user,
                },
                extra_headers={"Set-Cookie": f"sid={sid}; Path=/; HttpOnly; SameSite=Lax"},
            )
            return

        if path == "/auth/refresh":
            try:
                body = self.read_json()
            except Exception as exc:
                self.send_json(HTTPStatus.BAD_REQUEST, {"error": "bad_request", "message": str(exc)})
                return
            rtok = body.get("refresh_token", "")
            with STORE.lock:
                user = STORE.refresh_tokens.get(rtok)
                if not user:
                    self.send_json(HTTPStatus.UNAUTHORIZED, {"error": "invalid_refresh_token"})
                    return
                new_token = f"tok_{uuid.uuid4().hex}"
                STORE.tokens[new_token] = user
            self.send_json(
                HTTPStatus.OK,
                {
                    "access_token": new_token,
                    "token_type": "Bearer",
                    "expires_in": 3600,
                },
            )
            return

        m_attach = re.fullmatch(r"/products/([A-Za-z0-9_-]+)/attachment", path)
        if m_attach:
            prod_id = m_attach.group(1)
            with STORE.lock:
                if prod_id not in STORE.products:
                    self.send_json(HTTPStatus.NOT_FOUND, {"error": "product_not_found"})
                    return
            ct = self.headers.get("Content-Type", "")
            if "multipart/form-data" not in ct:
                self.send_json(HTTPStatus.BAD_REQUEST, {"error": "expected_multipart"})
                return
            try:
                fields, files = parse_multipart(ct, self.read_body())
            except Exception as exc:
                self.send_json(HTTPStatus.BAD_REQUEST, {"error": "invalid_multipart", "message": str(exc)})
                return
            if not files:
                self.send_json(HTTPStatus.BAD_REQUEST, {"error": "missing_file"})
                return
            uploaded = files[0]
            record = {
                "attachment_id": f"att_{uuid.uuid4().hex[:10]}",
                "product_id": prod_id,
                "filename": uploaded["filename"],
                "content_type": uploaded["content_type"],
                "size_bytes": uploaded["size_bytes"],
                "note": fields.get("note", ""),
                "uploaded_at": now_iso(),
            }
            with STORE.lock:
                STORE.attachments.append(record)
            self.send_json(HTTPStatus.CREATED, record)
            return

        if path == "/orders":
            user = self.current_user()
            if not user:
                self.send_json(HTTPStatus.UNAUTHORIZED, {"error": "unauthorized"})
                return
            try:
                body = self.read_json()
            except Exception as exc:
                self.send_json(HTTPStatus.BAD_REQUEST, {"error": "bad_request", "message": str(exc)})
                return

            req_items = body.get("items", [])
            if not isinstance(req_items, list) or not req_items:
                self.send_json(HTTPStatus.BAD_REQUEST, {"error": "invalid_items", "message": "items must be a non-empty array"})
                return

            with STORE.lock:
                total_cents = 0
                order_items = []
                for entry in req_items:
                    pid = entry.get("product_id")
                    qty = int(entry.get("quantity", 1))
                    prod = STORE.products.get(pid)
                    if not prod:
                        self.send_json(HTTPStatus.NOT_FOUND, {"error": "product_not_found", "product_id": pid})
                        return
                    if qty <= 0 or prod["stock"] < qty:
                        self.send_json(HTTPStatus.CONFLICT, {"error": "insufficient_stock", "product_id": pid})
                        return
                    line_total = prod["price_cents"] * qty
                    total_cents += line_total
                    order_items.append(
                        {
                            "product_id": pid,
                            "sku": prod["sku"],
                            "name": prod["name"],
                            "quantity": qty,
                            "unit_price_cents": prod["price_cents"],
                            "line_total_cents": line_total,
                        }
                    )

                for entry in req_items:
                    STORE.products[entry["product_id"]]["stock"] -= int(entry.get("quantity", 1))

                order_id = f"ord_{uuid.uuid4().hex[:10]}"
                order = {
                    "id": order_id,
                    "user_id": user["id"],
                    "status": "pending",
                    "items": order_items,
                    "total_cents": total_cents,
                    "shipping_address": body.get("shipping_address", "Default Address"),
                    "note": body.get("note", ""),
                    "created_at": now_iso(),
                    "paid_at": None,
                    "refunded_at": None,
                }
                STORE.orders[order_id] = order
                STORE.order_sequence.append(order_id)

            self.send_json(
                HTTPStatus.CREATED,
                {"order": order},
                extra_headers={"Location": f"/orders/{order_id}"},
            )
            return

        m_pay = re.fullmatch(r"/orders/([A-Za-z0-9_-]+)/pay", path)
        if m_pay:
            user = self.current_user()
            if not user:
                self.send_json(HTTPStatus.UNAUTHORIZED, {"error": "unauthorized"})
                return
            order_id = m_pay.group(1)
            simulate_flaky = self.headers.get("X-Simulate-Flaky", "false").lower() == "true"

            with STORE.lock:
                order = STORE.orders.get(order_id)
                if not order:
                    self.send_json(HTTPStatus.NOT_FOUND, {"error": "not_found"})
                    return
                if simulate_flaky:
                    attempt = STORE.flaky_attempts.get(order_id, 0) + 1
                    STORE.flaky_attempts[order_id] = attempt
                    if attempt < 3:
                        self.send_json(
                            HTTPStatus.SERVICE_UNAVAILABLE,
                            {
                                "error": "payment_gateway_busy",
                                "message": f"Transient gateway timeout on attempt {attempt}",
                                "attempt": attempt,
                            },
                            extra_headers={"Retry-After": "1"},
                        )
                        return
                else:
                    attempt = STORE.flaky_attempts.get(order_id, 0) + 1

                if order["status"] == "paid":
                    self.send_json(HTTPStatus.CONFLICT, {"error": "already_paid"})
                    return
                order["status"] = "paid"
                order["paid_at"] = now_iso()

            self.send_json(
                HTTPStatus.OK,
                {
                    "payment_id": f"pay_{uuid.uuid4().hex[:10]}",
                    "order_id": order_id,
                    "status": "paid",
                    "attempt": attempt,
                },
            )
            return

        m_refund = re.fullmatch(r"/orders/([A-Za-z0-9_-]+)/refund", path)
        if m_refund:
            user = self.current_user()
            if not user:
                self.send_json(HTTPStatus.UNAUTHORIZED, {"error": "unauthorized"})
                return
            admin_key = self.headers.get("X-Admin-Key", "")
            if user["role"] != "admin" and admin_key != "xmres-admin-secret":
                self.send_json(HTTPStatus.FORBIDDEN, {"error": "forbidden", "message": "Admin role or X-Admin-Key required"})
                return

            order_id = m_refund.group(1)
            with STORE.lock:
                order = STORE.orders.get(order_id)
                if not order:
                    self.send_json(HTTPStatus.NOT_FOUND, {"error": "not_found"})
                    return
                if order["status"] != "paid":
                    self.send_json(HTTPStatus.CONFLICT, {"error": "invalid_state", "message": "Only paid orders can be refunded"})
                    return
                for item in order["items"]:
                    prod = STORE.products.get(item["product_id"])
                    if prod:
                        prod["stock"] += item["quantity"]
                order["status"] = "refunded"
                order["refunded_at"] = now_iso()

            self.send_json(
                HTTPStatus.OK,
                {
                    "refund_id": f"ref_{uuid.uuid4().hex[:10]}",
                    "order_id": order_id,
                    "status": "refunded",
                },
            )
            return

        self.send_json(HTTPStatus.NOT_FOUND, {"error": "not_found", "path": path})


def main() -> None:
    parser = argparse.ArgumentParser(description="E-Commerce mock API server for xmres")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8781)
    args = parser.parse_args()

    server = ThreadingHTTPServer((args.host, args.port), Handler)
    print(f"ecommerce-orders mock server listening on http://{args.host}:{args.port}")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("\nShutting down ecommerce-orders mock server.")
        server.server_close()


if __name__ == "__main__":
    main()
