#!/usr/bin/env python3
"""Qualify PA42 native assembly effects and operands."""
import argparse
import json
from pathlib import Path
import re

import backend
from check_source_artifact_clients import assemble_provider, check_instructions
from check_source_nominal_transport import ROOT, RUSTGM, source_prefix
from crate_qualification import Check

SPEC = ROOT / "pa42/tests/spec/asm-native"


def source_bytes(contract, body, features):
    feature_header = f'#![feature({", ".join(features)})]\n'.encode() if features else b""
    prefix = SPEC / contract["inputs"][0]
    return (feature_header + source_prefix(prefix, contract["source_prefix_marker"])
            + (SPEC / body).read_bytes())


def diagnostics(check, args, contract):
    for case in contract["diagnostics"]:
        name = case["name"]
        source = check.folder / (name + ".rs")
        source.write_bytes(source_bytes(contract, case["input"], case.get("features", [])))
        cfg = [part for option in case.get("cfg", []) for part in ("--cfg", option)]
        check.run(name + "-rustc", [
            args.rustc.resolve(strict=True), "--edition=2024", "--crate-type=lib", *cfg,
            "--target", contract["target"], "--cap-lints=allow", "--emit=metadata",
            "-o", check.folder / (name + ".rmeta"), source
        ], case["rustc_status"], case.get("rustc_diagnostics", ()), timeout=30,
                  environment={"RUSTC_BOOTSTRAP": "1"})
        lowir = check.folder / (name + ".lowir")
        error = case.get("rustgm_diagnostic")
        frontend = [*RUSTGM[1:], *cfg, "--source-core", "control@asm_native",
                    "--crate-name", "control", "--crate-disambiguator", "asm_native"]
        check.run(name + "-rustgm", [check.app, "--emit-lowir", *frontend, "-o", lowir, source],
                  int(error is not None), (error,) if error else (), timeout=30)
        if error is None:
            actual = lowir.read_text()
            for fragment in case["lowir"]:
                if fragment not in actual:
                    raise ValueError(f"{name}: LowIR lost {fragment!r}")
        if case.get("native"):
            obj = check.folder / (name + ".o")
            backend.emit_object(lowir, obj, backend.load_tools(("cppgm",)),
                                run=lambda cmd: check.run(name + "-cppgm", cmd, timeout=30))
            if args.inprocess:
                compare_inprocess(check, args, name, source, frontend, obj)


def compare_inprocess(check, args, name, source, frontend, obj):
    bridged = check.folder / (name + "-inprocess.o")
    result = check.run(name + "-inprocess", [args.inprocess.resolve(strict=True), "--emit-object", *frontend,
                                             "-o", bridged, source], timeout=30)
    if result.stderr or bridged.read_bytes() != obj.read_bytes():
        raise ValueError(f"{name}: the in-process bridge did not emit the same object directly")


def rustc_object(check, args, contract, source, cfg):
    oracle = check.folder / "rustc.o"
    check.run("rustc", [args.rustc.resolve(strict=True), "--edition=2024", "--crate-type=lib", *cfg,
                        "--target", contract["target"], "--cap-lints=allow", "-Cpanic=abort",
                        "--emit=obj", "-o", oracle, source],
              timeout=30, environment={"RUSTC_BOOTSTRAP": "1"})
    return oracle


def rustgm_lowir(check, source, cfg):
    lowir = check.folder / "control.lowir"
    check.run("rustgm", [check.app, *RUSTGM, *cfg, "--source-core", "control@asm_native",
                         "--crate-name", "control", "--crate-disambiguator", "asm_native",
                         "-o", lowir, source], timeout=30)
    return lowir


def object_control(check, args, contract):
    source = assemble_provider(check, SPEC, contract, input_name=contract["input"])
    oracle = rustc_object(check, args, contract, source, ())
    lowir = rustgm_lowir(check, source, ())
    candidate = check.folder / "rustgm.o"
    backend.emit_object(lowir, candidate, backend.load_tools(("cppgm",)))
    for obj in (oracle, candidate):
        check_instructions(check, obj, contract["required_instructions"])


