from pathlib import Path
import json
import re
import subprocess
import sys

out = Path(sys.argv[1])
tools, = (out / "cache").glob("*/tool.json")
app = json.loads(tools.read_text())["executable"]["path"]
wanted = set()
for suffix in ("ps", "pd", "ss", "sd"):
    scalar = suffix.startswith("s")
    for width in (("xmm",) if scalar else ("xmm", "ymm", "zmm")):
        for zero in (False, True):
            sae = width == "zmm" or (scalar and not zero)
            wanted.add((f"vfixupimm{suffix}", width, width, zero, sae))
for suffix in ("qq2ps", "uqq2ps", "dq2ph", "udq2ph", "qq2ph", "uqq2ph"):
    for width in (("xmm", "ymm") if suffix in ("qq2ph", "uqq2ph") else ("xmm",)):
        wanted.add((f"vcvt{suffix}", "xmm", width, False, False))
pattern = re.compile(r"\b((?:vfixupimm|vcvt)[a-z0-9]+)\s+(.+?)\s*$")
found = set()
with subprocess.Popen(["objdump", "-d", "-M", "intel", "--no-show-raw-insn", app],
                      stdout=subprocess.PIPE, text=True) as process:
    for line in process.stdout:
        if match := pattern.search(line):
            name, operands = match.groups()
            operands = operands.replace(" ", "")
            result = re.match(r"([xyz]mm)0\{k1\}", operands)
            fixup = name.startswith("vfixupimm")
            source = re.search(r",([xyz]mm)" + ("2" if fixup else "1"), operands)
            if not result or not source or (fixup and not operands.endswith(",0x0")):
                continue
            row = (name, result[1], source[1], "{z}" in operands, "{sae}" in operands)
            if row in wanted:
                found.add(row)
    if process.wait():
        raise ValueError("objdump failed")
(out / "verified-floating-fixup-opcodes.txt").write_text(
    "".join(f"{row}\n" for row in sorted(found)))
if len(wanted) != 24 or (missing := wanted - found):
    raise ValueError(f"missing floating fixup or narrow conversion encodings: {sorted(wanted - found)}")
print(f"Verified {len(found)} floating fixup and narrow conversion instruction forms")
