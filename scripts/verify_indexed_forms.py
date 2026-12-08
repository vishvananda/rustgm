"""Check native EVEX indexed memory register widths with binutils."""
import json
import re
import subprocess
import sys
from pathlib import Path

out = Path(sys.argv[1])
tool, = (out / "cache").glob("*/tool.json")
binary = json.loads(tool.read_text())["executable"]["path"]
listing = subprocess.check_output(["objdump", "-d", "-M", "intel", binary], text=True)
pattern = re.compile(r"\b(vp?(?:gather|scatter)[a-z]+)\s+([^\n]+)")
instructions = pattern.findall(listing)
forms = []
register = {128: "xmm", 256: "ymm", 512: "zmm"}
for width in register:
    for indices in (32, 64):
        index_name, scale = ("d", 1) if indices == 32 else ("q", 2)
        for lane, prefix, suffix in ((32, "vp", "d"), (64, "vp", "q"),
                                     (32, "v", "ps"), (64, "v", "pd")):
            count = width // max(lane, indices)
            data_reg = register[max(128, count * lane)] + "0"
            index_reg = register[max(128, count * indices)] + "1"
            factor = scale if lane == 32 else scale * 4
            for operation in ("gather", "scatter"):
                mnemonic = f"{prefix}{operation}{index_name}{suffix}"
                # Require the masked data or memory operand, not a matching
                # mnemonic from incidental standard-library code.
                mask = data_reg + "{k1}" if operation == "gather" else "]{k1}"
                address = f"[rax+{index_reg}"
                upper = [line for op, line in instructions if op == mnemonic
                         and mask in line and data_reg in line and address in line
                         and (f"{address}*{factor}]" in line or
                              (factor == 1 and f"{address}]" in line))]
                if not upper:
                    raise ValueError(f"missing {width}-bit form of {mnemonic} {data_reg}, {index_reg} * {factor}")
                forms.append(f"{width}: {mnemonic} {upper[0]}")
(out / "masked-indexed-forms.txt").write_text("\n".join(forms) + "\n")
print(f"Verified {len(forms)} native masked indexed memory forms")
