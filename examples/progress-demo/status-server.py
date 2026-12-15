#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
# SPDX-License-Identifier: Apache-2.0
"""Bench stand-in for ghaf-sfo-laptop's action-status socket.

One request, one reply: a job name in, the first line of <dir>/<job> out, or
`none`. Usage: status-server.py <dir> <port>
"""

import pathlib
import socketserver
import sys


class Handler(socketserver.StreamRequestHandler):
    def handle(self):
        job = self.rfile.readline().decode(errors="replace").strip()
        reply = "none"
        # Before the path: this check is what stops traversal.
        if not job.replace("-", "").isalnum():
            reply = "unknown-job"
        else:
            status = pathlib.Path(sys.argv[1]) / job
            lines = status.read_text().splitlines() if status.is_file() else []
            if lines:
                reply = lines[0]
        self.wfile.write(f"{reply}\n".encode())


class Server(socketserver.ThreadingTCPServer):
    allow_reuse_address = True


if __name__ == "__main__":
    with Server(("127.0.0.1", int(sys.argv[2])), Handler) as server:
        server.serve_forever()
