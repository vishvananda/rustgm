#!/usr/bin/env python3
"""Independent source-to-LowIR execution against pinned rustc and explicit outcomes."""
import argparse
import re
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import shutil
import signal
import struct
import subprocess
import sys
import time
import reference_batches

from backend import digest, emit_object, load_tools, verify_object
from case_inputs import source_bytes
from crate_graph import candidate_graph, rustc_graph
from course import ROOT, case_edition, case_environment, case_panic, default_jobs, library_arguments, load_cases, run_case
from course_suites import run_released, suite_paths
from check_syntax import rustc_arguments, rustc_lint_arguments
import rustc_oracle


REVIEWED_WARNING_CODES = (
    "unused_must_use", "unused_attributes", "duplicate_macro_attributes",
    "malformed_diagnostic_attributes", "malformed_diagnostic_format_literals",
    "misplaced_diagnostic_attributes",
    "unsafe_op_in_unsafe_fn", "static_mut_refs", "unreachable_patterns",
    # Reviewed 2026-11-15 over the 274 PA28 atomic candidates: pinned rustc and the reference
    # compiler report this lint for the same 28 sources, 27 at deny level and one as a warning.
    "invalid_atomic_ordering",
    # Reviewed 2026-11-28 for PA31 source-declarations: deprecated-macro-transport/client.rs
    # intentionally observes three deprecation warnings across a separate crate boundary.
    "deprecated",
    # PA41 exercises legacy syntax through native trait dispatch and match lowering.
    "anonymous_parameters", "bare_trait_objects", "ellipsis_inclusive_range_patterns",
)
# ELF symbol types that name generated code or data: object, function, common, TLS, indirect function.
CODE_OR_DATA_SYMBOLS = (1, 2, 5, 6, 10)
# The repository launchers (`dev/rustgm`, `dev/rustgm-ref`) take this one form.
LAUNCHER_ROOT = 'root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)'
LAUNCHER_EXEC = re.compile(r'exec "\$root/((?:[A-Za-z0-9_][A-Za-z0-9_.-]*/)*[A-Za-z0-9_][A-Za-z0-9_.-]*)" "\$@"')


def launcher_target(launcher, text):
    """Resolve a repository launcher as the shell does, or return None for any other script.

    The launcher sets `root` to its own directory's parent and execs `$root/RELATIVE`.
    No other statement is accepted, so the result is the program that actually runs.
    """
    lines = text.splitlines()
    if not lines or lines[0] != "#!/bin/sh":
        return None
    statements = [line for line in lines[1:] if line.strip() and not line.lstrip().startswith("#")]
    if len(statements) != 3 or statements[:2] != ["set -eu", LAUNCHER_ROOT]:
        return None
    command = LAUNCHER_EXEC.fullmatch(statements[2])
    if command is None or ".." in command[1].split("/"):
        return None
    return launcher.parent.parent / command[1]


def executable(path):
    with path.open("rb") as stream:
        return stream.read(4) == b"\x7fELF"


def candidate_identity(app):
    """Bind evidence to the compiler that runs: the binary itself, or the one its launcher execs."""
    if executable(app):
        return {"candidate": str(app), "candidate_sha256": digest(app), "wrapper": None, "wrapper_sha256": None}
    try:
        target = launcher_target(app, app.read_text(encoding="utf-8"))
    except UnicodeError:
        target = None
    if target is None:
        raise ValueError(f"{app}: cannot resolve the compiler this launcher execs without running it; "
                         "pass the compiler binary or a repository launcher")
    if not target.is_file() or not executable(target):
        raise ValueError(f"{app} execs {target}, which is not a built compiler executable")
    return {"candidate": str(target), "candidate_sha256": digest(target),
            "wrapper": str(app), "wrapper_sha256": digest(app)}


