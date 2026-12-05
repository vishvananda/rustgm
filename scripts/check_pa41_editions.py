#!/usr/bin/env python3
"""Compare mixed-edition execution over the original hosted standard library."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys

from course import ROOT, case_edition, check_relative_path
import host_tools


def manifest():
    tests = (ROOT / "pa41/tests").resolve()
    plan = json.loads((tests / "hosted-editions.json").read_text())
    if (plan["schema"], plan["target"], plan["panic_strategy"]) != (
            1, "x86_64-unknown-linux-gnu", "abort"):
        raise ValueError("unrecognized PA41 hosted profile")
    fixtures = {}
    for name, expected in plan["sources"].items():
        check_relative_path(name, "pa41")
        source = tests / name
        if (not source.resolve().is_relative_to(tests) or not source.is_file()
                or hashlib.sha256(source.read_bytes()).hexdigest() != expected):
            raise ValueError(f"hosted edition input changed: {name}")
        fixtures[name] = source
    guests = plan["guests"]
    names = [guest["name"] for guest in guests]
    editions = {case_edition(guest, "pa41") for guest in guests}
    if (names[-1:] != ["app"] or len(set(names)) != len(names)
            or editions != {"2015", "2018", "2021", "2024"}
            or any(not name.isascii() or not name.isidentifier() for name in names)):
        raise ValueError("the hosted graph must cover all four editions and end with app")
    for guest in guests:
        if guest["source"] not in fixtures:
            raise ValueError(f"guest source is absent: {guest['source']}")
    return plan, fixtures


def command(arguments, folder, name, timeout):
    result = subprocess.run(arguments, capture_output=True, timeout=timeout)
    (folder / f"{name}.stdout").write_bytes(result.stdout)
    (folder / f"{name}.stderr").write_bytes(result.stderr)
    return result


def rustc_oracle(plan, fixtures, folder):
    externs = []
    for guest in plan["guests"]:
        name, edition = guest["name"], guest["edition"]
        source = fixtures[guest["source"]]
        application = name == "app"
        target = folder / ("oracle" if application else f"lib{name}.rlib")
        arguments = ["rustc", f"--edition={edition}", "--crate-name", name,
                     "--target", plan["target"], f'-Cpanic={plan["panic_strategy"]}',
                     str(source), "-o", str(target)]
        arguments.extend(externs if application else ["--crate-type=rlib"])
        result = command(arguments, folder, f"rustc-{name}", 30)
        if result.returncode:
            raise ValueError(f"rustc guest {name} exited {result.returncode}: {result.stderr.decode()}")
        externs.extend(["--extern", f"{name}={target}"])
    return target


def candidate(plan, fixtures, app):
    graph = []
    used = {guest["source"] for guest in plan["guests"]}
    inputs = {source.name: source for name, source in fixtures.items() if name not in used}
    for guest in plan["guests"]:
        name = guest["name"]
        path = f"{name}.rs"
        inputs[path] = fixtures[guest["source"]]
        graph.append({"name": name, "edition": guest["edition"], "path": path, "cfg": []})
    result = host_tools.build("pa41-hosted-editions", graph, inputs, app, timeout=300,
                              panic_strategy=plan["panic_strategy"])
    return result["executable"]["path"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path)
    args = parser.parse_args()
    plan, fixtures = manifest()
    folder = ROOT / "obj/pa41-hosted-editions"
    folder.mkdir(parents=True, exist_ok=True)
    reference = rustc_oracle(plan, fixtures, folder)
    actual = candidate(plan, fixtures, args.app)
    expected = (0, plan["stdout"].encode(), b"")
    for name, program in (("rustc", reference), ("rustgm", actual)):
        result = command([str(program)], folder, f"{name}-runtime", 10)
        if (result.returncode, result.stdout, result.stderr) != expected:
            raise ValueError(f"{name} produced status {result.returncode}, stdout {result.stdout!r}, stderr {result.stderr!r}")
    print("PASS: PA41: all four editions and mixed-edition macros match pinned rustc through the original std graph")


if __name__ == "__main__":
    try:
        main()
    except (KeyError, OSError, ValueError, subprocess.SubprocessError) as exc:
        print(f"FAIL: PA41 hosted editions: {exc}", file=sys.stderr)
        sys.exit(1)
