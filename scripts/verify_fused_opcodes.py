from itertools import product
from pathlib import Path
import json
import re
import subprocess
import sys

out = Path(sys.argv[1])
tools, = (out/"cache").glob("*/tool.json")
app = json.loads(tools.read_text())["executable"]["path"]
wanted = set()
for lane in "sdh":
    wanted.add((f"vfmadd231s{lane}", "xmm0,xmm2,xmm1"))
    wanted.add((f"vfmadd231p{lane}", "zmm0,zmm2,zmm1"))
    wanted.add((f"vfmaddsub231p{lane}", "zmm0,zmm2,zmm1"))
for prefix, width in product(("vfmul","vfcmul","vfmadd","vfcmadd"), ("x","y","z","scalar")):
    suffix = "csh" if width == "scalar" else "cph"
    width = "x" if width == "scalar" else width
    wanted.add((prefix+suffix, f"{width}mm0{{k1}},{width}mm2,{width}mm1"))
    if prefix.endswith("add"):
        wanted.add((prefix+suffix, f"{width}mm0{{k1}}{{z}},{width}mm2,{width}mm1"))
wanted.update({
    ("vfmadd231ss", "xmm0,xmm2,xmm1{rn-sae}"),
    ("vfmaddcsh", "xmm0{k1}{z},xmm2,xmm1{rn-sae}"),
})
prefix = re.compile(r"\b(v(?:fcmul|fmul|fcmadd|fmaddsub|fmadd)(?:231[ps]|c[ps])[sdh])\s+(.+?)\s*$")
found = set()
with subprocess.Popen(["objdump","-d","-M","intel","--no-show-raw-insn",app],
                      stdout=subprocess.PIPE,text=True) as process:
    for line in process.stdout:
        if match := prefix.search(line):
            name,operands = match.groups()
            row=(name,operands.replace(",{","{").replace(" ",""))
            if row in wanted:
                found.add(row)
    if process.wait():
        raise ValueError("objdump failed")
(out/"verified-opcodes.txt").write_text("".join(f"{name} {op}\n" for name,op in sorted(found)))
if missing := wanted - found:
    raise ValueError(f"missing fused or complex native encodings: {sorted(missing)}")
print(f"Verified {len(found)} fused and complex native forms")
