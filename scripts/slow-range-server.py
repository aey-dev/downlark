#!/usr/bin/env python3
"""Slow Range server used to exercise pause/resume in the desktop UI."""

from __future__ import annotations

import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PAYLOAD = bytes((i * 31 + 17) % 256 for i in range(6 * 1024 * 1024))


class SlowRangeHandler(BaseHTTPRequestHandler):
    def log_message(self, fmt: str, *args) -> None:
        print("[%s] %s" % (self.log_date_time_string(), fmt % args), flush=True)

    def _send(self, status: int, length: int, extra: dict[str, str] | None = None) -> None:
        self.send_response(status)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Disposition", 'attachment; filename="slow.bin"')
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Length", str(length))
        if extra:
            for key, value in extra.items():
                self.send_header(key, value)
        self.end_headers()

    def do_HEAD(self) -> None:
        self._send(200, len(PAYLOAD))

    def do_GET(self) -> None:
        data = PAYLOAD
        range_header = self.headers.get("Range")
        if range_header and range_header.startswith("bytes="):
            spec = range_header.split("=", 1)[1]
            start_s, _, end_s = spec.partition("-")
            start = int(start_s) if start_s else 0
            end = int(end_s) if end_s else len(data) - 1
            end = min(end, len(data) - 1)
            chunk = data[start : end + 1]
            self._send(206, len(chunk), {"Content-Range": f"bytes {start}-{end}/{len(data)}"})
            body = chunk
        else:
            self._send(200, len(data))
            body = data
        for i in range(0, len(body), 16 * 1024):
            self.wfile.write(body[i : i + 16 * 1024])
            time.sleep(0.12)


if __name__ == "__main__":
    print("slow server on http://127.0.0.1:8767/slow.bin", flush=True)
    ThreadingHTTPServer(("127.0.0.1", 8767), SlowRangeHandler).serve_forever()
