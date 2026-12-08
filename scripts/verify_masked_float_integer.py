"""Check the exact decoded forms of the original selected AVX-512 declarations."""
from itertools import product
from pathlib import Path
import json
import re
import subprocess
import sys

root = Path(sys.argv[1])
tools, = (root / "cache").glob("*/tool.json")
binary = json.loads(tools.read_text())["executable"]["path"]
register = {128: "x", 256: "y", 512: "z"}
lanes = {
    "ph": [(16, "w", 16), (16, "dq", 32), (16, "qq", 64)],
    "ps": [(32, "dq", 32), (32, "qq", 64)],
    "pd": [(64, "dq", 32), (64, "qq", 64)],
}
expected = set()
for source, mappings in lanes.items():
    for (source_bits, dest, dest_bits), width, sign, truncate in product(
        mappings, (128, 256, 512), ("", "u"), ("", "t")
    ):
        if dest == "dq" and not sign and (source == "ps" and width != 512 or source == "pd" and width == 256):
            continue
        count = width // max(source_bits, dest_bits)
        src = register[max(128, count * source_bits)]
        dst = register[max(128, count * dest_bits)]
        expected.add((f"vcvt{truncate}{source}2{sign}{dest}", dst, src, ""))
for source, dest, ctl in (
    ("vcvtps2udq", ("z", "z"), "rd-sae"),
    ("vcvttps2udq", ("z", "z"), "sae"),
    ("vcvtph2w", ("z", "z"), "rd-sae"),
    ("vcvttph2w", ("z", "z"), "sae"),
):
    expected.add((source, *dest, ctl))

instruction = re.compile(
    r"\b(vcvtt?p[shd]2u?(?:dq|qq|w))\s+([xyz])mm0\{k1\},([xyz])mm1,?(?:\{([a-z-]+)\})?\s*$"
)
found = {}
with subprocess.Popen(["objdump", "-d", "-M", "intel", "--no-show-raw-insn", binary],
                      stdout=subprocess.PIPE, text=True) as process:
    for line in process.stdout:
        if match := instruction.search(line):
            key = tuple(item or "" for item in match.groups())
            if key in expected:
                found[key] = line.strip()
    if process.wait():
        raise ValueError("objdump failed")
(root / "verified-opcodes.txt").write_text("".join(f"{line}\n" for line in sorted(found.values())))
if missing := expected.difference(found):
    raise ValueError(f"missing native masked conversion forms: {sorted(missing)}")
print(f"Verified {len(found)} signed, unsigned, width and rounding forms")
