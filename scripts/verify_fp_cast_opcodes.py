from pathlib import Path
import json
import re
import subprocess
import sys

out = Path(sys.argv[1])
tools, = (out / "cache").glob("*/tool.json")
app = json.loads(tools.read_text())["executable"]["path"]
wanted = set()
for op, pairs in {
    "vcvtpd2ps": ("xx","yz"),
    "vcvtps2pd": ("zy",),
    "vcvtpd2ph": ("xx","xy","xz"),
    "vcvtph2pd": ("xx","yx","zx"),
    "vcvtps2phx": ("xx","xy","yz"),
    "vcvtph2psx": ("xx","yx","zy"),
}.items():
    for dest, source in pairs:
        wanted.add((op, f"{dest}mm0{{k1}},{source}mm1"))
for name in ("vcvtsd2ss", "vcvtss2sd", "vcvtsd2sh", "vcvtsh2sd", "vcvtss2sh", "vcvtsh2ss"):
    wanted.add((name, "xmm0{k1},xmm2,xmm1"))
for name in ("vcvtsd2ss", "vcvtss2sh"):
    wanted.add((name, "xmm0{k1},xmm2,xmm1{ru-sae}"))
wanted.update({
    ("vcvtph2ps","zmm0{k1},ymm1{sae}"),
    ("vcvtps2ph","xmm0{k1},xmm1,0x4"),
    ("vcvtps2ph","xmm0{k1},ymm1,0x4"),
    ("vcvtps2ph","ymm0{k1},zmm1{sae},0x4"),
    ("vcvtps2ph","xmm0,xmm1,0x2"),
    ("vcvtps2ph","xmm0,ymm1,0x1"),
})
pattern = re.compile(r"\b(vcvt[a-z0-9]+)\s+(.+?)\s*$")
found = set()
with subprocess.Popen(["objdump", "-d", "-M", "intel", "--no-show-raw-insn", app],
                      stdout=subprocess.PIPE, text=True) as process:
    for line in process.stdout:
        if match := pattern.search(line):
            name, operands = match.groups()
            operands = operands.replace(" ", "").replace(",{", "{")
            if operands.endswith(",0x4{sae}"):
                operands = operands.removesuffix(",0x4{sae}") + "{sae},0x4"
            row = (name, operands)
            if row in wanted:
                found.add(row)
    if process.wait():
        raise ValueError("objdump failed")
(out / "verified-opcodes.txt").write_text("".join(f"{op} {args}\n" for op, args in sorted(found)))
if missing := wanted - found:
    raise ValueError(f"missing floating conversion encodings: {sorted(missing)}")
print(f"Verified {len(found)} floating conversion instruction forms")
