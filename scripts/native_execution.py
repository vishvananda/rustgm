"""Run checked candidate LowIR against the native outcomes in an assignment manifest."""
import signal
import subprocess

from backend import emit_object, verify_object


def execution(result, outcome, compiler, expected_stdout=b""):
    if outcome not in ("pass", "panic"):
        raise ValueError("unknown runtime outcome")
    if result.stdout != expected_stdout:
        offset = next((i for i, (a, b) in enumerate(zip(result.stdout, expected_stdout)) if a != b),
                      min(len(result.stdout), len(expected_stdout)))
        raise ValueError(f"{compiler}: runtime stdout differs from the declared output at byte {offset}: "
                         f"expected {expected_stdout[offset:offset + 80]!r}, got {result.stdout[offset:offset + 80]!r}")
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


def provider_libraries(case):
    providers = case.get("native", {}).get("providers", [])
    return ["-lstdc++"] if any(provider.endswith(".cc") for provider in providers) else []


def host_objects(root, stage, case, folder, run):
    """Compile each declared host provider once for both executables."""
    objects = []
    for index, provider in enumerate(case.get("native", {}).get("providers", [])):
        output = folder / f"provider-{index}.o"
        standard = "-std=c++17" if provider.endswith(".cc") else "-std=c11"
        result = run(["cc", standard, "-O0", "-c", str(root / stage / provider), "-o", str(output)],
                     f"provider-{index}")
        if result.returncode:
            raise ValueError(f"host provider failed to compile: {provider}: {result.stderr.decode(errors='replace')}")
        verify_object(output)
        objects.append(output)
    driver_obj = None
    if driver := case.get("native", {}).get("driver"):
        driver_obj = folder / "driver.o"
        result = run(["cc", "-std=c11", "-O0", "-c", str(root / stage / driver), "-o", str(driver_obj)], "driver")
        if result.returncode:
            raise ValueError(f"host driver failed to compile: {driver}: {result.stderr.decode(errors='replace')}")
        verify_object(driver_obj)
    return objects, driver_obj


def build_object(unit, output, tools, run):
    def object_run(command):
        result = run(command, "backend-object")
        if result.returncode:
            raise ValueError(f"object backend failed ({result.returncode}): {result.stderr.decode(errors='replace')}")

    emit_object(unit, output, tools, run=object_run)


def build_program(case, text, native, tools, graph, providers, driver_obj, run):
    """Build the executable from the candidate consumer and all of its own providers."""
    folder = text.parent
    linked = bool(providers or graph is not None or driver_obj)
    if linked:
        # The standalone executable writer takes one unit and no host objects: emit every
        # LowIR unit through the library object bridge and let the host linker join them.
        units = []
        for index, unit in enumerate([*(graph.units if graph is not None else []), text]):
            units.append(folder / f"native-unit-{index}.o")
            build_object(unit, units[-1], tools, run)
        objects = [driver_obj, *units] if driver_obj else [*units, *providers]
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
    run_native(case["native"], native, run, linked)


# These assignments explicitly grade the serialized representation: PA11's
# writer, PA12's aggregate ABI, PA17's glue and PA18's instance numbering.
TEXT_LOWIR_STAGES = frozenset({"pa11", "pa12", "pa17", "pa18"})


def runtime_case(stage, mode, case):
    """Only successful executable cases have a native verdict to substitute for LowIR text."""
    native = case.get("native")
    return (stage not in TEXT_LOWIR_STAGES and mode == "--emit-lowir" and case["exit_status"] == 0
            and isinstance(native, dict) and native.get("kind", "execute") == "execute")


def grade_program(root, stage, case, lowir, graph, folder, tools, env):
    """Use the reviewed manifest observation without requiring a second frontend or rustc."""
    metadata = case["native"]
    if not lowir.strip():
        raise ValueError("executable case emitted no LowIR")
    if metadata.get("outcome") not in ("pass", "panic") or not isinstance(metadata.get("stdout", ""), str):
        raise ValueError("native execution requires a declared outcome and UTF-8 output")
    if "driver" in metadata and "providers" in metadata:
        raise ValueError("a native driver cannot be combined with host providers")

    def run(command, label, timeout=60):
        try:
            return subprocess.run(command, capture_output=True, stdin=subprocess.DEVNULL, timeout=timeout,
                                  cwd=folder, env=env)
        except subprocess.TimeoutExpired as error:
            raise ValueError(f"{label} timed out after {timeout}s") from error

    providers, driver = host_objects(root, stage, case, folder, run)
    text = folder / "output.lowir"
    text.write_bytes(lowir)
    build_program(case, text, folder / "program", tools, graph, providers, driver, run)
