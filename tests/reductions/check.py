"""Differential intake for the December Sol and Opus review. Run from the maintainer root."""
import argparse
import collections
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent


def invoke(command, body, environment):
    try:
        child = subprocess.run(command, input=body, capture_output=True, timeout=60,
                               env=environment)
    except subprocess.TimeoutExpired:
        return {"status": "timeout"}
    errors = child.stderr.decode(errors="replace").splitlines()
    return {"status": child.returncode, "diagnostic": errors[:3],
            "empty_stdout": not child.stdout}


def verdict(result, expected):
    return result["status"] == expected and (not expected or
                                             (result["diagnostic"] and result["empty_stdout"]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--group", choices=["bootstrap", "sol-repair", "opus-repair", "splits", "feature-gates"])
    args = parser.parse_args()
    app = args.app.resolve(strict=True)
    sys.path.insert(0, str(Path.cwd() / "scripts"))
    import grade_consumers as consumers
    import setup_rust_src
    import backend
    root = args.work.resolve()
    root.mkdir(parents=True, exist_ok=True)
    cases = [c for c in json.loads((HERE / "manifest.json").read_text())
             if args.group is None or c["issue"] == args.group]
    if not cases or len({case["id"] for case in cases}) != len(cases):
        raise ValueError("empty selection or duplicate identity")
    rows = []
    with tempfile.TemporaryDirectory(dir=root) as temporary:
        scratch = Path(temporary)
        imports = []
        if any(c["core"] for c in cases):
            provider = scratch / "provider"
            consumers.build_standalone_core(
                app, setup_rust_src.ensure_rust_library(), provider,
                backend.load_tools(("cppgm",)), check_reproducibility=False)
            imports = ["--source-client", consumers.CORE_IDENTITY]
            for name, path in (("core", "run-a/core.rgcrate"),
                               ("compiler_builtins", "loader-builtins.rgcrate")):
                imports.extend(["--extern", f"{name}={(provider / path).resolve(strict=True)}"])
        for case in cases:
            body = (HERE / case["input"]).read_bytes()
            if hashlib.sha256(body).hexdigest() != case["sha256"]:
                raise ValueError(f"changed input {case['input']}")
            flags = ["--crate-name", "reduced", "--edition=2024", "--cap-lints=allow"]
            if case["cfg"]:
                flags.extend(["--cfg", case["cfg"]])
            env = dict(os.environ, RUSTC_BOOTSTRAP="reduced")
            rustc = invoke(["rustup", "run", "1.98.0", "rustc", *flags, "--emit=obj",
                            "--crate-type=lib", "-o", scratch / "oracle.o", "-"], body, env)
            gm = invoke([app, *flags, "--emit-lowir", "--crate-disambiguator", "reduced",
                         *(imports if case["core"] else []), "-o", scratch / "client.lowir"],
                        body if b"fn main(" in body else b"#![no_main]\n" + body, env)
            want = case["exit"]
            status = ("oracle mismatch" if not verdict(rustc, want)
                      else "compiler mismatch" if not verdict(gm, want)
                      else "status agrees")
            rows.append({"id": case["id"], "expected": want, "rustc": rustc,
                         "rustgm": gm, "status": status})
    mismatches = {row["id"] for row in rows if row["status"] != "status agrees"}
    for row in rows:
        base, separator, _ = row["id"].partition("+")
        if separator and base in mismatches and row["status"] == "status agrees":
            row["status"] = "blocked by failing positive"
    result = {"group": args.group or "all", "compiler": hashlib.sha256(app.read_bytes()).hexdigest(),
              "totals": dict(collections.Counter(r["status"] for r in rows)), "cases": rows}
    (root / f"intake-{result['group']}.json").write_text(json.dumps(result, indent=2) + "\n")
    print(result["totals"])
    return int(bool(mismatches))


if __name__ == "__main__":
    raise SystemExit(main())
