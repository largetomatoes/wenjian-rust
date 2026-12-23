"""Instrument the original and replacement APK through Android's visible controls.

Only for the empty, disposable emulator created by android-upgrade.sh.
The APK does not need debugging enabled or access to a private data directory.
"""
from pathlib import Path
import os
import re
import subprocess
import sys
import time
import xml.etree.ElementTree as ET

PACKAGE = "com.wenjian.rust.mobile"
BOOK = "WenjianMigration"
DRAFT = "WenjianBoardDraft"
CARD = "WenjianCard01"
OLD_BOOK = Path(os.environ.get("RUNNER_TEMP", ".")) / "wj-book-ready"
SERIAL = "emulator-5580"


def adb(*args):
    return subprocess.check_output(["adb", "-s", SERIAL, *args], timeout=20)


def bounds(node):
    coords = list(map(int, re.findall(r"-?\d+", node.get("bounds", ""))))
    if len(coords) == 4:
        x, y, right, bottom = coords
        if right > x and bottom > y and min(x, y) >= 0:
            return (x + right) // 2, (y + bottom) // 2
    return None


def locate(root, labels, picker=False):
    fields = []
    for node in root.iter("node"):
        package = node.get("package", "")
        if (package not in ("com.google.android.documentsui", "com.android.documentsui")
                if picker else package != PACKAGE):
            continue
        if node.get("enabled") == "false":
            continue
        values = [node.get("text", ""), node.get("content-desc", "")]
        if any(label in value for value in values for label in labels) and bounds(node):
            return bounds(node)
        if not picker and node.get("class") == "android.widget.EditText" and bounds(node):
            x, y, right, bottom = map(int, re.findall(r"-?\d+",node.get("bounds")))
            fields.append((bottom - y, y, bounds(node)))
    # WebView on API 35 does not always expose HTML placeholder text.
    # The quote is the first multiline field in the old card dialog.
    # The board body is the tallest editor in the reading workspace.
    if fields and "原话" in labels and locate(root, ("卡片类型",)):
        return min(fields, key=lambda item:item[1])[2]
    if fields and "笔记板正文" in labels and locate(root, ("收起笔记板","笔记板","保存")):
        return max(fields, key=lambda item:item[0])[2]


def describe(root):
    rows = [f"{n.get('package')}: {n.get('text') or n.get('content-desc')} {n.get('bounds')}"
            for n in root.iter("node") if n.get("text") or n.get("content-desc") or n.get("class")=="android.widget.EditText"]
    print("Emulator controls", [row[:115] for row in rows[:25]], flush=True)


def launcher(tree=None):
    if tree is None:
        tree=ET.parse("screen.xml").getroot()
    nodes=list(tree.iter("node"))
    if not any("Pixel Launcher isn" in n.get("text","") for n in nodes):
        return False
    for n in nodes:
        if n.get("package")=="android" and n.get("text")=="Wait" and bounds(n):
            x,y=bounds(n)
            print("Waiting for the emulator launcher",flush=True)
            adb("shell","input","tap",str(x),str(y))
            time.sleep(4)
            return True
    raise RuntimeError("Pixel Launcher did not finish starting")


def find(*labels, picker=False, optional=False, tries=8):
    for tick in range(tries):
        try:
            result = adb("shell", "uiautomator", "dump", "/sdcard/wj-ui.xml")
            if b"dumped" not in result.lower():
                time.sleep(.6)
                continue
            doc = ET.fromstring(adb("exec-out", "cat", "/sdcard/wj-ui.xml"))
            if launcher(doc):
                continue
            point = locate(doc, labels, picker)
            if point:
                return point
            if tick in (1,tries-1):
                describe(doc)
        except (ET.ParseError, subprocess.CalledProcessError, subprocess.TimeoutExpired):
            pass
        time.sleep(.5)
    if not optional:
        raise RuntimeError(f"Missing {labels} in emulator UI")


def tap(*labels, picker=False):
    x, y = find(*labels, picker=picker)
    print("Tapping",labels,x,y,flush=True)
    adb("shell", "input", "tap", str(x), str(y))
    time.sleep(.7)


def seed():
    tap("卡片集")
    tap("+ 卡片")
    tap("原话")
    adb("shell", "input", "text", CARD)
    find(CARD)
    if not find("保存", optional=True, tries=1) and b"mInputShown=true" in adb("shell", "dumpsys", "input_method"):
        adb("shell", "input", "keyevent", "KEYCODE_BACK")
        time.sleep(.8)
    if not find("保存", optional=True, tries=1):
        adb("shell", "input", "swipe", "825","1470","825","650","300")
    tap("保存")
    find(CARD)
    print("PASS 0.1 sample card stored",flush=True)
    if import_pdf(old=True):
        write_board()
        OLD_BOOK.touch()


def import_pdf(old=False):
    filename = f"/sdcard/Download/{BOOK}.pdf"
    adb("push", str(Path(__file__).parent / "fixtures" / "reading.pdf"), filename)
    adb("shell", "am", "broadcast", "-a", "android.intent.action.MEDIA_SCANNER_SCAN_FILE",
        "-d", "file://" + filename)
    tap("书库")
    tap("导入书籍")
    if not find(BOOK, picker=True, optional=True, tries=3):
        tap("Show roots", "Open navigation drawer", "显示根目录", picker=True)
        tap("Downloads", "下载", picker=True)
    tap(BOOK, picker=True)
    if not find("写笔记", optional=True, tries=2):
        if find("OPEN","Open file","打开",picker=True,optional=True,tries=1):
            tap("OPEN","Open file","打开",picker=True)
        elif find(BOOK,picker=True,optional=True,tries=1):
            tap(BOOK,picker=True)
    if old and find("Permission denied (os error 13)", optional=True, tries=1):
        print("REPRODUCED v0.1 book storage permission error, retrying same PDF on v0.2", flush=True)
        return False
    find("写笔记")
    return True


def write_board():
    tap("写笔记")
    tap("笔记板正文", "在这里写下自己的思考")
    adb("shell", "input", "text", DRAFT)
    find(DRAFT)
    time.sleep(3)  # Allow the draft timer to commit before force-stop.
    print("PASS Android imported the PDF and entered a draft", flush=True)


def upgraded():
    if os.environ.get("WJ_SEED_FAILED") != "yes":
        tap("卡片集")
        find(CARD)
        print("PASS 0.2 preserved the 0.1 card",flush=True)
    if OLD_BOOK.exists():
        reopen()
    else:
        import_pdf()
        write_board()


def reopen():
    tap("书库")
    if not find("写笔记", optional=True, tries=2):
        tap(BOOK, "PDF")
    tap("写笔记")
    find(DRAFT)
    print("PASS Android 0.2 reopened the PDF with its original board text", flush=True)


if __name__ == "__main__":
    if os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("ANDROID_SERIAL") != SERIAL:
        sys.exit("Only the isolated Android upgrade CI job can run this test")
    if adb("shell", "getprop", "ro.kernel.qemu").strip() != b"1":
        sys.exit("Not an Android emulator")
    {"seed":seed, "upgraded":upgraded, "reopen":reopen, "launcher":launcher}[sys.argv[1]]()