def classification(case):
    metadata = case["rustc"]
    library = metadata["kind"] == "library"
    if metadata["kind"] not in ("program", "library") or metadata["status"] not in (0, 1):
        raise ValueError("native fixtures must declare complete program or library rustc outcomes")
    if "warnings" in case:
        warnings = case["warnings"]
        if (case["exit_status"] != 0 or not isinstance(warnings, list) or not warnings
                or any(code not in REVIEWED_WARNING_CODES for code in warnings)
                or len(set(warnings)) != len(warnings)):
            raise ValueError("successful warnings require explicit unique reviewed manifest codes")
    library_arguments(case, "--emit-lowir")
    if metadata["status"] != case["exit_status"] and not metadata.get("reason"):
        raise ValueError("acceptance differences require a phase-boundary reason")
    if case["exit_status"] == 0:
        native = case.get("native", {})
        if metadata["status"] != 0:
            raise ValueError("accepted native fixtures require successful rustc code generation")
        kind = native.get("kind", "execute")
        if "stdout" in native and (kind != "execute" or not isinstance(native["stdout"], str)):
            raise ValueError("declared stdout requires a native execution and UTF-8 text")
        has_driver = "driver" in native
        if has_driver and (not library or kind != "execute" or "providers" in native):
            raise ValueError("host drivers execute library crates only and cannot combine with providers")
        if library and not has_driver and kind != "object":
            raise ValueError("library native checks require object emission or an explicit host driver")
        if not library and kind == "object":
            raise ValueError("programs require executable or codegen native checks, not object checks")
        if "lowir" in native and (kind != "object" or native["lowir"] != "empty"):
            raise ValueError("only a library object may declare an empty LowIR unit, as lowir: empty")
        if "providers" in native and (library or not native["providers"]):
            raise ValueError("host providers link into program executables only")
        if kind in ("codegen", "object"):
            if (not isinstance(native.get("reason"), str) or not native["reason"].strip()
                    or "outcome" in native or "rustc_outcome" in native):
                raise ValueError("compile-only fixtures require a reason and cannot declare runtime outcomes")
        elif kind == "execute":
            if native.get("outcome") not in ("pass", "panic"):
                raise ValueError("every executed native fixture needs a declared outcome")
            independent = native.get("rustc_outcome", native["outcome"])
            if independent not in ("pass", "panic"):
                raise ValueError("rustc runtime outcomes must be pass or qualified panic")
            if independent != native["outcome"] and (
                    not isinstance(native.get("reason"), str) or not native["reason"].strip()):
                raise ValueError("runtime differences require an explicit Reference/rustc reason")
        else:
            raise ValueError("unknown native check kind")
    elif "native" in case:
        raise ValueError("rejected sources cannot declare native execution")


def execution(result, outcome, compiler, expected_stdout=b""):
    if outcome not in ("pass", "panic"):
        raise ValueError("unknown runtime outcome")
    if result.stdout != expected_stdout:
        raise ValueError(f"{compiler}: runtime stdout differs from the declared output")
    if outcome == "pass":
        if result.returncode or result.stderr:
            raise ValueError(f"{compiler}: expected clean exit 0, got {result.returncode}: {result.stderr!r}")
    elif compiler == "cppgm":
        # The pinned course runtime implements abort as exit(134), not SIGABRT.
        if result.returncode != 134 or result.stderr:
            raise ValueError(f"cppgm: expected qualified abort exit 134, got {result.returncode}")
    elif compiler == "cppgm-linked":
        # An object linked by the host toolchain aborts through the host C library.
        if result.returncode != -signal.SIGABRT or result.stderr:
            raise ValueError(f"cppgm: expected a host abort, got {result.returncode}")
    elif result.returncode != -signal.SIGABRT or b"panicked at" not in result.stderr:
        raise ValueError(f"rustc: expected a runtime panic with abort, got {result.returncode}")


def executes(metadata):
    """Compilation-only controls can diverge; never execute either produced binary."""
    return metadata.get("kind", "execute") not in ("codegen", "object")


def run_native(metadata, native, run, linked=False):
    if executes(metadata):
        execution(run([str(native)], "native-run", 10), metadata["outcome"],
                  "cppgm-linked" if linked else "cppgm", metadata.get("stdout", "").encode())


def rustc_outputs(case, folder):
    """Whether rustc builds a library, whether a host driver executes it, and its object and executable."""
    library = case["rustc"]["kind"] == "library"
    library_exec = library and case["exit_status"] == 0 and "driver" in case.get("native", {})
    rustobj = folder / "rustc-output.o"
    return library, library_exec, rustobj, rustobj if (library and not library_exec) else folder / "rustc-output"


