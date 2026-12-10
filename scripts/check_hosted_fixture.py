#!/usr/bin/env python3
"""Compare an assignment's executable with pinned Rust over original std."""
import argparse
import json
from pathlib import Path
import re
import signal
import subprocess
import sys
import time

from course import ROOT, check_relative_path
from crate_qualification import Check, sha
import host_tools

# Keep the hosted graph below the CLI's source-guest cap (dev/bin/crates.rs).
SOURCE_GUEST_LIMIT = 64


def cpu_features():
    cpu = Path("/proc/cpuinfo").read_text()
    flags = [set(line.partition(":")[2].split())
             for line in cpu.splitlines() if line.partition(":")[0].strip() == "flags"]
    return set.intersection(*flags) if flags else set()


def fixture(manifest):
    tests = manifest.parent
    name = f"{tests.parent.name}-{manifest.stem}"
    plan = json.loads(manifest.read_text())
    target, edition, panic = plan["target"], plan["edition"], plan["panic_strategy"]
    if ((plan["schema"], target, edition) != (1, "x86_64-unknown-linux-gnu", "2024")
            or panic not in ("abort", "unwind")):
        raise ValueError(f"unrecognized hosted profile in {manifest}")
    toolchain = plan.get("rustc_oracle_toolchain", "")
    if "rustc_oracle_toolchain" in plan and (
            not isinstance(toolchain, str) or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", toolchain)):
        raise ValueError(f"hosted oracle toolchain must be an exact Rust release in {manifest}")
    abort = plan.get("expected_abort", False)
    if type(abort) is not bool or (abort and (panic != "abort" or "compile_error" in plan)):
        raise ValueError(f"invalid expected_abort in {manifest}")
    cfg = plan.get("cfg", [])
    if not isinstance(cfg, list) or any(not isinstance(flag, str) or not flag.isidentifier() for flag in cfg):
        raise ValueError(f"invalid cfg names in {manifest}")
    path = plan["source"]
    check_relative_path(path, name)
    source = (tests / path).resolve(strict=True)
    if not source.is_relative_to(tests) or sha(source) != plan["source_sha256"]:
        raise ValueError(f"hosted source changed: {path}")
    return name, plan, source


def oracle(check, plan, source):
    oracle = check.folder / "oracle"
    bootstrap = {"RUSTC_BOOTSTRAP": "1"} if plan.get("rustc_bootstrap") else None
    cfg = [f"--cfg={flag}" for flag in plan.get("cfg", [])]
    if plan.get("rustc_oracle_cfg"):
        cfg.append("--cfg=rustc_oracle")
    rejection = plan.get("compile_error")
    status = rejection["rustc_status"] if rejection else 0
    toolchain = plan.get("rustc_oracle_toolchain")
    rustc = ["rustup", "run", toolchain, "rustc"] if toolchain else ["rustc"]
    check.run("rustc", [*rustc, *cfg, f"--edition={plan['edition']}", f"--target={plan['target']}",
                        f"-Cpanic={plan['panic_strategy']}",
                        "-Coverflow-checks=yes", "-Cdebug-assertions=off", source, "-o", oracle],
              expected=status,
              codes=(rejection["rustc"],) if status else (),
              timeout=30, environment=bootstrap)
    if not rejection:
        compare(check, "rustc-run", oracle, plan)


def check_rejection(name, plan, source, check, guests):
    cache = check.folder / "cache"
    try:
        host_tools.build(name, guests, {"main.rs": source}, check.app, cache=cache,
                         timeout=300, optimization=0, panic_strategy=plan["panic_strategy"])
    except ValueError:
        receipts = list(cache.glob("*/target/receipt.json"))
        if len(receipts) == 1:
            receipt = json.loads(receipts[0].read_text())
            command = receipt.get("command", {})
            if command.get("status") == 1 and command.get("timed_out") is False:
                stderr = receipts[0].with_name("compile.stderr").read_text()
                if plan["compile_error"]["rustgm"] in stderr:
                    return
        raise
    raise ValueError(f"{name} unexpectedly compiled over original std")


def qualify(app, manifest, out):
    name, plan, source = fixture(manifest)
    required = set(plan.get("required_cpu_features", []))
    missing = required - cpu_features() if required else set()
    if missing:
        raise ValueError(f"execution requires CPU features {', '.join(sorted(missing))}")
    check = Check(app, out)
    guests = [{"name": "app", "edition": plan["edition"], "path": "main.rs", "cfg": plan.get("cfg", [])}]
    if "compile_error" in plan:
        oracle(check, plan, source)
        check_rejection(name, plan, source, check, guests)
        print(f"PASS: {name} rejected by RustGM, pinned Rust compile status "
              f"{plan['compile_error']['rustc_status']}. Evidence {check.folder}")
        return
    oracle(check, plan, source)
    result = host_tools.build(name, guests, {"main.rs": source}, check.app,
                              cache=check.folder / "cache", timeout=300, optimization=0,
                              panic_strategy=plan["panic_strategy"])
    compare(check, "rustgm-run", result["executable"]["path"], plan)
    print(f"PASS: {name} matches pinned Rust over original std. Evidence {check.folder}")


def compare(check, name, program, plan, args=()):
    status = -signal.SIGABRT if plan.get("expected_abort") else 0
    result = check.run(name, [program, *args], status, timeout=10)
    if result.stdout != plan["stdout"].encode() or result.stderr:
        raise ValueError(f"{name} produced stdout {result.stdout!r} and stderr {result.stderr!r}")


def qualify_batch(app, manifests, out, *, allow_missing_avx512=False):
    """Build bounded hosted graphs and run every fixture in its own process."""
    cases = [fixture(path.resolve(strict=True)) for path in manifests]
    if any("compile_error" in plan for _, plan, _ in cases):
        raise ValueError("hosted batch requires executable fixtures")
    names = [name for name, _, _ in cases]
    if not cases or len(set(names)) != len(cases):
        raise ValueError("hosted batch requires unique fixture identities")
    strategies = {plan["panic_strategy"] for _, plan, _ in cases}
    if len(strategies) != 1:
        raise ValueError("hosted batch requires a common panic strategy")
    strategy, = strategies
    # host_tools prepends the actual std graph and batch_sources adds app.
    std_guests = host_tools.session((), panic_strategy=strategy)["guests"]
    capacity = SOURCE_GUEST_LIMIT - len(std_guests) - 1
    if capacity <= 0:
        raise ValueError("the hosted std graph leaves no fixture guest slots")
    if len(cases) <= capacity:
        return qualify_graph(app, cases, out, strategy, allow_missing_avx512=allow_missing_avx512)
    for part, offset in enumerate(range(0, len(cases), capacity), start=1):
        group = cases[offset:offset + capacity]
        print(f"Hosted graph {part}: {len(group)} fixtures", flush=True)
        qualify_graph(app, group, out / f"part-{part:02}", strategy,
                      allow_missing_avx512=allow_missing_avx512)
    return None


def qualify_graph(app, cases, out, strategy, *, allow_missing_avx512):
    folder = out.resolve()
    folder.mkdir(parents=True, exist_ok=False)
    inputs, guests, executable = batch_sources(cases, folder)
    supported = cpu_features()
    runtime = []
    omitted = []
    for name, plan, source in cases:
        missing = set(plan.get("required_cpu_features", [])) - supported
        if missing:
            if allow_missing_avx512 and all(feature.startswith("avx512") for feature in missing):
                omitted.append((name, sorted(missing)))
                continue
            raise ValueError(f"{name} requires CPU features {', '.join(sorted(missing))}")
        check = Check(app, folder / name)
        oracle(check, plan, source)
        runtime.append((name, check, plan))
    result = host_tools.build("hosted-fixture-batch", guests, inputs, app,
                              cache=folder / "cache", timeout=300, optimization=0,
                              panic_strategy=strategy)
    program = result["executable"]["path"]
    for name, check, plan in runtime:
        compare(check, "rustgm-run", program, plan, (executable[name],))
    for name, features in omitted:
        print(f"Compiled {name}. CPU lacks {', '.join(features)} for execution.")
    print(f"Hosted batch compiled {len(cases)} fixtures over original std and compared "
          f"{len(runtime)} native results with pinned Rust.")
    return result


def batch_sources(cases, folder):
    generated = folder / "guests"
    generated.mkdir()
    inputs = {}
    guests = []
    selectors = {}
    arms = []
    for index, (name, plan, original) in enumerate(cases):
        crate = f"fixture_{index}"
        relative = f"{crate}.rs"
        root = generated / relative
        root.write_bytes(original.read_bytes() + b"\npub fn run_fixture() { main(); }\n")
        inputs[relative] = root
        guests.append({"name": crate, "edition": plan["edition"], "path": relative, "cfg": plan.get("cfg", [])})
        selectors[name] = str(index)
        arms.append(f'        Some("{index}") => {crate}::run_fixture(),\n')
    main = generated / "main.rs"
    main.write_text(
        "fn main() {\n    match std::env::args().nth(1).as_deref() {\n"
        + "".join(arms)
        + "        _ => std::process::exit(64),\n    }\n}\n"
    )
    inputs["main.rs"] = main
    guests.append({"name": "app", "edition": "2024", "path": "main.rs", "cfg": []})
    return inputs, guests, selectors


def qualify_assignment(app, stage, out, *, allow_missing_avx512=False):
    """Keep negative contracts separate and share each positive hosted graph."""
    manifests = sorted((ROOT / stage / "tests").glob("hosted-*.json"))
    if not manifests:
        raise ValueError(f"{stage} has no hosted fixtures")
    batches = {}
    for manifest in manifests:
        name, plan, _ = fixture(manifest)
        if "compile_error" in plan:
            qualify(app, manifest, out / name)
        else:
            batches.setdefault(plan["panic_strategy"], []).append(manifest)
    for panic, group in sorted(batches.items()):
        print(f"{stage.upper()} hosted {panic} profile: {len(group)} fixtures", flush=True)
        qualify_batch(app, group, out / panic, allow_missing_avx512=allow_missing_avx512)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path)
    selection = parser.add_mutually_exclusive_group(required=True)
    selection.add_argument("--manifest", type=Path)
    selection.add_argument("--batch", type=Path, nargs="+")
    selection.add_argument("--assignment", choices=("pa26", "pa27", "pa28", "pa30", "pa31", "pa42", "pa43", "pa44", "pa45"))
    parser.add_argument("--allow-missing-avx512", action="store_true")
    parser.add_argument("--out", type=Path, default=ROOT / "obj/hosted-fixtures" / str(time.time_ns()))
    args = parser.parse_args()
    try:
        if args.batch:
            qualify_batch(args.app, args.batch, args.out,
                          allow_missing_avx512=args.allow_missing_avx512)
        elif args.assignment:
            qualify_assignment(args.app, args.assignment, args.out,
                               allow_missing_avx512=args.allow_missing_avx512)
        else:
            if args.allow_missing_avx512:
                parser.error("--allow-missing-avx512 requires --batch or --assignment")
            qualify(args.app, args.manifest.resolve(strict=True), args.out)
    except (KeyError, OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"FAIL: hosted fixture: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
