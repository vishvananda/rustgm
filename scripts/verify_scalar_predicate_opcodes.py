from pathlib import Path
import json
import re
import subprocess
import sys

out = Path(sys.argv[1])
tools, = (out / "cache").glob("*/tool.json")
program = json.loads(tools.read_text())["executable"]["path"]
found = set()
sample = re.compile(r"\s(vcmp\w*(ss|sd|sh))\s+k2,\s*xmm0,\s*xmm1(?P<tail>.*)$")
with subprocess.Popen(
    ["objdump", "-d", "-M", "intel", "--no-show-raw-insn", program],
    stdout=subprocess.PIPE, text=True,
) as decoded:
    for line in decoded.stdout:
        if hit := sample.search(line):
            found.add((hit[2], "sae" in hit["tail"]))
    if decoded.wait():
        raise ValueError("objdump failed")
(out / "scalar-predicate-instructions.txt").write_text(repr(sorted(found)) + "\n")
expected = {(lane, sae) for lane in ("ss", "sd", "sh") for sae in (False, True)}
if expected - found:
    raise ValueError(f"missing unmasked comparisons {sorted(expected - found)}")
print("Verified three unmasked scalar comparisons with and without SAE")