def rustc_verdict(stage, case, folder, source, providers, driver_obj, run, env):
    """Compile, link and run the case with pinned rustc; raise unless every declared rustc outcome holds.

    The verdict depends only on the case's declared inputs and the pinned host tools,
    so `rustc_oracle` records it for reuse.
    """
    library, library_exec, rustobj, rustexe = rustc_outputs(case, folder)
    profile = ["-C", f"panic={case_panic(case, stage)}", "-C", "overflow-checks=yes",
               "-C", "debug-assertions=off"]
    command = ["rustc", f"--edition={case_edition(case, stage)}", "--target", "x86_64-unknown-linux-gnu",
               *rustc_arguments(case, "native_check"), *profile,
               str(source), "-o", str(rustobj if library else rustexe)]
    command += rustc_lint_arguments(case)
    if library:
        command += ["--crate-type=lib", "--emit=obj"]
    if "crates" in case:
        command += rustc_graph(ROOT, stage, case, folder / "rustc-crates", profile, env)
    command += [f"-Clink-arg={provider}" for provider in providers]
    command += [f"-Clink-arg={library}" for library in provider_libraries(case)]
    if providers and case.get("source_program"):
        # A no_core oracle has no Rust library to bring in the host C runtime.
        command.append("-Clink-arg=-lc")
    rust = run(command, "rustc")
    if rust.returncode != case["rustc"]["status"]:
        raise ValueError(f"rustc outcome differs: {rust.returncode}: {rust.stderr.decode(errors='replace')}")
    verdict = {"status": rust.returncode}
    if case["exit_status"]:
        return verdict
    if library and not library_exec:
        verify_object(rustexe)
        if declares_empty_lowir(case):
            empty_objects((("rustc", rustexe),))
        verdict["object_sha256"] = digest(rustexe)
    elif library_exec:
        verify_object(rustobj)
        rlibs = sorted((folder / "rustc-crates").glob("*.rlib")) if "crates" in case else []
        result = run(["cc", str(driver_obj), str(rustobj), *map(str, rlibs), "-lm", "-o", str(rustexe)],
                     "rustc-link")
        if result.returncode:
            raise ValueError(f"rustc host link failed ({result.returncode}): {result.stderr.decode(errors='replace')}")
    metadata = case["native"]
    if executes(metadata):
        execution(run([str(rustexe)], "rustc-run", 10), metadata.get("rustc_outcome", metadata["outcome"]),
                  "rustc", metadata.get("stdout", "").encode())
    return verdict


def native_cases(manifest, cases):
    selected = [case for case in cases if case.get("mode", manifest["mode"]) == "--emit-lowir"]
    if not selected:
        raise ValueError("native assignment has no LowIR cases")
    for case in selected:
        classification(case)
    return selected


def declares_empty_lowir(case):
    return case.get("native", {}).get("lowir") == "empty"


