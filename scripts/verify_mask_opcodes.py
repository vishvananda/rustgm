import json
from pathlib import Path
import re
import subprocess
import sys

out = Path(sys.argv[1])
receipt, = (out / "cache").glob("*/tool.json")
binary = json.loads(receipt.read_text())["executable"]["path"]
plans = []
for packed, scalar, control in [("ps", "ss", "0xd"), ("pd", "sd", "0x8"), ("ph", "sh", "0xd")]:
    for width in ("xmm", "ymm", "zmm"):
        plans.append(rf"vcmpunord{packed}\s+k2\{{k1\}},{width}0,{width}1\s*$")
        plans.append(rf"vfpclass{packed}\s+k2,{width}0,{control}\s*$")
    plans.append(rf"vcmpunord{scalar}\s+k2\{{k1\}},xmm0,xmm1\s*$")
    plans.append(rf"vfpclass{scalar}\s+k2\{{k1\}},xmm0,0x1\s*$")
    for lane, width in [(packed, "zmm"), (scalar, "xmm")]:
        plans.append(rf"vcmpeq_os{lane}\s+k2\{{k1\}},{width}0,{width}1,?\{{sae\}}\s*$")
needed = {pattern: re.compile(pattern) for pattern in plans}
hits = {}
with subprocess.Popen(["objdump", "-d", "-M", "intel", "--no-show-raw-insn", binary],
                      stdout=subprocess.PIPE, text=True) as process:
    for line in process.stdout:
        for pattern in tuple(needed):
            if needed[pattern].search(line):
                hits[pattern] = line.strip()
                del needed[pattern]
    if process.wait():
        raise ValueError("objdump failed")
if needed:
    raise ValueError(f"missing mask-result encodings: {list(needed)}")
(out / "verified-opcodes.txt").write_text("\n".join(hits[pattern] for pattern in plans) + "\n")
print(f"Verified {len(hits)} exact floating-mask instruction forms")
