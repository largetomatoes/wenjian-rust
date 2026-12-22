#!/bin/zsh
set -euo pipefail
cd -- "${0:A:h}"
python3 - "$@" <<'PY'
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile


def pdf(path, count):
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        f"<< /Type /Pages /Count {count} /Kids [{' '.join(f'{4 + 2*i} 0 R' for i in range(count))}] >>".encode(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]
    for i in range(count):
        stream = (f"BT /F1 14 Tf 56 732 Td (Reading sample {i + 1:03d}) Tj 0 -30 Td "
                  "(Notes on interpretation and the sources of an argument.) Tj ET").encode()
        objects.extend([
            (f"<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 3 0 R >> >> "
             f"/MediaBox [0 0 612 792] /Contents {5 + 2*i} 0 R >>").encode(),
            f"<< /Length {len(stream)} >>\nstream\n".encode() + stream + b"\nendstream",
        ])
    data = bytearray(b"%PDF-1.4\n")
    offsets = []
    for i, content in enumerate(objects, 1):
        offsets.append(len(data))
        data.extend(f"{i} 0 obj\n".encode() + content + b"\nendobj\n")
    xref = len(data)
    data.extend(f"xref\n0 {len(objects)+1}\n0000000000 65535 f \n".encode())
    for offset in offsets:
        data.extend(f"{offset:010} 00000 n \n".encode())
    data.extend(f"trailer\n<< /Size {len(objects)+1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode())
    path.write_bytes(data)


def epub(path, chapters):
    prose = "这段中文材料用于检查较长章节的正文布局。把例证放回原来的叙述中，才能看清问题和解释之间的差别。"
    with ZipFile(path, "w", ZIP_DEFLATED) as archive:
        archive.writestr("mimetype", "application/epub+zip", ZIP_STORED)
        archive.writestr("META-INF/container.xml", '<container><rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')
        items = "".join(f'<item id="c{i}" href="c{i}.xhtml" media-type="application/xhtml+xml"/>' for i in range(chapters))
        order = "".join(f'<itemref idref="c{i}"/>' for i in range(chapters))
        archive.writestr("book.opf", f"<package version='3.0'><metadata><title>长篇中文测试 EPUB</title></metadata><manifest>{items}</manifest><spine>{order}</spine></package>")
        for i in range(chapters):
            count = 680 if i == 0 else 80
            text = "".join(f"<p>第 {line + 1} 段。{prose}</p>" for line in range(count))
            archive.writestr(f"c{i}.xhtml", f'<html xmlns="http://www.w3.org/1999/xhtml"><body><h1>第 {i + 1} 章</h1>{text}</body></html>')


application = pathlib.Path(os.environ.get("WENJIAN_TEST_MAC_APP", pathlib.Path.cwd() / "交付/问间·Rust.app/Contents/MacOS/WenjianLocal"))
with tempfile.TemporaryDirectory(prefix="wenjian-scale-test-") as temporary:
    base = pathlib.Path(temporary)
    sample = base / "scale.pdf"
    pdf(sample, 400)
    epub(sample.with_suffix(".epub"), 100)
    source = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else pathlib.Path("tests/fixtures/scan.pdf")
    shutil.copyfile(source, base / "scan.pdf")
    if len(sys.argv) > 2:
        shutil.copyfile(sys.argv[2], base / "public.epub")
    result = base / "scale-result.json"
    proc = subprocess.run(
        [application, "--smoke-scale", base / "library", sample, result],
        capture_output=True, text=True, timeout=70 + min(int(os.environ.get("WENJIAN_SOAK_SECONDS", 0)), 14_400),
    )
    if proc.stderr:
        print(proc.stderr.strip())
    if proc.returncode or not result.exists():
        raise SystemExit(f"Scale run exited {proc.returncode}")
    data = json.loads(result.read_text())
    print(json.dumps(data, ensure_ascii=False, indent=2))
    if not data["ok"]:
        raise SystemExit(1)
PY
