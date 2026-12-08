from itertools import product
from pathlib import Path
import json
import re
import subprocess
import sys

root = Path(sys.argv[1])
tools, = (root / "cache").glob("*/tool.json")
binary = json.loads(tools.read_text())["executable"]["path"]
expected = set()
for op, lane, scalar in product(("add", "sub", "mul", "div", "min", "max", "sqrt"), "sdh", (False, True)):
    widths = ("x",) if scalar else (("x", "y", "z") if lane == "h" and op in ("min", "max") else ("z",))
    for width in widths:
        name = "v" + op + ("s" if scalar else "p") + lane
        operands = f"{width}mm0" + ("{k1}" if scalar else "") + ","
        if scalar or op != "sqrt":
            operands += f"{width}mm2,"
        expected.add((name, operands + f"{width}mm1"))
expected.update({
    ("vaddss", "xmm0{k1},xmm2,xmm1{ru-sae}"),
    ("vgetexpss", "xmm0{k1},xmm2,xmm1{sae}"),
    ("vgetexpsd", "xmm0{k1},xmm2,xmm1{sae}"),
})
prefix = re.compile(r"\b(v(?:add|sub|mul|div|min|max|sqrt|getexp)[ps][sdh])\s+(.+?)\s*$")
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
    raise ValueError(f"missing decoded arithmetic forms: {sorted(missing)}")
print(f"Verified {len(found)} rounded native forms, including both original scalar GETEXP SAE wrappers")
