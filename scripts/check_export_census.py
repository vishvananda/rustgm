#!/usr/bin/env python3
"""Check strict source export observation against a prebuilt RustGM."""
import argparse
from collections import defaultdict
from hashlib import sha256
import json
from pathlib import Path
import subprocess


ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "pa31/tests/spec/source-export-census"
COMMAND = ["--emit-lowir", "--edition=2024", "--crate-type=lib", "--crate-name", "base",
           "--crate-disambiguator", "census", "--source-core", "base@census",
           "--source-profile", "module-body-operations-v14"]
HEADER = "rustgm-export-census\t1\tdeclaration-admission\tanalysis-only"
PREFLIGHT_HEADER = "rustgm-export-census\t2\tdeclaration-admission\tanalysis-only"
ASSEMBLY_HEADER = "rustgm-export-census\t3\tdeclaration-and-inline-assembly-admission\tanalysis-only"
BODY_HEADER = "rustgm-export-census\t4\tdeclaration-and-checked-body-census\tanalysis-only"
TARGET_HEADER = "rustgm-target-intrinsics\t1\tactive-x86-llvm-declarations\tanalysis-only"
GENERATED_FIXTURES = ROOT / "pa43/tests"


def observe(app, out, source, expected, guest=None, preflight=()):
    out.mkdir(parents=True, exist_ok=False)
    census = out / "census.tsv"
    guests = ["--source-guest", f"guest@2024={guest}"] if guest else []
    command = [app, *COMMAND, *guests, "--export-census", census, source]
    result = subprocess.run(command, capture_output=True, text=True, timeout=60, check=False)
    (out / "census.stderr").write_text(result.stderr)
    if result.returncode != 1 or result.stdout or not census.is_file():
        raise ValueError(f"census did not exclusively produce an analysis report: {result.stderr}")
    lines = census.read_text().splitlines()
    header = PREFLIGHT_HEADER if preflight else HEADER
    if lines[0] != header:
        raise ValueError("missing declaration admission census header")
    issues = [line.split("\t") for line in lines[1:-1] if line.startswith("failed\t")]
    preflights = [line.split("\t") for line in lines[1:-1] if line.startswith("preflight\t")]
    if len(preflights) + len(issues) != len(lines) - 2:
        raise ValueError("unexpected declaration census row")
    if [row[3] for row in issues] != [case["name"] for _, case in expected]:
        raise ValueError(f"wrong declaration export failures: {issues}")
    source_lines = {path: path.read_text().splitlines() for path in (source, guest) if path}
    for (_, location, diagnostic), case in zip(preflights, preflight, strict=True):
        check_site(location, guest, source_lines[guest], case["source"])
        if diagnostic != case["diagnostic"]:
            raise ValueError(f"incorrect census preflight diagnostic: {diagnostic}")
    for row, (path, case) in zip(issues, expected, strict=True):
        _, declaration, _, _, location, diagnostic = row
        if not declaration.isdigit() or diagnostic != case["diagnostic"]:
            raise ValueError(f"incorrect census diagnostic: {row}")
        check_site(location, path, source_lines[path], case["source"])
    summary = lines[-1].split("\t")
    if len(summary) != 5 or summary[0] != "summary":
        raise ValueError(f"incorrect census summary: {lines[-1]}")
    if summary[1::2] != ["checked", "failed"] or int(summary[4]) != len(issues):
        raise ValueError(f"incorrect census summary: {lines[-1]}")
    for option, name in [("--metadata-output", "invalid.rgcrate"), ("-o", "invalid.lowir")]:
        artifact = out / name
        rejected = subprocess.run(
            [*command[:-1], option, artifact, source],
            capture_output=True, text=True, timeout=60, check=False,
        )
        if rejected.returncode != 2 or artifact.exists():
            raise ValueError(f"export census accepted {option}")
    print(f"Export census checked {summary[2]} declarations, preserved {len(issues)} failures and emitted no library")


