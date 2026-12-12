#!/usr/bin/env python3
"""Check private helper visibility and link two clients of the same published generic."""
import argparse
from pathlib import Path
import re
import subprocess
import tempfile

import backend
from course import ROOT, case_environment, load_cases, run_case
from crate_graph import candidate_graph


def emit(stage, case, app, directory, graph=None):
    source, (output, diagnostics, status) = run_case(
        ROOT, stage, "--emit-lowir", case, [str(app)], 30, graph=graph)
    if status != b"0\n" or diagnostics or not output:
        raise ValueError(f"{source}: expected clean LowIR emission, got {status!r} {diagnostics!r}")
    result = directory / source.with_suffix(".lowir").name
    result.write_bytes(output)
    return result


def check_helpers(app, directory):
    _, cases = load_cases(ROOT, "pa26", unit="iteration-kernel")
    tools = backend.load_tools(("cppgm",))
    for name in ("mutable-slice", "mutable-array"):
        path = f"tests/spec/iteration/mutable-collections/{name}.rs"
        case = next(c for c in cases if c["path"] == path)
        unit = emit("pa26", case, app, directory)
        if b"function @rg.intrinsic.read.t0(" not in unit.read_bytes():
            raise ValueError(f"{path}: expected a reified read helper")
        obj = unit.with_suffix(".o")
        backend.emit_object(unit, obj, tools)
        symbols = subprocess.check_output(["nm", "-g", "--defined-only", obj], timeout=15)
        if b"rg.intrinsic." in symbols:
            raise ValueError(f"{path}: an intrinsic helper is externally visible")


def check_clients(app, directory):
    _, cases = load_cases(ROOT, "pa31", unit="source-declarations")
    clients = {Path(c["path"]).stem: c for c in cases
               if c["path"].startswith("tests/grading/transport/instance-linkage/")}
    left, right = clients["left"], clients["right"]
    if any(left[key] != right[key] for key in ("crates", "source_client", "externs")):
        raise ValueError("the two clients must import one provider with the same bindings")
    graph = candidate_graph(ROOT, "pa31", left, [str(app)], directory, 30, case_environment(left))
    units = [emit("pa31", case, app, directory, graph) for case in (left, right)]
    driver = directory / "driver.o"
    subprocess.run(["cc", "-std=c11", "-DBOTH_CLIENTS", "-c", ROOT / "pa31" / left["native"]["driver"],
                    "-o", driver], check=True, timeout=15)
    program = directory / "observe"
    backend.build_many([*graph.units, *units], program, native_objects=[driver])
    symbols = subprocess.check_output(["nm", "-g", "--defined-only", program], timeout=15)
    if re.search(rb" rgc\$\S+\.i\d+$", symbols, re.M):
        raise ValueError("a transported specialization is externally visible")
    subprocess.run([program], check=True, timeout=15)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir=ROOT / "obj", prefix="instance-linkage-") as scratch:
        check_helpers(args.app.resolve(), Path(scratch))
        check_clients(args.app.resolve(), Path(scratch))
    print("PASS: private read helpers and two independent clients of one provider")


if __name__ == "__main__":
    main()