def backend_gaps(check, args, contract):
    _, body, observer = contract["inputs"]
    source = check.folder / "control.rs"
    source.write_bytes(source_bytes(contract, body, contract["features"]))
    check.run("rustc-metadata", [args.rustc.resolve(strict=True), "--edition=2024", "--crate-type=lib",
                                 "--target", contract["target"], "--cap-lints=allow", "--emit=metadata",
                                 "-o", check.folder / "control.rmeta", source], timeout=30,
              environment={"RUSTC_BOOTSTRAP": "1"})
    frontend = ["--edition=2024", "--cap-lints=allow", "--panic=unwind", "--source-core", "control@asm_native",
                "--crate-name", "control", "--crate-disambiguator", "asm_native"]
    lowir = check.folder / "control.lowir"
    check.run("rustgm", [check.app, "--emit-lowir", *frontend, "-o", lowir, source], timeout=30)
    text = lowir.read_text()
    for fragment in contract["required_lowir"]:
        if fragment not in text:
            raise ValueError(f"the RustGM control lost {fragment!r}")
    obj = check.folder / "rustgm.o"
    backend.emit_object(lowir, obj, backend.load_tools(("cppgm",)),
                        run=lambda cmd: check.run("cppgm", cmd, timeout=30))
    check_instructions(check, obj, contract["required_instructions"])
    candidate = check.folder / "observe"
    check.run("link", ["c++", "-O2", "-no-pie", "-o", candidate, SPEC / observer, obj], timeout=15)
    result = check.run("execute", [candidate], timeout=15)
    if result.stdout or result.stderr:
        raise ValueError("the C++ observer wrote unexpected output")
    if args.inprocess:
        compare_inprocess(check, args, "backend-gaps", source, frontend, obj)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--rustc", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--inprocess", type=Path, help="also qualify native gap and clobber cases through the bridge")
    parser.add_argument("--case", choices=("control", "operand-control", "abi-control",
                                           "register-control", "label-control", "unwind-control", "backend-gaps",
                                           "naked-control", "module-control", "vector-alias-control",
                                           "vector-alias-errors", "custom-stack-control",
                                           "custom-abi-errors", "fp16-control", "tied-control",
                                           "clobber-class-control", "clobber-class-native", "wide-scalar-control",
                                           "wide-scalar-errors", "wide-scalar-float-native"),
                        default="control")
    args = parser.parse_args()
    check = Check(args.app, args.out)
    contract = json.loads((SPEC / (args.case + ".json")).read_text())
    if args.case == "backend-gaps":
        backend_gaps(check, args, contract)
        print("PASS: the C++ observer checks the RustGM vector ABI and assembly cleanup")
        return
    if "diagnostics" in contract:
        diagnostics(check, args, contract)
        print(f"PASS: {args.case} checks Rust diagnostics and retained LowIR facts")
        return
    if contract.get("object_only"):
        object_control(check, args, contract)
        print(f"PASS: {args.case} emits the required instructions with both compilers")
        return
    _, body, entry, *modules = contract["inputs"]
    for module in modules:
        path = SPEC / module
        (check.folder / path.name).write_bytes(path.read_bytes())
    source = check.folder / "control.rs"
    source.write_bytes(source_bytes(contract, body, contract.get("features", [])))
    cfg = [part for option in contract.get("cfg", []) for part in ("--cfg", option)]
    observer_flags = contract.get("observer_flags", [])
    oracle = rustc_object(check, args, contract, source, cfg)
    independent = check.folder / "pinned"
    check.run("rustc-link", ["cc", "-DORACLE_MAIN", *observer_flags, "-o", independent, SPEC / entry, oracle], timeout=15)
    lowir = rustgm_lowir(check, source, cfg)
    text = lowir.read_text()
    if any(part not in text for part in contract["required_lowir"]):
        raise ValueError("the native assembly control lost a retained LowIR effect")
    if contract.get("noreturn"):
        syscall = re.search(r'^assembly (@asm\d+) intel readwrite 33[^\n]*\{\n'
                            r'(?:(?!^assembly ).)*^  text "syscall"\n\}',
                            text, re.MULTILINE | re.DOTALL)
        if not syscall or not re.search(rf"^    asm {syscall[1]}\([^\n]*\)\n    unreachable$",
                                       text, re.MULTILINE):
            raise ValueError("the native syscall lost its unreachable terminator")
    candidate = check.folder / "observe"
    objects = []
    if contract.get("observer"):
        observer = check.folder / "observer.o"
        check.run("observer", ["cc", "-c", *observer_flags, SPEC / entry, "-o", observer], timeout=15)
        objects.append(observer)
    backend.build_objects([lowir], candidate, native_objects=objects)
    obj = candidate.with_suffix(".unit-0.o")
    check_instructions(check, obj, contract["required_instructions"])
    if args.inprocess:
        frontend = [*RUSTGM[1:], *cfg, "--source-core", "control@asm_native",
                    "--crate-name", "control", "--crate-disambiguator", "asm_native"]
        compare_inprocess(check, args, args.case, source, frontend, obj)
    if unwind_frames := contract.get("required_unwind_frames"):
        for name, object_path in (("pinned", oracle), ("rustgm", obj)):
            frames = check.run(name + "-frames", ["readelf", "--debug-dump=frames", object_path],
                               timeout=15).stdout.decode()
            if any(frame not in frames for frame in unwind_frames):
                raise ValueError(f"{name} lost an assembly unwind rule")
    if relocations := contract.get("required_relocations"):
        table = check.run("relocations", ["objdump", "-r", obj], timeout=15).stdout.decode()
        for name, kind in relocations.items():
            if not re.search(rf"\b{re.escape(kind)}\s+{re.escape(name)}\b", table):
                raise ValueError(f"object lost the {kind} relocation to {name}")
    for name, executable in [("rustc-execute", independent), ("rustgm-execute", candidate)]:
        run = check.run(name, [executable], contract["status"], timeout=15)
        if run.stdout != contract["stdout"].encode() or run.stderr:
            raise ValueError(f"{name} wrote {run.stdout!r} and {run.stderr!r}")
    print(f"PASS: {args.case} matches pinned Rust")


if __name__ == "__main__":
    main()
