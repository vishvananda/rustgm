import json
from pathlib import Path
import re
import subprocess
import sys

out = Path(sys.argv[1])
tool, = (out / "cache").glob("*/tool.json")
binary = json.loads(tool.read_text())["executable"]["path"]
patterns = [r"\bsha1msg1\s", r"\bsha1msg2\s", r"\bsha1nexte\s",
            r"\bsha256msg1\s", r"\bsha256msg2\s", r"\bsha256rnds2\s+xmm1,xmm2"]
patterns.extend(rf"\bsha1rnds4\s+[^\n]+,0x{control:x}\b" for control in range(4))
for prefix, register in [("", "xmm"), ("v", "ymm"), ("v", "zmm")]:
    for stem, immediate in [("gf2p8mulb", ""), ("gf2p8affineqb", ",0xa5"), ("gf2p8affineinvqb", ",0x5a")]:
        operands = f"{register}0,{register}1" + (f",{register}2" if prefix else "")
        patterns.append(rf"\b{prefix}{stem}\s+{operands}{immediate}\b")
needed = {pattern: re.compile(pattern) for pattern in patterns}
matched = {}
with subprocess.Popen(["objdump","-d","-M","intel","--no-show-raw-insn",binary],
                      text=True, stdout=subprocess.PIPE) as process:
    for line in process.stdout:
        for pattern, check in needed.items():
            if check.search(line):
                matched[pattern] = line.strip()
        for pattern in matched:
            needed.pop(pattern, None)
    if process.wait() != 0:
        raise ValueError("objdump failed")
if needed:
    raise ValueError(f"missing native encodings: {list(needed)}")
lines=[matched[pattern] for pattern in patterns]
(out / "verified-opcodes.txt").write_text("\n".join(lines)+"\n")
print(f"Verified {len(lines)} GFNI widths and SHA encodings")
