from pathlib import Path
import json
import re
import subprocess
import sys

out = Path(sys.argv[1])
tools, = (out / "cache").glob("*/tool.json")
app = json.loads(tools.read_text())["executable"]["path"]
want = {(name, f"k2,{width}1,{width}2")
        for width in ("xmm", "ymm", "zmm")
        for name in ("vp2intersectd", "vp2intersectq", "vpshufbitqmb")}
found = set()
with subprocess.Popen(["objdump", "-d", "-M", "intel", "--no-show-raw-insn", app],
                      stdout=subprocess.PIPE, text=True) as process:
    for line in process.stdout:
        if row := re.search(r"\b(vp2intersect[dq]|vpshufbitqmb)\s+(.+?)\s*$", line):
            decoded = (row[1], re.sub(r"\s+", "", row[2]))
            if decoded in want:
                found.add(decoded)
    if process.wait():
        raise ValueError("objdump failed")
(out / "verified-integer-masks.txt").write_text("".join(f"{row}\n" for row in sorted(found)))
if missing := want - found:
    raise ValueError(f"missing integer mask encodings: {sorted(missing)}")
print(f"Verified {len(found)} integer mask forms and their registers")
