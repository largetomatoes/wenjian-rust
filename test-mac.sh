#!/bin/zsh
set -euo pipefail
cd -- "${0:A:h}"
python3 - <<'PY'
import hashlib
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
import pathlib
import re
import shutil
import signal
import sqlite3
import struct
import subprocess
import tempfile
import threading
import time
from urllib.parse import urlparse
from zipfile import ZipFile

root = pathlib.Path.cwd()
application = pathlib.Path(os.environ.get("WENJIAN_TEST_MAC_APP", root / "交付/问间·Rust.app/Contents/MacOS/WenjianLocal"))
fixture = root / "tests/fixtures/reading.pdf"

def mixed_scan(source, target):
    # Reuse the existing scan image XObject without duplicating image data.
    objects = {int(key): body for key, body in re.findall(
        rb"(?m)^(\d+) 0 obj\n(.*?)\nendobj(?=\n)", source.read_bytes(), re.S)}
    children = list(range(8, 29))
    objects[2] = ("<< /Type /Pages /Count 21 /Kids [" +
                  " ".join(f"{key} 0 R" for key in children) + "] >>").encode()
    for offset, key in enumerate(children[:-1]):
        objects[key] = objects[3 + offset % 2]
    objects[28] = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 750] /Resources << /Font << /F1 30 0 R >> >> /Contents 29 0 R >>"
    text = b"BT /F1 14 Tf 70 700 Td (This page already has selectable native PDF text.) Tj ET"
    objects[29] = (f"<< /Length {len(text)} >>\nstream\n".encode() + text + b"\nendstream")
    objects[30] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"
    out = bytearray(b"%PDF-1.4\n")
    offsets = [0]
    for key in range(1, 31):
        offsets.append(len(out))
        out.extend(f"{key} 0 obj\n".encode() + objects[key] + b"\nendobj\n")
    xref = len(out)
    out.extend(b"xref\n0 31\n0000000000 65535 f \n")
    for offset in offsets[1:]:
        out.extend(f"{offset:010d} 00000 n \n".encode())
    out.extend(f"trailer\n<< /Size 31 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode())
    target.write_bytes(out)

def smoke(command, result):
    process = subprocess.run(command, timeout=40, capture_output=True, text=True)
    if process.stderr:
        print(process.stderr)
    if process.returncode or not result.exists():
        raise SystemExit(f"AppKit smoke test failed, exit {process.returncode}")
    payload = json.loads(result.read_text())
    print(json.dumps(payload, ensure_ascii=False, indent=2))
    if not payload["ok"]:
        raise SystemExit(1)

def wait_for(process, ready, description):
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline and process.poll() is None:
        if ready():
            return
        time.sleep(0.006)
    raise RuntimeError(f"did not observe {description}")

def kill_while(command, ready, description):
    with subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE) as app:
        try:
            wait_for(app, ready, description)
        finally:
            if app.poll() is None:
                app.kill()
            _, errors = app.communicate(timeout=10)
            if errors:
                print(errors.decode(errors="replace").strip())
        if app.returncode != -signal.SIGKILL:
            raise RuntimeError(f"the test application exited before SIGKILL ({app.returncode})")

def draft_checkpoint(profile, result):
    if not result.exists():
        return False
    database = (profile / "wenjian-local.sqlite3").as_uri() + "?mode=ro"
    with sqlite3.connect(database, uri=True, timeout=0.1) as connection:
        board = connection.execute("SELECT body FROM drafts").fetchone()
        note = connection.execute("SELECT data FROM process_note_draft").fetchone()
    return all((board, note)) and "意外退出前的笔记板草稿" in board[0] and "意外退出前的过程笔记草稿" in note[0]