def check_site(location, path, lines, expected):
    file, line, _ = location.rsplit(":", 2)
    if Path(file) != path or expected not in lines[int(line) - 1]:
        raise ValueError(f"incorrect declaration location: {location}")


def run(app, out):
    contract = json.loads((FIXTURE / "outcomes.json").read_text())
    source = FIXTURE / contract["source"]
    expected = [(source, case) for case in contract["refused"]]
    observe(app, out, source, expected)
    guest = FIXTURE / contract["guest"]["source"]
    guest_expected = [(guest, case) for case in contract["guest"]["refused"]]
    observe(app, out / "guest", source, expected + guest_expected, guest, contract["guest"]["preflight"])


def assembly(app, out, rustc):
    """Observe the original CPUID, discarded-write and unwinding templates."""
    from check_source_artifact_clients import assemble_provider
    from crate_qualification import Check

    fixture = ROOT / "pa42/tests/spec/source-fixed-registers"
    contract = json.loads((fixture / "outcomes.json").read_text())
    expected = contract["census"]
    check = Check(app, out)
    source = assemble_provider(check, fixture, contract)
    fragment = (fixture / expected["source"]).read_bytes()
    source.write_bytes(b"\n".join([source.read_bytes(), fragment]))
    check.run("pinned-rust", [rustc, "--edition=2024", "--crate-type=lib", "--crate-name=base",
                              "--emit=metadata", "-o", out / "pinned.rmeta", source],
              timeout=30, environment={"RUSTC_BOOTSTRAP": "1"})
    census = out / "census.tsv"
    result = check.run("census", [app, *COMMAND, "--export-census", census, source],
                       expected=1, timeout=60)
    lines = census.read_text().splitlines()
    if result.stdout or len(lines) < 3 or lines[0] != ASSEMBLY_HEADER:
        raise ValueError("assembly census did not exclusively produce an analysis report")
    # The nongeneric stream-store is an ordinary body, outside the template scan.
    summary = f"assembly-summary\tbodies\t{expected['bodies']}\tchecked\t{expected['instructions']}\tfailed\t0"
    if lines[-2] != summary:
        raise ValueError(f"incorrect assembly census summary: {lines[-2]}")
    rows = [line.split("\t") for line in lines[1:-2] if line.startswith("assembly-failed\t")]
    if rows:
        raise ValueError(f"unexpected assembly refusals: {rows}")
    legacy = Check(app, out / "v13")
    legacy_source = assemble_provider(
        legacy, fixture, {**contract, "append_sources": [], "originals": []},
        input_name=expected["source"]
    )
    prefix = legacy_source.read_bytes().removesuffix(fragment)
    legacy_source.write_bytes(prefix + b"\nuse crate::arch::asm;\n" + fragment)
    packet = legacy.folder / "base.rgcrate"
    legacy.run("source-provider", [app, *COMMAND[:-1], "module-bodies-v13",
                                    "--metadata-output", packet, "-o", legacy.folder / "base.lowir",
                                    legacy_source], 1, [expected["older_profile"]], timeout=30)
    if packet.exists():
        raise ValueError("version thirteen published unwinding assembly")
    print(f"Export census admitted all {expected['instructions']} checked template instructions")


def target_rows(census):
    lines = census.read_text().splitlines()
    if len(lines) < 3 or lines[0] != TARGET_HEADER:
        raise ValueError("missing selected x86 intrinsic census or empty inventory")
    rows = {}
    for line in lines[1:-1]:
        status, name = line.split("\t")
        if status not in ("recognized", "unsupported") or not name.startswith("llvm.x86.") or name in rows:
            raise ValueError(f"unexpected selected x86 intrinsic row: {line}")
        rows[name] = status
    unsupported = sum(status == "unsupported" for status in rows.values())
    if list(rows) != sorted(rows) or lines[-1] != f"summary\tchecked\t{len(rows)}\tunsupported\t{unsupported}":
        raise ValueError("selected x86 intrinsic census order or counts disagree")
    return rows


