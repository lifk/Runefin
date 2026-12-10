#!/usr/bin/env python3
"""Serve a Runefin web build the way a static host should: Brotli (or gzip) for the assets.

The shipping wasm is ~18 MB raw, ~4.95 MB brotli and ~6.7 MB gzipped; `python3 -m http.server`
sends it raw. This server prefers the `.br` files the build writes, falls back to gzip, sets
`application/wasm` and a short cache for the assets.

    python3 scripts/web-serve.py --port 8000 target/web
"""

import argparse
import email.utils
import gzip
import http.server
import mimetypes
import os
import pathlib
import threading

CACHE: dict[tuple[str, float], bytes] = {}
LOCK = threading.Lock()
COMPRESSIBLE = (".wasm", ".js", ".mjs", ".html", ".css", ".json", ".svg", ".ttf")


class Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {
        **http.server.SimpleHTTPRequestHandler.extensions_map,
        ".wasm": "application/wasm",
        ".js": "text/javascript",
        ".mjs": "text/javascript",
        ".ttf": "font/ttf",
    }
    protocol_version = "HTTP/1.1"

    def compress(self, path: pathlib.Path) -> bytes:
        stat = path.stat()
        key = (str(path), stat.st_mtime)
        with LOCK:
            cached = CACHE.get(key)
        if cached is not None:
            return cached
        body = gzip.compress(path.read_bytes(), compresslevel=9)
        with LOCK:
            CACHE[key] = body
        return body

    def do_GET(self):
        path = pathlib.Path(self.translate_path(self.path))
        if not path.is_file() or path.suffix not in COMPRESSIBLE:
            return super().do_GET()
        accept = self.headers.get("Accept-Encoding", "")
        # The build writes `<asset>.br` next to the wasm and JS (brotli quality 11): 18 MB of
        # wasm is 6.76 MB gzipped and 4.95 MB brotli, so prefer it when the client takes it.
        brotli_path = path.with_name(path.name + ".br")
        use_brotli = (
            "br" in accept
            and brotli_path.is_file()
            and brotli_path.stat().st_mtime >= path.stat().st_mtime
        )
        accepts_gzip = "gzip" in accept
        if use_brotli:
            body = brotli_path.read_bytes()
        elif accepts_gzip:
            body = self.compress(path)
        else:
            body = path.read_bytes()
        content_type = self.extensions_map.get(
            path.suffix, mimetypes.guess_type(path.name)[0] or "application/octet-stream"
        )
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        if use_brotli:
            self.send_header("Content-Encoding", "br")
            self.send_header("Vary", "Accept-Encoding")
        elif accepts_gzip:
            self.send_header("Content-Encoding", "gzip")
            self.send_header("Vary", "Accept-Encoding")
        self.send_header("Content-Length", str(len(body)))
        self.send_header(
            "Cache-Control",
            "no-cache" if path.name == "index.html" else "public, max-age=3600",
        )
        self.send_header("Last-Modified", email.utils.formatdate(path.stat().st_mtime, usegmt=True))
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("root", nargs="?", default="target/web", help="the built folder")
    parser.add_argument("--port", type=int, default=8000)
    parser.add_argument("--bind", default="127.0.0.1")
    args = parser.parse_args()
    handler = lambda *a, **kw: Handler(*a, directory=args.root, **kw)
    server = http.server.ThreadingHTTPServer((args.bind, args.port), handler)
    print(f"http://{args.bind}:{args.port}/  ({os.path.abspath(args.root)})")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
