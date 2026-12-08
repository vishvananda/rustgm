from pathlib import Path
import json
import re
import subprocess
import sys

root = Path(sys.argv[1])
tools, = (root/"cache").glob("*/tool.json")
binary = json.loads(tools.read_text())["executable"]["path"]
need = {}
for letter in ("", "u"):
    for kind, widths in (
        ("dq2ps", [("z", "z")]),
        ("qq2pd", [("x", "x"), ("y", "y"), ("z", "z")]),
        ("qq2ps", [("x", "y"), ("y", "z")]),
        ("w2ph", [("x", "x"), ("y", "y"), ("z", "z")]),
        ("dq2ph", [("x", "y"), ("y", "z")]),
        ("qq2ph", [("x", "z")]),
    ):
        for dest, source in widths:
            name = f"vcvt{letter}{kind} {dest}mm0,{source}mm1"
            need[name] = rf"\bvcvt{letter}{kind}\s+{dest}mm0,{source}mm1\s*$"
for kind, dest, rounding in (
    ("qq2pd", "z", "rd"), ("qq2ps", "y", "ru"), ("dq2ps", "z", "rz"),
    ("w2ph", "z", "rd"), ("dq2ph", "y", "ru"), ("qq2ph", "x", "rz"),
):
    name = f"vcvtu{kind} {dest}mm0,zmm1 {rounding}-sae"
    need[name] = rf"\bvcvtu{kind}\s+{dest}mm0,zmm1,?\{{{rounding}-sae\}}\s*$"
pending = {name: re.compile(pattern) for name, pattern in need.items()}
found = {}
with subprocess.Popen(["objdump", "-d", "-M", "intel", "--no-show-raw-insn", binary],
                      stdout=subprocess.PIPE, text=True) as process:
    for line in process.stdout:
        for name in tuple(pending):
            if pending[name].search(line):
                found[name] = line.strip()
                del pending[name]
    if process.wait():
        raise ValueError("objdump failed")
(root/"verified-opcodes.txt").write_text("".join(f"{line}\n" for line in found.values()))
if pending:
    raise ValueError(f"missing native conversion forms: {list(pending)}")
print(f"Verified {len(found)} signed, unsigned, width and rounding forms")
