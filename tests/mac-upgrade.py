"""Pass two unzipped, verified .app paths. Test only temporary sample data."""
import json, pathlib, subprocess, sys, tempfile
from pathlib import Path

previous, candidate = [Path(p).resolve()/"Contents/MacOS/WenjianLocal" for p in sys.argv[1:]]
fixture = Path(__file__).resolve().parent / "fixtures"
with tempfile.TemporaryDirectory(prefix="wenjian-upgrade-") as directory:
    home = pathlib.Path(directory)
    for mode, source, restored, fmt in [
        ("", "profile", "restored", "pdf"),
        ("-epub", "epub", "epub-restored", "epub"),
        ("-questions", "questions", "questions-restored", "pdf"),
        ("-cards", "cards", "cards-restored", "pdf"),
        ("-cross", "cross", "cross-restored", "pdf"),
    ]:
        for binary, action, name in [(previous,"--smoke"+mode,source),
                                     (candidate,"--smoke"+mode+"-reopen",restored)]:
            result = home/(action+".json")
            subprocess.run([binary,action,home/name,fixture/("reading."+fmt),result],
                           check=True,timeout=60,capture_output=True)
            outcome = json.loads(result.read_text())
            if not outcome["ok"]:
                raise SystemExit(outcome)
            print("PASS",action,len(outcome["checks"]),flush=True)
