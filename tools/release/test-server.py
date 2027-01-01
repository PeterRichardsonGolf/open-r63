#!/usr/bin/env python3
"""test-server.py FOLDER [PORT]: made-up releases for the rehearsal of an update (docs/releasing.md).

It answers on this computer only (127.0.0.1), as GitHub does for the launcher: the list of releases, and their files.
Each folder in FOLDER that is named after a tag (v0.1.0-pre.3) is a release, with the files that sign-update.sh
leaves in it. The folder is read at each request, so a release that is moved away is one that was pulled.

Only a rehearsal build asks this server, and only when it is told to: OPEN_R63_TEST_SERVER is the port."""

import http.server
import json
import os
import re
import sys
import time

FILE = re.compile(r"/(v[0-9][0-9A-Za-z.-]*)/([0-9A-Za-z][0-9A-Za-z._-]*)")


def releases(root):
    out = []
    for tag in sorted(os.listdir(root)):
        folder = os.path.join(root, tag)
        if not FILE.fullmatch(f"/{tag}/x") or not os.path.isdir(folder):
            continue
        made = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(os.path.getmtime(folder)))
        out.append({"tag_name": tag, "name": f"Open-R63 {tag}", "draft": False, "prerelease": True,
                    "published_at": made, "html_url": "", "body": "A made-up release for a rehearsal.",
                    "assets": [{"name": f} for f in sorted(os.listdir(folder))]})
    return out


def server(root, port):
    class Answers(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            asked = FILE.fullmatch(self.path)
            if re.fullmatch(r"/repos/[\w.-]+/[\w.-]+/releases", self.path):
                self.answer(json.dumps(releases(root)).encode())
            elif asked and os.path.isfile(path := os.path.join(root, *asked.groups())):
                with open(path, "rb") as f:
                    self.answer(f.read())
            else:
                self.send_error(404)

        def answer(self, body):
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    return http.server.ThreadingHTTPServer(("127.0.0.1", port), Answers)


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3) or not os.path.isdir(sys.argv[1]):
        sys.exit("usage: test-server.py FOLDER [PORT]")
    s = server(sys.argv[1], int(sys.argv[2]) if len(sys.argv) == 3 else 8063)
    print(f"releases: {', '.join(r['tag_name'] for r in releases(sys.argv[1])) or 'none'}")
    print(f"OPEN_R63_TEST_SERVER={s.server_address[1]}", flush=True)
    try:
        s.serve_forever()
    except KeyboardInterrupt:
        pass
