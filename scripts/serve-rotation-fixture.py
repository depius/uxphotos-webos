#!/usr/bin/env python3
"""Serve one synthetic rotation fixture on a selected LAN address for the LG player."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import ipaddress
import json
from pathlib import Path
import re


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("--listen", required=True, type=ipaddress.IPv4Address)
    parser.add_argument("--port", type=int, default=8765)
    args = parser.parse_args()
    if not args.listen.is_private or args.listen.is_unspecified:
        parser.error("Use a private LAN address assigned to this computer")
    if not args.fixture.is_file() or not re.fullmatch(r"rotation-(0|90|180|270|mirror|180-reference)\.mov", args.fixture.name):
        parser.error("Select a generated rotation fixture")
    size = args.fixture.stat().st_size
    if not size:
        parser.error("The fixture is empty")
    route = "/" + args.fixture.name

    class Fixture(BaseHTTPRequestHandler):
        def do_HEAD(self):
            self.transfer(False)

        def do_GET(self):
            self.transfer(True)

        def transfer(self, body):
            if self.path != route:
                return self.send_error(404)
            range_header = self.headers.get("Range")
            first, last = 0, size - 1
            if range_header:
                match = re.fullmatch(r"bytes=(\d{0,12})-(\d{0,12})", range_header)
                if match is None or not any(match.groups()):
                    return self.send_error(416)
                begin, end = match.groups()
                if begin:
                    first = int(begin)
                    last = min(last, int(end)) if end else last
                else:
                    suffix = int(end)
                    first = max(0, size - suffix)
                if not 0 <= first <= last < size:
                    return self.send_error(416)
            self.send_response(206 if range_header else 200)
            self.send_header("Content-Type", "video/quicktime")
            self.send_header("Accept-Ranges", "bytes")
            if range_header:
                self.send_header("Content-Range", f"bytes {first}-{last}/{size}")
            self.send_header("Content-Length", str(last - first + 1))
            self.end_headers()
            if body:
                with args.fixture.open("rb") as file:
                    file.seek(first)
                    remaining = last - first + 1
                    try:
                        while remaining:
                            chunk = file.read(min(remaining, 256 * 1024))
                            if not chunk:
                                break
                            self.wfile.write(chunk)
                            remaining -= len(chunk)
                    except (BrokenPipeError, ConnectionResetError):
                        pass

    with ThreadingHTTPServer((str(args.listen), args.port), Fixture) as server:
        path = f"http://{args.listen}:{server.server_port}{route}"
        payload = {"id": "com.webos.app.photovideo", "params": {"payload": [{
            "fullPath": path, "fileName": args.fixture.stem, "mediaType": "VIDEO",
            "deviceType": "DMR", "lastPlayPosition": -1, "dlnaInfo": {
                "opVal": 1, "duration": 0, "flagVal": 4096,
                "contentLength": str(size), "cleartextSize": "-1",
                "protocolInfo": "http-get:*:video/quicktime:DLNA.ORG_OP=01",
            },
        }]}}
        print("Run this on the TV's SSH shell, then keep the fixture server open during playback.", flush=True)
        print("luna-send-pub -n 1 -f luna://com.webos.applicationManager/launch '" + json.dumps(payload) + "'", flush=True)
        server.serve_forever()


if __name__ == "__main__":
    main()