def target_control(app, out):
    from crate_qualification import Check, sha

    directory = ROOT / "pa42/tests"
    fixture = json.loads((directory / "target-intrinsic-census.json").read_text())
    source = directory / fixture["source"]
    if not source.resolve(strict=True).is_relative_to(directory) or sha(source) != fixture["source_sha256"]:
        raise ValueError("target intrinsic census source changed")
    check = Check(app, out)
    census = check.folder / "census.tsv"
    result = check.run("target-census", [app, *COMMAND, "--export-census", census,
                                        "--target-intrinsics", source], expected=1, timeout=60)
    if result.stdout or target_rows(census) != fixture["expected"]:
        raise ValueError("target intrinsic census disagrees with the active declaration control")
    print("Target intrinsic census preserves only the selected x86 declarations")


def check_target_profile(rows):
    """An uncovered declaration or stale exclusion needs an explicit decision."""
    profile = json.loads((ROOT / "pa42/tests/target-capabilities.json").read_text())
    backend = json.loads((ROOT / "backend.lock.json").read_text())
    header = (profile["schema"], profile["scope"], profile["target"], profile["backend"])
    if header != (1, "whole-graph-std", "x86_64-unknown-linux-gnu", backend["release"]):
        raise ValueError("target capability profile is not bound to the hosted target and backend")
    entries = [name for names in profile["unavailable"].values() for name in names]
    unavailable = {name for name, status in rows.items() if status == "unsupported"}
    if len(entries) != len(set(entries)):
        raise ValueError("duplicate target capability exclusion")
    unexpected = unavailable - set(entries)
    stale = set(entries) - unavailable
    if unexpected or stale:
        raise ValueError(f"unclassified target declarations: {sorted(unexpected)}; "
                         f"no longer unavailable: {sorted(stale)}")
    print(f"Target capability profile accounts for {len(unavailable)} unavailable declarations")


def hosted(app, out, scope, extra_guests=(), *, targets=False, verify_profile=False):
    """Use the qualified hosted configuration to observe the original library graph."""
    from grade_consumers import CORE_DISAMBIGUATOR, CORE_IDENTITY, SOURCE_LIMITS, whole_graph_guests
    from setup_rust_src import ensure_rust_library

    library = ensure_rust_library(ROOT)
    cfg, guests, guest_cfg, environment = whole_graph_guests(f"whole-graph-{scope}", library, None)
    out.mkdir(parents=True, exist_ok=False)
    census = out / "census.tsv"
    command = [
        app, "--emit-lowir", "--edition=2024", "--cap-lints=allow",
        "--crate-type=lib", "--crate-name", "core", "--crate-disambiguator", CORE_DISAMBIGUATOR,
        "--source-core", CORE_IDENTITY, "--source-profile", "module-body-operations-v14",
        "--export-census", census, *(["--target-intrinsics"] if targets else []),
        *SOURCE_LIMITS, *cfg, *guests, *extra_guests, *guest_cfg,
        library / "core/src/lib.rs",
    ]
    (out / "command.json").write_text(json.dumps(list(map(str, command)), indent=2) + "\n")
    result = subprocess.run(command, cwd=ROOT, env=environment, capture_output=True, timeout=600, check=False)
    (out / "census.stdout").write_bytes(result.stdout)
    (out / "census.stderr").write_bytes(result.stderr)
    if result.returncode != 1 or result.stdout or not census.is_file():
        raise ValueError(f"{scope} census produced no analysis report: {result.stderr.decode(errors='replace')}")
    if targets:
        rows = target_rows(census)
        if rows.get("llvm.x86.sse2.pause") != "recognized":
            raise ValueError("hosted target intrinsic census lost the original SSE2 control")
        if verify_profile:
            check_target_profile(rows)
        print(f"{scope} selected {len(rows)} x86 declarations, {list(rows.values()).count('unsupported')} unsupported")
        print(f"Analysis report: {census}")
        return
    lines = census.read_text().splitlines()
    if (not lines or lines[0] not in (HEADER, PREFLIGHT_HEADER, ASSEMBLY_HEADER, BODY_HEADER)
            or not lines[-1].startswith("summary\t")):
        raise ValueError(f"{scope} export census is incomplete")
    if lines[0] == ASSEMBLY_HEADER:
        if not lines[-2].startswith("assembly-summary\t"):
            raise ValueError(f"{scope} assembly census is incomplete")
        print(lines[-2])
    print(lines[-1])
    if lines[0] == BODY_HEADER:
        if not lines[-2].startswith("generated-summary\t"):
            raise ValueError(f"{scope} generated template census is incomplete")
        print(lines[-2])
    print(f"Analysis report: {census}")
    return lines


