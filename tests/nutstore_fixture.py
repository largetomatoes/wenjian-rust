import base64
import pathlib
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from xml.sax.saxutils import escape


ROOT = pathlib.Path(sys.argv[1])
AUTH = "Basic " + base64.b64encode(b"reader@example.invalid:fixture-password").decode()


class WebDAV(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def respond(self, status, body=b"", *, length=None):
        self.send_response(status)
        self.send_header("Content-Length", str(len(body) if length is None else length))
        self.end_headers()
        if body and self.command != "HEAD":
            self.wfile.write(body)

    def authorized_path(self):
        if self.headers.get("Authorization") != AUTH:
            self.respond(401)
            return None
        if not self.path.startswith("/dav/") or ".." in self.path.split("/"):
            self.respond(404)
            return None
        return ROOT / self.path.removeprefix("/dav/")

    def do_PROPFIND(self):
        self.rfile.read(int(self.headers.get("Content-Length", 0)))
        path = self.authorized_path()
        if path is None:
            return
        if self.path == "/dav/" and (ROOT / "html-response").exists():
            self.respond(200, b"<html>sign in</html>")
            return
        if self.path == "/dav/WenjianRust-v1/revisions/" and (ROOT / "deny-directory").exists():
            self.respond(401)
            return
        if self.path == "/dav/WenjianRust-v1/revisions/" and (ROOT / "conflict-revisions").exists():
            self.respond(409)
            return
        if not path.is_dir():
            self.respond(404 if path.parent.is_dir() and not (ROOT / "missing-is-conflict").exists() else 409)
            return
        paths = [path]
        if self.headers.get("Depth") == "1":
            paths.extend(sorted(path.iterdir()))
        entries = []
        for item in paths:
            href = escape("/dav/" + item.relative_to(ROOT).as_posix().removeprefix("."))
            if item.is_dir() and not href.endswith("/"):
                href += "/"
            entries.append(f"<d:response><d:href>{href}</d:href><d:propstat>"
                           "<d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>")
        self.respond(207, ('<d:multistatus xmlns:d="DAV:">' + ''.join(entries) + '</d:multistatus>').encode())

    def do_MKCOL(self):
        path = self.authorized_path()
        if path is not None:
            try:
                path.mkdir()
                self.respond(201)
            except FileNotFoundError:
                self.respond(409)
            except FileExistsError:
                self.respond(405)

    def do_PUT(self):
        data = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        path = self.authorized_path()
        if path is None:
            return
        if self.headers.get("If-None-Match") != "*":
            self.respond(400)
            return
        fault = ROOT / "fail-next-write"
        if fault.exists():
            fault.unlink()
            self.respond(503)
            return
        try:
            with path.open("xb") as output:
                output.write(data)
            self.respond(201)
        except FileExistsError:
            self.respond(412)

    def do_GET(self):
        path = self.authorized_path()
        if path is not None:
            if not path.is_file():
                self.respond(404)
            elif self.command == "HEAD":
                self.respond(200, length=path.stat().st_size)
            else:
                self.respond(200, path.read_bytes())

    do_HEAD = do_GET


server = ThreadingHTTPServer(("127.0.0.1", 0), WebDAV)
print(server.server_port, flush=True)
server.serve_forever()