def defined_code_or_data(path):
    """Name each symbol an ELF64 relocatable object defines for generated code or data."""
    data = path.read_bytes()
    try:
        offset, = struct.unpack_from("<Q", data, 0x28)
        size, count = struct.unpack_from("<HH", data, 0x3A)
        if count and size != 64:
            raise ValueError("object section headers have an unexpected entry size")
        sections = [struct.unpack_from("<IIQQQQIIQQ", data, offset + index * size) for index in range(count)]
        names = []
        for _, kind, _, _, start, length, link, _, _, entry in sections:
            if kind != 2:  # SHT_SYMTAB
                continue
            if entry != 24:
                raise ValueError("object symbol table has an unexpected entry size")
            strings = sections[link][4]
            for index in range(length // entry):
                name, info, _, section, _, _ = struct.unpack_from("<IBBHQQ", data, start + index * entry)
                if section != 0 and info & 0xF in CODE_OR_DATA_SYMBOLS:
                    names.append(data[strings + name:data.index(b"\0", strings + name)].decode())
        return names
    except (struct.error, IndexError, UnicodeError) as error:
        raise ValueError("object symbol table is malformed") from error


def empty_objects(objects):
    """A declared empty LowIR unit is accepted only when neither compiler generated code or data."""
    for label, path in objects:
        defined = defined_code_or_data(path)
        if defined:
            raise ValueError(f"declared empty LowIR, but the {label} object defines {defined}")


def accepted_frontend(actual, expected_stderr=b"", declared_codes=(), empty=False):
    """Accept only the exact independently reviewed successful-warning reference."""
    stdout, stderr, status = actual
    if status != b"0\n":
        raise ValueError("successful LowIR emission requires exit 0")
    if empty and stdout:
        raise ValueError("a declared empty LowIR unit requires empty stdout")
    if not empty and not stdout:
        raise ValueError("successful LowIR emission requires nonempty stdout unless the case declares lowir: empty")
    if stderr != expected_stderr:
        raise ValueError("successful frontend stderr differs from its declared reference")
    if not expected_stderr:
        if declared_codes:
            raise ValueError("declared successful warnings have an empty diagnostic reference")
        return
    try:
        lines = expected_stderr.decode("utf-8").splitlines()
    except UnicodeError as error:
        raise ValueError("successful frontend warnings must be UTF-8 diagnostics") from error
    header = re.compile(r"warning\[(" + "|".join(REVIEWED_WARNING_CODES) + r")\]: file [0-9]+: [0-9]+: .+")
    if not lines or header.fullmatch(lines[0]) is None:
        raise ValueError("successful frontend stderr requires a declared warning code")
    actual_codes = {match[1] for line in lines if (match := header.fullmatch(line))}
    if actual_codes != set(declared_codes):
        raise ValueError("successful warning codes differ from the explicit manifest declaration")
    for line in lines:
        if line.startswith(("ERROR:", "error:", "error[")):
            raise ValueError("an error diagnostic cannot masquerade as a successful warning")
        if line.startswith("warning[") and header.fullmatch(line) is None:
            raise ValueError("successful frontend warning code was not reviewed")


def native_selection(manifest, cases, case_paths, stage):
    eligible = native_cases(manifest, cases)
    selected = reference_batches.select(eligible, case_paths, stage)
    return selected, {"scope": "complete" if case_paths is None else "selected",
                      "eligible_cases": len(eligible),
                      "selected_paths": [case["path"] for case in selected]}


def provider_libraries(case):
    providers = case.get("native", {}).get("providers", [])
    return ["-lstdc++"] if any(provider.endswith(".cc") for provider in providers) else []


def host_objects(stage, case, folder, run):
    """Compile each declared host provider once for both executables."""
    objects = []
    for index, provider in enumerate(case.get("native", {}).get("providers", [])):
        output = folder / f"provider-{index}.o"
        standard = "-std=c++17" if provider.endswith(".cc") else "-std=c11"
        result = run(["cc", standard, "-O0", "-c", str(ROOT / stage / provider), "-o", str(output)],
                     f"provider-{index}")
        if result.returncode:
            raise ValueError(f"host provider failed to compile: {provider}: {result.stderr.decode(errors='replace')}")
        verify_object(output)
        objects.append(output)
    return objects


def check_case(stage, mode, case, app, directory, tools, *, observed_warnings=False):
    """Check one native case in its own evidence folder; the result records every command and the verdict.

    A release compares successful diagnostics with the committed reference. Before a
    reference exists, `observed_warnings` holds the candidate to its own observed
    diagnostics, so the declared warning codes are still checked exactly.
    """
    evidence = {"path": case["path"], "commands": [], "passed": False}
    folder = directory / case["path"].removesuffix(".rs")
    try:
        classification(case)
        if folder.exists():
            shutil.rmtree(folder)
        folder.mkdir(parents=True)
        fixture = ROOT / stage / case["path"]
        source = folder / fixture.name
        source.write_bytes(source_bytes(ROOT, stage, case))
        for auxiliary in case.get("auxiliary", []):
            original = ROOT / stage / auxiliary
            destination = folder / original.relative_to(fixture.parent)
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(original, destination)
        env = case_environment(case)

        def run(command, label, timeout=60):
            result = subprocess.run(command, capture_output=True, timeout=timeout, cwd=ROOT, env=env)
            evidence["commands"].append({"argv": command, "status": result.returncode})
            (folder / (label + ".stdout")).write_bytes(result.stdout)
            (folder / (label + ".stderr")).write_bytes(result.stderr)
            return result

        graph = candidate_graph(ROOT, stage, case, [str(app)], folder / "crates", 30, env) if "crates" in case else None
        if graph is not None:
            evidence["crates"] = {name: {"metadata_sha256": digest(metadata), "lowir_sha256": digest(lowir)}
                                  for name, (metadata, lowir) in graph.artifacts.items()}
        _, actual = run_case(ROOT, stage, mode, case, [str(app)], 30, graph=graph)
        for suffix, data in zip(("stdout", "stderr", "status"), actual):
            (folder / ("frontend." + suffix)).write_bytes(data)
        if actual[2] != f"{case['exit_status']}\n".encode():
            raise ValueError(f"frontend outcome differs: {actual[2]!r}, {actual[1]!r}")
        if not case["exit_status"]:
            warning_reference = Path(str(fixture) + ".ref.stderr")
            expected = actual[1] if observed_warnings else warning_reference.read_bytes()
            accepted_frontend(actual, expected, case.get("warnings", []), declares_empty_lowir(case))
            if not observed_warnings:
                evidence["warning_reference"] = str(warning_reference.relative_to(ROOT))
                evidence["warning_reference_sha256"] = digest(warning_reference)
            evidence["declared_warning_codes"] = case.get("warnings", [])
        if case["exit_status"] and (actual[0] or not actual[1]):
            raise ValueError("rejections require empty stdout and a diagnostic")
        library, library_exec, rustobj, rustexe = rustc_outputs(case, folder)
        providers = host_objects(stage, case, folder, run) if case["exit_status"] == 0 else []
        if providers:
            evidence["providers"] = {name: digest(ROOT / stage / name) for name in case["native"]["providers"]}
        driver_obj = None
        if library_exec:
            driver_path = case["native"]["driver"]
            driver_obj = folder / "driver.o"
            result = run(["cc", "-std=c11", "-O0", "-c", str(ROOT / stage / driver_path), "-o", str(driver_obj)],
                         "driver")
            if result.returncode:
                raise ValueError(f"host driver failed to compile: {driver_path}: {result.stderr.decode(errors='replace')}")
            verify_object(driver_obj)
            evidence["driver"] = {driver_path: digest(ROOT / stage / driver_path)}
        record = rustc_oracle.key(ROOT, "native", stage, mode, case)
        verdict = rustc_oracle.lookup(ROOT, record)
        evidence["rustc_verdict_reused"] = verdict is not None
        if verdict is None:
            verdict = rustc_verdict(stage, case, folder, source, providers, driver_obj, run, env)
            rustc_oracle.store(ROOT, record, verdict)
        if case["exit_status"] == 0:
            text = folder / "output.lowir"
            text.write_bytes(actual[0])
            native = folder / ("native-output.o" if (library and not library_exec) else "native-output")
            linked = bool(providers or graph is not None or library_exec)

            def object_run(command):
                result = run(command, "backend-object")
                if result.returncode:
                    raise ValueError(f"object backend failed ({result.returncode}): {result.stderr.decode(errors='replace')}")

            if library and not library_exec:
                # A declared empty unit still crosses the object bridge, proving the backend accepts it.
                emit_object(text, native, tools, run=object_run)
                if declares_empty_lowir(case):
                    empty_objects((("cppgm", native),))
                evidence["objects"] = {"rustc_sha256": verdict["object_sha256"], "native_sha256": digest(native)}
            elif linked:
                # The standalone executable writer takes one unit and no host objects: emit every
                # LowIR unit through the library object bridge and let the host linker join them.
                units = []
                for index, unit in enumerate([*(graph.units if graph is not None else []), text]):
                    units.append(folder / f"native-unit-{index}.o")
                    emit_object(unit, units[-1], tools, run=object_run)
                objects = [driver_obj, *units] if library_exec else [*units, *providers]
                result = run(["cc", *map(str, objects), *provider_libraries(case),
                              "-lm", "-o", str(native)], "link")
                if result.returncode:
                    raise ValueError(f"host link failed ({result.returncode}): {result.stderr.decode(errors='replace')}")
            else:
                validated = folder / "validated.lowir"
                for command, label in [([tools["lowir"], "-o", str(validated), str(text)], "validate"),
                                       ([tools["lowir2native"], "-O0", "-o", str(native), str(validated)], "backend")]:
                    result = run(command, label)
                    if result.returncode:
                        raise ValueError(f"{label} failed ({result.returncode}): {result.stderr.decode(errors='replace')}")
            evidence["native"] = case["native"]
            run_native(case["native"], native, run, linked)
        for executable in (rustexe, rustobj, folder / "native-output", folder / "native-output.o",
                           *([] if driver_obj is None else [driver_obj]), *providers,
                           *folder.glob("native-unit-*.o"), *folder.glob("rustc-crates/*.rlib")):
            executable.unlink(missing_ok=True)
        evidence["passed"] = True
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        evidence["error"] = str(error)
    return evidence


def check(app, jobs, stage="pa11", *, unit=None, case_paths=None):
    paths = suite_paths(ROOT, stage, unit)
    manifest, cases = load_cases(ROOT, stage, unit=unit)
    cases, selection = native_selection(manifest, cases, case_paths, stage)
    version = subprocess.check_output(["rustc", "--version"], text=True)
    if not version.startswith("rustc 1.98.0 "):
        raise ValueError(f"expected pinned rustc 1.98.0: {version.strip()}")
    identity = candidate_identity(app)
    required = {"lowir", "lowir2native"} if any(c["rustc"]["kind"] == "program" for c in cases) else set()
    if any(c.get("native", {}).get("kind") == "object" or "providers" in c.get("native", {})
           or "driver" in c.get("native", {}) or "crates" in c
           for c in cases):
        required.add("cppgm")
    tools = load_tools(tuple(sorted(required)))  # Hash each required immutable tool once.
    directory = ROOT / "obj/native" / paths.evidence
    if case_paths is not None:
        directory = directory / "selected" / str(time.time_ns())
    directory.mkdir(parents=True, exist_ok=True)

    def worker(case):
        return check_case(stage, manifest["mode"], case, app, directory, tools)

    with ThreadPoolExecutor(max_workers=jobs) as pool:
        results = list(pool.map(worker, cases))
    if candidate_identity(app) != identity:
        raise ValueError("candidate bytes changed during the independent run")
    (directory / "evidence.json").write_text(json.dumps({"rustc": version.strip(), **identity,
        **paths.identity, "manifest_sha256": digest(paths.manifest), "selection": selection,
        "backend": json.loads((ROOT / "backend.lock.json").read_text()), "cases": results}, indent=2) + "\n")
    failures = [item for item in results if not item["passed"]]
    for item in failures:
        print(f"FAIL {item['path']}: {item['error']}")
    if failures:
        raise ValueError(f"{len(failures)}/{len(cases)} independent native checks failed")
    accepted = [c["native"] for c in cases if "native" in c]
    compiled = sum(n.get("kind", "execute") == "codegen" for n in accepted)
    objects = sum(n.get("kind") == "object" for n in accepted)
    empty = sum(n.get("lowir") == "empty" for n in accepted)
    scope = f" selected {len(cases)}/{selection['eligible_cases']}" if case_paths is not None else ""
    print(f"PASS: {stage.upper()}{scope}: {len(cases)} independent checks; {len(accepted) - compiled - objects} executable comparisons; {compiled} codegen-only comparisons; {objects} object comparisons"
          + (f", {empty} of them declared empty LowIR units" if empty else ""))
    print(f"Evidence: {directory.relative_to(ROOT)}")
    linked = sum("providers" in native for native in accepted)
    if linked:
        print(f"  {linked} programs linked with their declared host providers")
    graphs = sum("crates" in case for case in cases)
    if graphs:
        print(f"  {graphs} cases compiled against their declared provider crates")
    differences = sum(c.get("native", {}).get("rustc_outcome", c.get("native", {}).get("outcome"))
                      != c.get("native", {}).get("outcome") for c in cases)
    if differences:
        print(f"  {differences} documented runtime differences, not same-outcome parity")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", nargs="?")
    parser.add_argument("--released-units", action="store_true")
    parser.add_argument("--unit", help="exact declared component owned by this assignment")
    parser.add_argument("--case", dest="case_paths", action="append", help="one exact LowIR manifest path; repeat for a scoped native batch")
    parser.add_argument("--app", type=Path, default=ROOT / "dev/rustgm")
    parser.add_argument("--jobs", type=int, choices=range(1, 9), default=default_jobs())
    args = parser.parse_args()
    if args.released_units and (args.stage or args.unit or args.case_paths):
        parser.error("released-unit scheduling cannot select a stage or draft unit")
    try:
        if args.released_units:
            run_released(ROOT, lambda stage, unit: check(args.app.resolve(), args.jobs, stage, unit=unit))
        else:
            check(args.app.resolve(), args.jobs, args.stage or "pa11", unit=args.unit, case_paths=args.case_paths)
        return 0
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        print(f"native check failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