def zotero_fixture(base):
    paper = {"key":"PAPER001","title":"思路与书籍","itemType":"journalArticle",
             "creators":[{"name":"西林"}]}
    pdf = {"key":"ATTACH01","title":"正文 PDF","itemType":"attachment","contentType":"application/pdf"}
    attachment_file = base / "Zotero 附件.pdf"
    shutil.copyfile(fixture, attachment_file)
    class Api(BaseHTTPRequestHandler):
        annotation_reads = 0

        def log_message(self, *args):
            pass

        def do_GET(self):
            path = urlparse(self.path).path.removeprefix("/api/users/0/")
            if path == "collections":
                rows = [{"key":"PARENT01","name":"项目资料","parentCollection":False},
                        {"key":"CHILD001","name":"阅读","parentCollection":"PARENT01"}]
            elif path == "items/top":
                rows = [paper, {"key":"PAPER002","itemType":"book","title":"另一本文献"}]
            elif path == "collections/CHILD001/items/top":
                rows = [paper]
            elif path == "items/PAPER001/children":
                rows = [pdf, {**pdf,"key":"ATTACH02","title":"附录 PDF"}]
            elif path == "items/ATTACH01/file/view/url":
                data = attachment_file.as_uri().encode()
                self.send_response(200)
                self.send_header("Zotero-Server-ID", "test-zotero-instance")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
            elif path == "items/ATTACH01/children":
                Api.annotation_reads += 1
                text = "应在问间找到的批注" if Api.annotation_reads == 1 else "Zotero 回传的新批注"
                rows = [
                    {"key":"ANNOT001","itemType":"annotation","annotationType":"highlight",
                     "annotationText":"Reading connects our questions.","annotationComment":text,
                     "annotationPosition":json.dumps({"pageIndex":1,"rects":[[48,600,220,620]]})},
                    {"key":"ANNOT002","itemType":"annotation","annotationType":"note",
                     "annotationComment":"第二条 Zotero 批注",
                     "annotationPosition":json.dumps({"pageIndex":2,"rects":[[70,405,90,425]]})},
                    {"key":"ANNOT003","itemType":"annotation","annotationType":"ink",
                     "annotationPosition":json.dumps({"pageIndex":2,"paths":[[0,4,5,6]]})},
                ]
            else:
                self.send_error(404)
                return
            data = json.dumps([{"data": row} for row in rows], ensure_ascii=False).encode()
            self.send_response(200)
            self.send_header("Zotero-Server-ID", "test-zotero-instance")
            self.send_header("Total-Results", str(len(rows)))
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    with ThreadingHTTPServer(("127.0.0.1", 0), Api) as api:
        thread = threading.Thread(target=api.serve_forever, daemon=True)
        thread.start()
        try:
            os.environ["WENJIAN_TEST_ZOTERO_PORT"] = str(api.server_address[1])
            result = base / "zotero.json"
            smoke([application, "--smoke-zotero", base / "zotero-library", fixture, result], result)
        finally:
            del os.environ["WENJIAN_TEST_ZOTERO_PORT"]
            api.shutdown()
            thread.join()

