#!/usr/bin/env python3
"""Execute the unchanged bit intrinsic fixture, including its misleading fallback."""
import argparse
from hashlib import sha256
import json
from pathlib import Path

import backend
from crate_qualification import Check

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "pa28/tests/spec/intrinsic-declarations/contract.json"
OBSERVER = r"""#include <stdint.h>
#include <stdio.h>
extern uint32_t answer(void);
int OBSERVER_ENTRY(void) {
    printf("%u\n", (unsigned)answer());
    return 0;
}
"""


def qualify(args):
    case, = (case for case in json.loads(FIXTURE.read_text())["cases"]
             if case["name"] == "execution-runtime")
    source = ROOT / case["path"]
    if sha256(source.read_bytes()).hexdigest() != case["sha256"]:
        raise ValueError("retained intrinsic source changed")
    check = Check(args.app, args.out)
    seed = check.folder / "seed.o"
    check.run("seed", [args.rustc, "--edition=2024", "--crate-type=lib", "--emit=obj",
                       source, "-o", seed], environment={"RUSTC_BOOTSTRAP": "1"})
    lowir = check.folder / "candidate.lowir"
    check.run("candidate", [args.app, "--emit-lowir", "--crate-type=bin", "--cap-lints=allow",
                            "--source-core", "probe@intrinsic_headers", "--crate-name", "probe",
                            "--crate-disambiguator", "intrinsic_headers", source, "-o", lowir])
    compiled = check.folder / "candidate.o"
    backend.build_object(lowir, compiled)
    c = check.folder / "observer.c"
    c.write_text(OBSERVER)
    for name, unit, entry, wrap in (
        ("seed", seed, "main", []),
        ("candidate", compiled, "__wrap_main", ["-Wl,--wrap=main"]),
    ):
        observer = check.folder / f"{name}-observer.o"
        program = check.folder / f"{name}-program"
        check.run(f"{name}-cc", ["cc", "-c", f"-DOBSERVER_ENTRY={entry}", c, "-o", observer])
        check.run(f"{name}-link", ["cc", *wrap, observer, unit, "-lm", "-o", program])
        output = check.run(f"{name}-run", [program])
        if output.stdout != b"3\n" or output.stderr:
            raise ValueError(f"{name} evaluated ctpop(7) as {output.stdout!r}; expected 3")
    print("PASS: original runtime intrinsic returns 3, not the authored fallback value 7")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rustc", type=Path, required=True)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    qualify(parser.parse_args())


if __name__ == "__main__":
    main()
