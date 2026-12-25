#!/usr/bin/env python3
"""Local HTTP server with optional Range support for download-manager tests."""

from __future__ import annotations

import argparse
import hashlib
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def build_payload(size: int) -> bytes:
    return bytes((i * 31 + 17) % 256 for i in range(size))


class RangeHandler(BaseHTTPRequestHandler):
    payload = b""
    support_ranges = True
    filename = "sample.bin"

    def log_message(self, fmt: str, *args) -> None:
        print("[%s] %s" % (self.log_date_time_string(), fmt % args))

    def _send_common(self, status: int, length: int, extra: dict[str, str] | None = None) -> None:
        self.send_response(status)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Disposition", f'attachment; filename="{self.filename}"')
        self.send_header("Content-Length", str(length))
        if self.support_ranges:
            self.send_header("Accept-Ranges", "bytes")
        if extra:
            for key, value in extra.items():
                self.send_header(key, value)
        self.end_headers()

    def do_HEAD(self) -> None:
        self._send_common(200, len(self.payload))

    def do_GET(self) -> None:
        data = self.payload
        range_header = self.headers.get("Range")
        if self.support_ranges and range_header and range_header.startswith("bytes="):
            spec = range_header.split("=", 1)[1]
            start_s, _, end_s = spec.partition("-")
            start = int(start_s) if start_s else 0
            end = int(end_s) if end_s else len(data) - 1
            end = min(end, len(data) - 1)
            chunk = data[start : end + 1]
            self._send_common(
                206,
                len(chunk),
                {"Content-Range": f"bytes {start}-{end}/{len(data)}"},
            )
            self.wfile.write(chunk)
            return
        self._send_common(200, len(data))
        self.wfile.write(data)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument("--size", type=int, default=8 * 1024 * 1024)
    parser.add_argument("--no-ranges", action="store_true")
    args = parser.parse_args()

    payload = build_payload(args.size)
    RangeHandler.payload = payload
    RangeHandler.support_ranges = not args.no_ranges
    digest = hashlib.sha256(payload).hexdigest()
    server = ThreadingHTTPServer((args.host, args.port), RangeHandler)
    print(f"Serving {args.size} bytes on http://{args.host}:{args.port}/sample.bin")
    print(f"SHA256 {digest}")
    print("Ranges:", "off" if args.no_ranges else "on")
    server.serve_forever()


if __name__ == "__main__":
    main()