def old_archive_round_trip(base):
    book = fixture.read_bytes()
    name = "旧书.pdf"
    notes = {"data": {
        "notes": [{"id": "root", "title": "待解释的问题"}],
        "questionPages": [{"id": "page", "rootId": "root", "title": "旧问题页"}],
        "libraryFolders": [{"id": "folder", "name": "原有分类"}],
        "libraryBooks": [{"id": "old-book", "format": "pdf", "title": "旧书",
                          "storedFile": name, "folderId": "folder"}],
        "libraryHighlights": [{"id": "highlight", "libraryBookId": "old-book",
                               "sourceLocation": "pdf:1", "quote": "Page 1"}],
        "bookThoughts": [{"id": "board", "libraryBookId": "old-book",
                          "composition": {"title": "随读", "body": "旧笔记"},
                          "revisions": [{"body": "旧思路版本"}]}],
    }}
    drafts = {"home": {"drafts": {"root": {"text": "未完成的问题草稿"}}}}
    encode = lambda value: json.dumps(value, ensure_ascii=False).encode()
    note_bytes, draft_bytes = encode(notes), encode(drafts)
    def item(data):
        return {"size": len(data), "sha256": hashlib.sha256(data).hexdigest()}
    valid = base / "旧版.wenjian-backup"
    for version in (1, 2):
        manifest = {"format": "wenjian-complete-backup", "version": version,
                    "notebook": item(note_bytes), "books": [dict(item(book), storedFile=name)]}
        if version == 2:
            manifest["drafts"] = item(draft_bytes)
        head = encode(manifest)
        payload = b"WENJIAN_BACKUP_V1\n" + struct.pack(">Q", len(head)) + head + note_bytes
        payload += (draft_bytes if version == 2 else b"") + book
        valid.write_bytes(payload)
        restored = base / f"迁移资料库 v{version}"
        command = [application, "--migrate-legacy-backup", valid, restored]
        run = subprocess.run(command, capture_output=True, text=True, timeout=60, check=True)
        result = json.loads(run.stdout)
        assert result["book_files_verified"] == 1 and result["board_versions"] == 1, result
        assert hashlib.sha256(next((restored / "library").glob("*.pdf")).read_bytes()).digest() == hashlib.sha256(book).digest()
        with sqlite3.connect((restored / "wenjian-local.sqlite3").as_uri() + "?mode=ro", uri=True) as db:
            assert db.execute("SELECT COUNT(*) FROM reading_boards").fetchone() == (1,)
            assert db.execute("SELECT COUNT(*) FROM marks").fetchone() == (1,), result
            assert db.execute("SELECT COUNT(*) FROM question_thought_drafts").fetchone() == (version - 1,)
        assert subprocess.run(command, capture_output=True, timeout=60).returncode != 0
        assert valid.read_bytes() == payload
    corrupt = base / "损坏.wenjian-backup"
    corrupt.write_bytes(payload[:-1] + bytes((payload[-1] ^ 1,)))
    rejected = base / "应拒绝"
    failure = subprocess.run([application, "--migrate-legacy-backup", corrupt, rejected],
                             capture_output=True, text=True, timeout=60)
    assert failure.returncode != 0 and "SHA256" in failure.stderr and not rejected.exists(), failure.stderr
    print("OK: v1/v2 legacy backups preserve books, highlights, board history and drafts, and reject corruption", flush=True)

