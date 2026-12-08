from pathlib import Path
import json
import re
import subprocess
import sys

out = Path(sys.argv[1])
tools, = (out / "cache").glob("*/tool.json")
app = json.loads(tools.read_text())["executable"]["path"]
lengths = ("xmm", "ymm", "zmm")
want = {f"{mnemonic}{width}0,{width}1,{width}2"
        for mnemonic in ("vcvtne2ps2bf16", "vdpbf16ps") for width in lengths}
want.update(("vcvtneps2bf16xmm0{k1},xmm1", "vcvtneps2bf16xmm0,ymm1",
             "vcvtneps2bf16ymm0,zmm1"))
found = set()
with subprocess.Popen(["objdump", "-d", "-M", "intel", "--no-show-raw-insn", app],
                      stdout=subprocess.PIPE, text=True) as process:
    for line in process.stdout:
        if row := re.search(r"\b(v(?:cvtne2?ps2bf16|dpbf16ps))\s+(.+?)\s*$", line):
            text = row[1] + re.sub(r"\s+", "", row[2])
            if text in want:
                found.add(text)
    if process.wait():
        raise ValueError("objdump failed")
(out / "verified-bfloat.txt").write_text("".join(f"{row}\n" for row in sorted(found)))
if missing := want - found:
    raise ValueError(f"missing BF16 encodings: {sorted(missing)}")
print(f"Verified {len(found)} BF16 forms and their registers")
