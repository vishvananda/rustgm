"""Observe the frontend classifier on x86 LLVM declarations in the pinned source."""
from collections import Counter, defaultdict
from pathlib import Path
import hashlib
import json
import re
import sys


def prepare(library, out):
    arch = library / "stdarch/crates/core_arch/src"
    inventory = defaultdict(set)
    inputs = {}
    for directory in ["x86", "x86_64"]:
        for path in sorted((arch / directory).rglob("*.rs")):
            rel = path.relative_to(library).as_posix()
            text = path.read_bytes()
            names = re.findall(rb'link_name\s*=\s*"(llvm\.x86\.[^"\n]+)"', text)
            if names:
                inputs[rel] = hashlib.sha256(text).hexdigest()
            for name in names:
                inventory[name.decode()].add(rel)
    if not inventory:
        raise ValueError("no declared x86 LLVM symbols in pinned source")
    (out / "symbols.txt").write_text("\n".join(sorted(inventory)) + "\n")
    (out / "sources.json").write_text(json.dumps({
        "sha256": inputs, "declarations": {k: sorted(v) for k, v in inventory.items()},
    }, indent=2) + "\n")
    source = Path("dev/src/support/llvm_symbols.rs").read_text()
    start = source.index("#[derive(")
    end = source.index("#[derive(Default)]\npub(crate) struct Catalog")
    driver = r'''
fn main() -> std::io::Result<()> {
    use std::io::{self, BufRead, Write};
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let name = line?;
        let covered = Intrinsic::named(&name).is_some_and(|item| item.operation != Operation::Unsupported);
        writeln!(out, "{}\t{}", if covered { "recognized" } else { "unsupported" }, name)?;
    }
    Ok(())
}
'''
    (out / "classifier.rs").write_text(source[start:end] + driver)


def summarize(out):
    inventory = json.loads((out / "sources.json").read_text())["declarations"]
    rows = [line.split("\t") for line in (out / "classified.tsv").read_text().splitlines()]
    if sorted(inventory) != [name for _, name in rows]:
        raise ValueError("classifier did not inspect the declared inventory")
    counts = Counter(kind for kind, _ in rows)
    families = Counter(name.removeprefix("llvm.x86.").partition(".")[0]
                       for kind, name in rows if kind == "unsupported")
    report = {"scope": "textual x86 and x86_64 link declarations before cfg selection",
              "unique_symbols": dict(counts), "unsupported_by_family": dict(families.most_common())}
    (out / "summary.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report))


action, library, out = sys.argv[1:]
if action == "prepare":
    prepare(Path(library), Path(out))
elif action == "summarize":
    summarize(Path(out))
else:
    raise ValueError(action)