with tempfile.TemporaryDirectory(prefix="wenjian-native-test-") as temporary:
    base = pathlib.Path(temporary)
    old_archive_round_trip(base)
    epub = fixture.with_name("reading.epub")
    svg_cover = base / "svg-cover.epub"
    paginated = base / "paginated.epub"
    other_scan = base / "alternate-scan.pdf"
    shutil.copyfile(fixture.with_name("scan.pdf"), base / "scan.pdf")
    batch_pdf = base / "batch-scan.pdf"
    mixed_scan(base / "scan.pdf", batch_pdf)
    other_scan.write_bytes(fixture.with_name("scan.pdf").read_bytes() + b"\n% comparison fixture\n")
    shutil.copyfile(epub, base / "unpaginated.epub")
    with ZipFile(epub) as original, ZipFile(svg_cover, "w") as output:
        for entry in original.infolist():
            data = original.read(entry)
            if entry.filename == "Text/opening.xhtml":
                data = b"""<html xmlns="http://www.w3.org/1999/xhtml"><body>
                    <svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
                      <image xlink:href="Images/figure.png" />
                    </svg>
                  </body></html>"""
            elif entry.filename == "Text/end.xhtml":
                paragraphs = ''.join(
                    f"<p>第 {n} 段。阅读时把原文和当时的思考一起留下。问题和笔记可以回到同一处原文。</p>"
                    for n in range(180)
                ).encode()
                note = '<p>脚注示例<img src="Images/figure.png" alt="note" zy-footnote="测试脚注"/>保留上下文。</p>'.encode()
                note += '<p>阅读脚注<a role="doc-noteref" href="notes.xhtml#one">[注甲]</a>。</p>'.encode()
                data = data.replace(b"</body>", note + paragraphs + b"</body>")
            output.writestr(entry, data)
        output.writestr("Text/notes.xhtml", '<html><body><aside role="doc-footnote" id="one">跨章原注</aside></body></html>'.encode())
    with ZipFile(epub) as original, ZipFile(base / "legacy-toc.epub", "w") as output:
        for entry in original.infolist():
            data = original.read(entry)
            if entry.filename.endswith(".opf"):
                data = data.replace(b' properties="nav"', b'')
                data = data.replace(b'</manifest>', b'<item id="toc" href="index.ncx" media-type="application/x-dtbncx+xml"/></manifest>')
            output.writestr(entry, data)
        output.writestr("Text/index.ncx", '<ncx><navMap><navPoint><navLabel><text>旧书的分节</text></navLabel><content src="middle.xhtml#target"/></navPoint></navMap></ncx>')
    with ZipFile(epub) as original, ZipFile(base / "dividers.epub", "w") as output:
        for entry in original.infolist():
            data = original.read(entry)
            if entry.filename.endswith(".opf"):
                data = data.replace(b'</manifest>', b'<item id="blank" href="blank.xhtml" media-type="application/xhtml+xml"/></manifest>')
                data = data.replace(b'<itemref ', b'<itemref idref="blank"/><itemref ')
                data = data.replace(b'</spine>', b'<itemref idref="blank"/></spine>')
            output.writestr(entry, data)
        output.writestr("Text/blank.xhtml", "<html><body><p>&#160;</p></body></html>")
    with ZipFile(epub) as original, ZipFile(base / "shelf.epub", "w") as output:
        for entry in original.infolist():
            data = original.read(entry)
            if entry.filename.endswith(".opf"):
                data = data.replace(b"</metadata>", '<dc:creator>样书作者</dc:creator></metadata>'.encode())
            output.writestr(entry, data)
    with ZipFile(epub) as original, ZipFile(paginated, "w") as output:
        for entry in original.infolist():
            data = original.read(entry)
            if entry.filename == "Text/nav.xhtml":
                listing = b'''<nav epub:type="page-list" hidden=""><ol>
                    <li><a href="opening.xhtml">v</a></li>
                    <li><a href="middle.xhtml#target">11</a></li>
                    <li><a href="end.xhtml#printed-last">123456</a></li>
                    <li><a href="end.xhtml#missing">99</a></li>
                </ol></nav>'''
                data = data.replace(b"</body>", listing + b"</body>")
            elif entry.filename == "Text/end.xhtml":
                data = data.replace(b"<p>", b'<p id="printed-last">', 1)
            output.writestr(entry, data)
    for mode, profile, sample in [
        ("--smoke", "profile", fixture),
        ("--smoke-reopen", "restored", fixture),
        ("--smoke-scan", "scan", fixture.with_name("scan.pdf")),
        ("--smoke-scan-fallback", "scan-fallback", fixture.with_name("scan.pdf")),
        ("--smoke-book-scan", "book-scan", batch_pdf),
        ("--smoke-epub", "epub", fixture.with_name("reading.epub")),
        ("--smoke-epub-cover", "epub-cover", svg_cover),
        ("--smoke-epub-reopen", "epub-restored", fixture.with_name("reading.epub")),
        ("--smoke-epub-pages", "epub-pages", paginated),
        ("--smoke-epub-pages-reopen", "epub-pages", paginated),
        ("--smoke-compare", "comparison", fixture),
        ("--smoke-compare-reopen", "comparison-restored", fixture),
        ("--smoke-compare-scan", "comparison-scan", other_scan),
        ("--smoke-questions", "question-workspace", fixture),
        ("--smoke-questions-reopen", "questions-restored", fixture),
        ("--smoke-cards", "cards-workspace", fixture),
        ("--smoke-cards-reopen", "cards-restored", fixture),
        ("--smoke-cross", "cross-workspace", fixture),
        ("--smoke-cross-reopen", "cross-restored", fixture),
        ("--smoke-question-pages", "multiple-question-pages", fixture),
        ("--smoke-interface", "native-interface", fixture),
        ("--smoke-reader-polish", "polished-reading", fixture),
        ("--smoke-reading-boards", "multiple-reading-boards", fixture),
        ("--smoke-materials", "materials-workspace", fixture),
        ("--smoke-materials-reopen", "materials-restored", fixture),
        ("--smoke-articles", "articles-workspace", fixture),
        ("--smoke-articles-reopen", "articles-restored", fixture),
        ("--smoke-recovery", "recovery-workspace", fixture),
        ("--smoke-recovery-reopen", "graphically-restored", fixture),
        ("--smoke-shelf", "shelf-workspace", base / "shelf.pdf"),
        ("--smoke-shelf-reopen", "shelf-workspace", base / "shelf.pdf"),
        ("--smoke-pdf-chapters", "chapter-workspace", fixture),
        ("--smoke-pdf-chapters-reopen", "chapter-workspace", fixture),
        ("--smoke-connections", "connection-workspace", fixture),
        ("--smoke-connections-reopen", "connection-workspace", fixture),
    ]:
        if os.environ.get("WENJIAN_TEST_SKIP_VISION") == "1" and mode in ("--smoke-scan", "--smoke-compare-scan"):
            print(f"Skipped by request: {mode}")
            continue
        if mode.startswith("--smoke-shelf"):
            shutil.copyfile(fixture, sample)
        result = base / (mode[2:] + ".json")
        command = [application, mode, base / profile, sample, result]
        smoke(command, result)

    zotero_fixture(base)
    records = base / "reading-records.json"
    smoke([application, "--smoke-reading-records", base / "record-library", fixture, records], records)

    crash = base / "crash-workspace"
    armed = base / "crash-armed.json"
    kill_while(
        [application, "--smoke-crash-arm", crash, fixture, armed],
        lambda: draft_checkpoint(crash, armed), "both real autosave checkpoints",
    )
    reopened = base / "crash-reopen.json"
    smoke([application, "--smoke-crash-reopen", crash, fixture, reopened], reopened)

    oversized = base / "backup-volume.pdf"
    shutil.copyfile(fixture, oversized)
    with oversized.open("r+b") as dst:
        dst.truncate(256 * 1024 * 1024)
    backup_profile = base / "backup-crash-workspace"
    backup_marker = base / "backup-armed.json"
    target = base / "interrupted-backup"
    def copying():
        for stage in base.glob(".wenjian-backup-*"):
            for copied in (stage / "library").glob("*.pdf"):
                try:
                    if 1_000_000 < copied.stat().st_size < oversized.stat().st_size:
                        return True
                except FileNotFoundError:
                    pass
        return False
    kill_while([application, "--smoke-backup-arm", backup_profile, oversized, backup_marker], copying,
               "a partially copied book")
    if target.exists() or not list(base.glob(".wenjian-backup-*")):
        raise RuntimeError("the interrupted backup was exposed as complete")
    with sqlite3.connect((backup_profile / "wenjian-local.sqlite3").as_uri() + "?mode=ro", uri=True) as connection:
        if connection.execute("PRAGMA quick_check").fetchone() != ("ok",):
            raise RuntimeError("interrupted backup damaged its source database")
        if connection.execute("SELECT body FROM drafts").fetchone() != ("正在备份时原库仍安全",):
            raise RuntimeError("interrupted backup lost the original draft")
    print(json.dumps({"ok": True, "checks": ["killed the app during a real backup copy, kept the original draft and SQLite integrity, and did not publish the partial export"]}))
PY