def generated(app, out):
    """Size the sealed async and resumable templates from original std clients."""
    contract = json.loads((GENERATED_FIXTURES / "generated-export-census.json").read_text())
    expected = {}
    guests = []
    for guest, outcome in contract.items():
        manifest = json.loads((GENERATED_FIXTURES / outcome["fixture"]).read_text())
        source = GENERATED_FIXTURES / manifest["source"]
        if sha256(source.read_bytes()).hexdigest() != manifest["source_sha256"]:
            raise ValueError(f"{source}: hosted input digest changed")
        guests.extend(("--source-guest", f"{guest}@{manifest['edition']}={source}"))
        expected[source] = sorted(tuple(template) for template in outcome["templates"])
    lines = hosted(app, out, "std", guests)
    if lines[0] != BODY_HEADER:
        raise ValueError("generated census found no checked templates")
    observed = defaultdict(list)
    total = 0
    for line in lines:
        if not line.startswith("generated-body\t"):
            continue
        _, kind, location, blocks, locals_, values, suspensions, live = line.split("\t")
        assert_generated_shape(line, blocks, locals_, values, live)
        source, _, _ = location.rsplit(":", 2)
        path = Path(source)
        if path in expected:
            observed[path].append((kind, int(suspensions)))
        total += 1
    for path, templates in expected.items():
        if sorted(observed[path]) != templates:
            raise ValueError(f"{path}: expected {templates}, found {observed[path]}")
    if lines[-2] != f"generated-summary\ttemplates\t{total}":
        raise ValueError("generated census summary differs from its checked rows")
    print(f"Observed {sum(map(len, expected.values()))} checked PA43 templates over original std")


def assert_generated_shape(row, blocks, locals_, values, live):
    if int(blocks) < 1 or int(values) < 1 or int(locals_) < 0 or int(live) < 0:
        raise ValueError(f"invalid checked template shape: {row}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--hosted", choices=("alloc", "std"), help="observe the original hosted source graph")
    mode.add_argument("--generated", action="store_true", help="observe PA43 checked templates")
    mode.add_argument("--assembly", action="store_true", help="observe the checked assembly controls")
    parser.add_argument("--target-intrinsics", action="store_true", help="observe the selected x86 LLVM declarations")
    parser.add_argument("--check-target-profile", action="store_true",
                        help="require every unsupported declaration to match the pinned std target policy")
    parser.add_argument("--rustc", type=Path, help="pinned compiler for the assembly control")
    args = parser.parse_args()
    if args.assembly and args.rustc is None:
        parser.error("--assembly requires --rustc")
    if (args.generated or args.assembly) and args.target_intrinsics:
        parser.error("--assembly, --generated and --target-intrinsics select separate censuses")
    if args.check_target_profile and (args.hosted != "std" or not args.target_intrinsics):
        parser.error("--check-target-profile requires --hosted std --target-intrinsics")
    app = args.app.resolve(strict=True)
    out = args.out.resolve()
    try:
        if args.generated:
            generated(app, out)
        elif args.hosted:
            hosted(app, out, args.hosted, targets=args.target_intrinsics,
                   verify_profile=args.check_target_profile)
        elif args.assembly:
            assembly(app, out, args.rustc.resolve(strict=True))
        elif args.target_intrinsics:
            target_control(app, out)
        else:
            run(app, out)
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
