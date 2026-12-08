import json
from pathlib import Path
import re
import subprocess
import sys

out = Path(sys.argv[1])
tools, = (out / "cache").glob("*/tool.json")
program = json.loads(tools.read_text())["executable"]["path"]
flush = re.compile(r"\bclflush(?:opt)?\s+BYTE PTR")
instructions = []
with subprocess.Popen(["objdump", "-d", "-M", "intel", program],
                      stdout=subprocess.PIPE, text=True) as decoded:
    for line in decoded.stdout:
        if flush.search(line):
            instructions.append(line.strip())
    if decoded.wait():
        raise ValueError("objdump failed")
if not (any(re.search(r"\b0f ae\b.*\bclflush\s", line) for line in instructions)
        and any(re.search(r"\b66 (?:4[0-9a-f] )?0f ae\b.*\bclflushopt\s", line) for line in instructions)):
    raise ValueError(f"classic and optimized cache-line flush bytes were not emitted: {instructions}")
(out / "flush-instructions.txt").write_text("\n".join(instructions) + "\n")
print("Verified distinct classic and optimized cache-line flush encodings")
