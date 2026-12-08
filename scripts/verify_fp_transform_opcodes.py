from itertools import product
from pathlib import Path
import json
import re
import subprocess
import sys

root = Path(sys.argv[1])
tools, = (root / "cache").glob("*/tool.json")
binary = json.loads(tools.read_text())["executable"]["path"]
names = ("getexp", "getmant", "rndscale", "reduce", "scalef", "range", "rcp", "rsqrt")
expected = set()
for op, fp, width in product(names, "sdh", ("x", "y", "z", "scalar")):
    if fp == "h" and op == "range":
        continue
    approx = op in ("rcp", "rsqrt")
    name = "v" + op + ("14" if approx and fp != "h" else "")
    scalar = width == "scalar"
    name += ("s" if scalar else "p") + fp
    if scalar:
        width = "x"
    operands = f"{width}mm0{{k1}},"
    if scalar or op in ("range", "scalef"):
        operands += f"{width}mm2,"
    operands += f"{width}mm1"
    if op in ("getmant", "rndscale", "reduce", "range"):
        operands += ",0x1" if op == "range" else ",0x0"
    expected.add((name, operands))
expected.update({
    ("vgetmantph", "xmm0{k1},xmm1,0x6"),
    ("vgetexpss", "xmm0{k1},xmm2,xmm1{sae}"),
    ("vscalefph", "zmm0{k1},zmm2,zmm1{rd-sae}"),
})
prefix = re.compile(r"\b(v(?:getexp|getmant|rndscale|reduce|scalef|range|rcp(?:14)?|rsqrt(?:14)?)[ps][sdh])\s+(.+?)\s*$")
found = set()
with subprocess.Popen(["objdump", "-d", "-M", "intel", "--no-show-raw-insn", binary],
                      stdout=subprocess.PIPE, text=True) as process:
    for line in process.stdout:
        if match := prefix.search(line):
            name, operands = match.groups()
            key = (name, operands.replace(",{", "{").replace(" ", ""))
            if key in expected:
                found.add(key)
    if process.wait():
        raise ValueError("objdump failed")
(root/"verified-opcodes.txt").write_text("".join(f"{name} {op}\n" for name, op in sorted(found)))
if missing := expected.difference(found):
    raise ValueError(f"missing decoded native transforms: {sorted(missing)}")
print(f"Verified {len(found)} masked FP instructions with their scalar and packed registers")
