from pathlib import Path
import json
import re
import subprocess
import sys

out = Path(sys.argv[1])
tools, = (out / "cache").glob("*/tool.json")
app = json.loads(tools.read_text())["executable"]["path"]
wanted = set()
for lane in ("ss", "sd", "sh"):
    for sign, mode in (("", "rd"), ("u", "ru")):
        for register in ("eax", "rax"):
            wanted.add((f"vcvt{lane}2{sign}si", f"{register},xmm0{{{mode}-sae}}"))
            wanted.add((f"vcvtt{lane}2{sign}si", f"{register},xmm0{{sae}}"))
            if lane != "sd" or register == "rax":
                wanted.add((f"vcvt{sign}si2{lane}", f"xmm0,xmm1,{register}{{{mode}-sae}}"))
pattern = re.compile(r"\b(vcvt[a-z0-9]+)\s+(.+?)\s*$")
found = set()
with subprocess.Popen(["objdump", "-d", "-M", "intel", "--no-show-raw-insn", app],
                      stdout=subprocess.PIPE, text=True) as process:
    for line in process.stdout:
        if match := pattern.search(line):
            name, operands = match.groups()
            row = (name, operands.replace(" ", "").replace(",{", "{"))
            if row in wanted:
                found.add(row)
    if process.wait():
        raise ValueError("objdump failed")
(out / "verified-gpr-opcodes.txt").write_text("".join(f"{op} {args}\n" for op, args in sorted(found)))
if len(wanted) != 34 or (missing := wanted - found):
    raise ValueError(f"missing scalar GPR conversion encodings: {sorted(wanted - found)}")
print(f"Verified {len(found)} GPR conversion instruction forms")
