from itertools import product
from pathlib import Path
import json
import re
import subprocess
import sys

out = Path(sys.argv[1])
tools, = (out / "cache").glob("*/tool.json")
app = json.loads(tools.read_text())["executable"]["path"]
wanted = set()
for op, width in product(("vpconflictd", "vpconflictq"), "xyz"):
    wanted.add((op, f"{width}mm0,{width}mm1"))
for op in ("vpsllw", "vpslld", "vpsllq", "vpsrlw", "vpsrld", "vpsrlq", "vpsraw", "vpsrad"):
    wanted.add((op, "zmm0,zmm2,xmm1"))
for width in "xyz":
    wanted.add(("vpsraq", f"{width}mm0,{width}mm2,xmm1"))
for op, widths in {
    "vpermb": "xyz", "vpermw": "xyz", "vpermd": "z", "vpermq": "yz",
    "vpermps": "z", "vpermpd": "yz", "vpermilps": "z", "vpermilpd": "z",
    "vpmaddwd": "z", "vpmaddubsw": "z", "vpmulhrsw": "z", "vpsadbw": "z",
    "vpshufb": "z", "vpmultishiftqb": "xyz", "vpmadd52luq": "xyz",
    "vpmadd52huq": "xyz", "vdbpsadbw": "xyz",
}.items():
    for width in widths:
        arguments = f"{width}mm0,{width}mm2,{width}mm1"
        if op == "vdbpsadbw":
            arguments += ",0x72"
        wanted.add((op, arguments))
if len(wanted) != 48:
    raise ValueError(f"incomplete declared opcode check: {len(wanted)}")

pattern = re.compile(r"\b(v[a-z0-9]+)\s+(.+?)\s*$")
found = set()
with subprocess.Popen(["objdump", "-d", "-M", "intel", "--no-show-raw-insn", app],
                      stdout=subprocess.PIPE, text=True) as process:
    for line in process.stdout:
        if match := pattern.search(line):
            name, operands = match.groups()
            row = (name, operands.replace(" ", ""))
            if row in wanted:
                found.add(row)
    if process.wait():
        raise ValueError("objdump failed")
(out / "verified-opcodes.txt").write_text("".join(f"{op} {args}\n" for op, args in sorted(found)))
if missing := wanted - found:
    raise ValueError(f"missing EVEX integer encodings: {sorted(missing)}")
print(f"Verified {len(found)} EVEX integer forms")
