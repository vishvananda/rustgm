#!/usr/bin/env python3
"""Grade declared fixtures against text references and native observations."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import difflib
import hashlib
import json
import os
import re
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import reference_batches
from backend import load_tools
from native_execution import grade_program, runtime_case
from case_inputs import source_bytes, support_files, validate as validate_inputs
from crate_graph import candidate_graph, validate_source_profile
from course_suites import check_publishers, discovery, run_released, shared_outputs, suite_paths, companion_sources
import finite_contracts
from resource_runner import quiet_crash_reports  # noqa: F401 (graders call it through course)
from storage import COURSE_OUTPUT_SUFFIXES, cleanup_roots

ROOT = Path(__file__).resolve().parents[1]
SIDECARS = (".ref", ".ref.stderr", ".ref.exit_status")
EDITIONS = ("2015", "2018", "2021", "2024")
PATTERN_WORK = re.compile(rb"(?m)^(match [^\n]* work=|eof [^\n]* coverage-work=)(0|[1-9][0-9]*)(?=[ \n]|$)")


def check_relative_path(value, stage):
    if (not isinstance(value, str) or not value or Path(value).is_absolute()
            or ".." in Path(value).parts or Path(value).as_posix() != value):
        raise ValueError(f"{stage}: fixture identities must be normalized relative paths")


def default_jobs():
    """Per-case checkers: `RUSTGM_CHECK_JOBS`, else one per available CPU up to eight.

    The shared resource controller sets the variable to a job's CPU grant.
    Whole-graph graders keep their own `RUSTGM_TEST_JOBS` default, which memory bounds.
    """
    return int(os.environ.get("RUSTGM_CHECK_JOBS") or min(8, len(os.sched_getaffinity(0))))


def case_edition(case, stage="course"):
    edition = case.get("edition", "2024")
    if not isinstance(edition, str) or edition not in EDITIONS:
        raise ValueError(f"{stage}: edition must be one of {EDITIONS}")
    return edition


def case_panic(case, stage="course"):
    strategy = case.get("panic_strategy", "abort")
    if strategy not in ("abort", "unwind"):
        raise ValueError(f"{stage}: panic_strategy must be abort or unwind")
    return strategy


def lowir_arguments(case, mode):
    """Explicit lowering choices shared by the grading and reference commands."""
    flags = []
    if "overflow_checks" in case:
        if type(case["overflow_checks"]) is not bool:
            raise ValueError("case overflow_checks must be a boolean")
        flags.append("--overflow-checks=" + ("yes" if case["overflow_checks"] else "no"))
    if "object_view" in case:
        if case["object_view"] is not True:
            raise ValueError("case object_view must be true")
        flags.append("--object-view")
    if flags and mode != "--emit-lowir":
        raise ValueError("case lowering options require --emit-lowir")
    return flags


def case_lint_arguments(case):
    if "cap_lints" not in case:
        return []
    if case["cap_lints"] != "allow":
        raise ValueError("case cap_lints must be allow")
    return ["--cap-lints", "allow"]


def validate_environment(stage, environment):
    if (not isinstance(environment, dict)
            or any(not isinstance(key, str) or not key or "=" in key or "\0" in key
                   or (value is not None and (not isinstance(value, str) or "\0" in value))
                   for key, value in environment.items())):
        raise ValueError(f"{stage}: environment must map valid names to strings or null")


def library_arguments(case, mode):
    """A library's identity is explicit and cannot be overridden by case arguments."""
    library = case.get("library")
    provider = case.get("source_provider", False)
    program = case.get("source_program", False)
    object_unit = case.get("object_unit", False)
    if not isinstance(provider, bool) or not isinstance(program, bool):
        raise ValueError("source_provider and source_program must be explicit booleans")
    if provider and program:
        raise ValueError("source_provider and source_program are mutually exclusive")
    kind = case.get("rustc", {}).get("kind")
    library_kind = kind == "library"
    if type(object_unit) is not bool or (object_unit and (
            not library_kind or mode != "--emit-lowir" or provider
            or case.get("native", {}).get("kind") != "object")):
        raise ValueError("object_unit requires a native object case without source publication")
    if provider and not library_kind:
        raise ValueError("source providers require an explicit library identity")
    if program and (kind != "program" or "crates" in case):
        raise ValueError("source_program requires a standalone program case")
    if "source_profile" in case:
        if not provider or mode != "--emit-lowir" or "crates" in case:
            raise ValueError("source_profile requires a standalone --emit-lowir source_provider case")
        validate_source_profile("course", case["source_profile"])
    required = (library_kind and (mode == "--emit-lowir" or provider)) or program
    if library is None and not required:
        return []
    if (not required or not isinstance(library, dict)
            or set(library) != {"crate_name", "disambiguator"}):
        raise ValueError("LowIR libraries and source programs require an explicit crate_name and disambiguator")
    name, disambiguator = library["crate_name"], library["disambiguator"]
    if (not isinstance(name, str) or not re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]{0,63}", name)
            or name == "_" or not isinstance(disambiguator, str)
            or not re.fullmatch(r"[A-Za-z_0-9]{1,64}", disambiguator)):
        raise ValueError("invalid library identity")
    if "--crate-name" in case.get("args", [])[::2]:
        raise ValueError("library identity cannot have a competing crate-name argument")
    context = ["--source-core", f"{name}@{disambiguator}"] if (provider or program) else []
    artifact = ["--crate-type=lib"] if (library_kind and mode == "--emit-lowir" and not object_unit) else []
    return [*context, *artifact, "--crate-name", name, "--crate-disambiguator", disambiguator]


def load_cases(root, stage, *, unit=None):
    assignment = root / stage
    manifest_path = suite_paths(root, stage, unit).manifest
    if not manifest_path.is_file():
        raise ValueError(f"{stage}: planned assignment; no accepted test contract yet")
    manifest = json.loads(manifest_path.read_text())
    extra_modes = manifest.get("additional_modes", [])
    modes = [manifest["mode"], *extra_modes] if isinstance(extra_modes, list) else []
    if (not modes
            or any(not isinstance(mode, str) or not re.fullmatch(r"--emit-[a-z-]+", mode) for mode in modes)
            or len(modes) != len(set(modes))):
        raise ValueError(f"{stage}: invalid declared inspection modes")
    cases = manifest["cases"]
    if not cases:
        raise ValueError(f"{stage}: an empty suite cannot pass")
    paths = [case["path"] for case in cases]
    for path in paths:
        check_relative_path(path, stage)
    if len(paths) != len(set(paths)):
        raise ValueError(f"{stage}: duplicate fixture identity")
    auxiliary = set()
    for case in cases:
        mode = case.get("mode", manifest["mode"])
        if mode not in modes:
            raise ValueError(f"{stage}: fixture selects an undeclared mode")
        path = (assignment / case["path"]).resolve()
        if not path.is_relative_to((assignment / "tests").resolve()) or not path.is_file():
            raise ValueError(f"{stage}: invalid fixture path {path}")
        if case["exit_status"] not in (0, 1):
            raise ValueError(f"{stage}: expected outcome must be success or diagnosed rejection")
        if "max_coverage_work" in case:
            limit = case["max_coverage_work"]
            if type(limit) is not int or limit < 0 or mode != "--emit-patterns" or case["exit_status"] != 0:
                raise ValueError(f"{stage}: max_coverage_work requires a nonnegative bound on successful pattern output")
        if case.get("input", "stdin") not in ("stdin", "file"):
            raise ValueError(f"{stage}: input must be stdin or file")
        files = case.get("auxiliary", [])
        if not isinstance(files, list) or any(not isinstance(p, str) for p in files):
            raise ValueError(f"{stage}: auxiliary must be a list of paths")
        if len(set(files)) != len(files) or set(files) & set(paths):
            raise ValueError(f"{stage}: duplicate or primary auxiliary identity")
        if files and case.get("input") != "file":
            raise ValueError(f"{stage}: auxiliary files require file input")
        for file in files:
            check_relative_path(file, stage)
            child = (assignment / file).resolve()
            if (not child.is_relative_to((assignment / case["path"]).parent.resolve()) or not child.is_file()
                    or not child.is_relative_to((assignment / "tests").resolve())):
                raise ValueError(f"{stage}: invalid auxiliary path {file}")
            auxiliary.add(file)
        auxiliary.update(validate_inputs(root, stage, case, set(paths), case.get("mode", manifest["mode"])))
        case_edition(case, stage)
        case_panic(case, stage)
        lowir_arguments(case, case.get("mode", manifest["mode"]))
        case_lint_arguments(case)
        validate_environment(stage, case.get("environment", {}))
        args = case.get("args", [])
        if "cfg" in case:
            raise ValueError(f'{stage}: per-case cfg is unsupported; use args: ["--cfg", "test"]')
        if (not isinstance(args, list) or any(not isinstance(arg, str) for arg in args)
                or len(args) % 2 or any(args[i] not in ("--cfg", "--crate-name") for i in range(0, len(args), 2))):
            raise ValueError(f"{stage}: case args must be --cfg/value or --crate-name/value pairs")
        library_arguments(case, case.get("mode", manifest["mode"]))
    discovered = discovery(root, stage, manifest, unit)
    declared_rs = {p for p in set(paths) | auxiliary if p.endswith(".rs")}
    companions = companion_sources(root, stage, manifest, unit)
    if declared_rs & companions:
        raise ValueError(f"{stage}: companion files also declared by text cases: {sorted(declared_rs & companions)}")
    declared = declared_rs | companions
    if discovered != declared:
        raise ValueError(f"{stage}: undiscovered or missing fixtures: {sorted(discovered ^ declared)}")
    if unit is not None:
        from assignment_metadata import validate_unit_cases
        validate_unit_cases(root, stage, unit, manifest, cases)
        check_publishers(root)
    return manifest, cases


def case_environment(case):
    environment = dict(os.environ)
    for name, value in case.get("environment", {}).items():
        if value is None:
            environment.pop(name, None)
        else:
            environment[name] = value
    return environment


def execute(command, data, timeout, *, cwd=None, env=None):
    try:
        result = subprocess.run(command, input=data, capture_output=True, timeout=timeout, cwd=cwd, env=env)
    except subprocess.TimeoutExpired as error:
        raise ValueError("compiler timed out") from error
    except OSError as error:
        raise ValueError(f"cannot execute compiler: {error}") from error
    if result.returncode not in (0, 1):
        raise ValueError(f"compiler infrastructure failure: exit {result.returncode}")
    return result.stdout, result.stderr, f"{result.returncode}\n".encode()


def run_case(root, stage, mode, case, app, timeout, *, graph=None):
    """Run the candidate on one case; a crate-graph case first builds its providers unless given them."""
    fixture = root / stage / case["path"]
    mode = case.get("mode", mode)
    command = [*app, mode, f"--edition={case_edition(case, stage)}", *case.get("args", []),
               *lowir_arguments(case, mode), *case_lint_arguments(case), *library_arguments(case, mode)]
    if "panic_strategy" in case:
        command.append(f"--panic={case_panic(case, stage)}")
    data = source_bytes(root, stage, case)
    source = []
    if case.get("input") == "file":
        source = [str(Path(stage) / case["path"])]
        data = b""
    env = case_environment(case)
    if "crates" not in case:
        if "source_profile" in case:
            with tempfile.TemporaryDirectory(prefix="rustgm-profile-") as folder:
                metadata = Path(folder) / "provider.rgm"
                actual = execute([*command, "--source-profile", case["source_profile"],
                                  "--metadata-output", str(metadata), *source],
                                 data, timeout, cwd=root, env=env)
                if actual[2] != b"0\n" and metadata.exists():
                    raise ValueError("rejected source provider published a metadata artifact")
                return fixture, actual
        return fixture, execute([*command, *source], data, timeout, cwd=root, env=env)
    if graph is not None:
        return fixture, execute([*command, *graph.arguments, *source], data, timeout, cwd=root, env=env)
    with tempfile.TemporaryDirectory(prefix="rustgm-crates-") as folder:
        graph = candidate_graph(root, stage, case, app, Path(folder), timeout, env)
        return fixture, execute([*command, *graph.arguments, *source], data, timeout, cwd=root, env=env)


def pattern_output_and_work(value):
    rows = list(PATTERN_WORK.finditer(value))
    if (not rows or not rows[-1][1].startswith(b"eof ")
            or any(not row[1].startswith(b"match ") for row in rows[:-1])):
        raise ValueError("missing or misplaced pattern work counters")
    total = int(rows[-1][2])
    if total != sum(int(row[2]) for row in rows[:-1]):
        raise ValueError("coverage-work must sum the per-match counts")
    return PATTERN_WORK.sub(rb"\g<1>0", value), total


def check_work_ceiling(work, limit):
    if limit is not None and work > limit:
        raise ValueError(f"coverage work {work} exceeds {limit}")


def compare(fixture, actual, *, pattern_output=False, max_coverage_work=None, runtime=False):
    errors = []
    for suffix, value in zip(SIDECARS, actual):
        path = Path(str(fixture) + suffix)
        if not path.is_file():
            errors.append(f"missing oracle: {path.name}")
            continue
        if suffix == ".ref" and runtime:
            # Compare the executed program instead. Diagnostics and status stay exact.
            continue
        expected = path.read_bytes()
        if suffix == ".ref" and (pattern_output or max_coverage_work is not None):
            try:
                expected_output, reference_work = pattern_output_and_work(expected)
                actual_output, actual_work = pattern_output_and_work(value)
                limit = reference_work if max_coverage_work is None else max_coverage_work
                check_work_ceiling(reference_work, limit)
                check_work_ceiling(actual_work, limit)
                if expected_output == actual_output:
                    continue
            except ValueError as error:
                errors.append(f"{path.name}: {error}")
                continue
        if expected != value:
            diff = difflib.unified_diff(path.read_text(errors="replace").splitlines(),
                                       value.decode(errors="replace").splitlines(),
                                       fromfile=path.name, tofile="actual", lineterm="")
            errors.append("\n".join(list(diff)[:40]))
    return errors


def preflight_oracles(root, stage, cases):
    tests = (root / stage / "tests").resolve()
    for case in cases:
        fixture = root / stage / case["path"]
        for suffix in SIDECARS:
            target = Path(str(fixture) + suffix)
            if target.is_symlink() or not target.resolve().is_relative_to(tests):
                raise ValueError(f"oracle write would follow a symlink or escape tests: {target}")


def run_stage(root, stage, app, *, bless=False, jobs=4, timeout=10, evidence_root=None, case_paths=None,
              unit=None, compact=False, student=False):
    if bless and unit is None and finite_contracts.lookup(root, stage) is not None:
        # A finite contract has no references of its own: its released units generate and receipt them.
        if case_paths is not None:
            raise ValueError(f"{stage}: select the owning unit to generate part of a finite contract")
        plan = json.loads((root / "assignment-plan.json").read_text())["units"]
        units = [entry["id"] for entry in plan if entry["owner"] == stage and entry["publication"] == "released"]
        if not units:
            raise ValueError(f"{stage}: finite contract has no released unit")
        return all([run_stage(root, stage, app, bless=True, jobs=jobs, timeout=timeout,
                              evidence_root=evidence_root, unit=name) for name in units])
    paths = suite_paths(root, stage, unit)
    manifest, cases = load_cases(root, stage, unit=unit)
    all_cases = cases
    executable = Path(app[0]).resolve()
    app_sha = None
    if executable.is_file():
        with executable.open("rb") as binary:
            app_sha = hashlib.file_digest(binary, "sha256").hexdigest()
    cases = reference_batches.select(cases, case_paths, stage)
    if bless:
        preflight_oracles(root, stage, cases)
    artifact_root = Path(evidence_root) if evidence_root is not None else Path("obj/tests")
    if not artifact_root.is_absolute():
        artifact_root = root.resolve() / artifact_root
    # Use the same containment, cache and symlink rules as scoped cleanup.
    evidence_directory = artifact_root / paths.evidence
    pinned = not compact and not cleanup_roots(root.resolve(), [evidence_directory])
    # Keep the maintainer's reference drift checks and blessing path exact.
    runtime = set()
    if not bless and (student or (root / "export.json").is_file()):
        runtime = {c["path"] for c in cases if runtime_case(stage, c.get("mode", manifest["mode"]), c)}
    if runtime:
        tools = load_tools(("lowir", "lowir2native", "cppgm"))
        (root / "obj").mkdir(exist_ok=True)

    def worker(case):
        fixture = actual = None
        try:
            mode = case.get("mode", manifest["mode"])
            pattern_output = mode == "--emit-patterns" and case["exit_status"] == 0
            limit = case.get("max_coverage_work")
            if case["path"] in runtime:
                # Keep providers alive through the native link. Rebuilding them could
                # test different code from the graph the consumer was checked against.
                with tempfile.TemporaryDirectory(dir=root / "obj", prefix="grade-") as work:
                    folder = Path(work).resolve()
                    env = case_environment(case)
                    graph = (candidate_graph(root, stage, case, app, folder / "crates", timeout, env)
                             if "crates" in case else None)
                    fixture, actual = run_case(root, stage, mode, case, app, timeout, graph=graph)
                    errors = compare(fixture, actual, runtime=True)
                    if not errors and actual[2] == b"0\n":
                        grade_program(root, stage, case, actual[0], graph, folder, tools, env)
            else:
                fixture, actual = run_case(root, stage, mode, case, app, timeout)
                errors = [] if bless else compare(fixture, actual, pattern_output=pattern_output,
                                                   max_coverage_work=limit)
            if bless and pattern_output and actual[2] == b"0\n":
                try:
                    _, work = pattern_output_and_work(actual[0])
                    check_work_ceiling(work, limit)
                except ValueError as error:
                    errors.append(str(error))
            if actual[2] != f"{case['exit_status']}\n".encode():
                errors.append(f"outcome differs from independently declared exit {case['exit_status']}")
            return case, fixture, actual, errors
        except (ValueError, OSError, subprocess.SubprocessError) as error:
            return case, fixture, actual, [str(error)]

    with ThreadPoolExecutor(max_workers=jobs) as pool:
        results = list(pool.map(worker, cases))
    passed = sum(not errors for _, _, _, errors in results)
    keep_output = bless or (not compact and (evidence_root is not None or case_paths is not None or pinned))
    artifacts = evidence_directory / str(time.time_ns())
    artifacts.mkdir(parents=True)
    if keep_output or passed != len(cases):
        for case, _, actual, errors in results:
            if actual is not None and (not compact or errors):
                destination = artifacts / case["path"]
                destination.parent.mkdir(parents=True, exist_ok=True)
                for suffix, value in zip(COURSE_OUTPUT_SUFFIXES, actual):
                    Path(str(destination) + suffix).write_bytes(value)
    (artifacts / "results.json").write_text(json.dumps({"stage": stage, **paths.identity, "cwd": str(root.resolve()), "command": [*app, manifest["mode"], "--edition=2024"],
        "scope": "filtered" if case_paths is not None or unit or bless else "full",
        "app": str(executable), "app_sha256": app_sha, "passed": passed == len(cases) and bool(cases),
        "bless": bless, "keep_output": keep_output, "cases": [{"path": case["path"],
                                    "comparison": "native" if case["path"] in runtime else "text",
                                    "mode": case.get("mode", manifest["mode"]), "edition": case.get("edition", "2024"),
                                    "args": [*case.get("args", []), *lowir_arguments(case, case.get("mode", manifest["mode"]))],
                                    "environment": case.get("environment", {}),
                                    "passed": not errors, "errors": errors}
                                   for case, _, _, errors in results]}, indent=2) + "\n")
    # Check every independent expected outcome before changing any reference.
    if bless and passed == len(cases):
        if unit is not None:
            shared_outputs(root, stage, results)
        source_hashes = {str(p.relative_to(root)): hashlib.sha256(p.read_bytes()).hexdigest()
                         for p in sorted((root / "dev").rglob("*.rs"))}
        batch = reference_batches.prepare(root, stage, manifest, all_cases, source_hashes, results,
                                          unit=unit) if case_paths is not None else None
        for _, fixture, actual, _ in results:
            for suffix, value in zip(SIDECARS, actual):
                Path(str(fixture) + suffix).write_bytes(value)
        if batch is not None:
            path, data = batch
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        else:
            receipt = {"schema": 1, **paths.identity, "mode": manifest["mode"], "compiler_source_sha256": source_hashes,
                       "manifest_sha256": hashlib.sha256(paths.manifest.read_bytes()).hexdigest(),
                       "case_contracts": {case["path"]: reference_batches.case_digest(case, manifest["mode"]) for case in cases},
                       "fixtures": {case["path"]: hashlib.sha256(fixture.read_bytes()).hexdigest()
                                    for case, fixture, _, _ in results}}
            previous_batches = {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
                                for p in sorted(paths.batches.glob("*.json"))}
            if previous_batches:
                receipt["supersedes_reference_batches"] = previous_batches
            auxiliary = sorted({p for case in cases for p in support_files(case)})
            if auxiliary:
                receipt["auxiliary"] = {p: hashlib.sha256((root / stage / p).read_bytes()).hexdigest()
                                        for p in auxiliary}
            if unit is not None:
                receipt["outputs"] = {case["path"]: {suffix: reference_batches.digest(value)
                    for suffix, value in zip(SIDECARS, actual)} for case, _, actual, _ in results}
            paths.reference.parent.mkdir(parents=True, exist_ok=True)
            paths.reference.write_text(json.dumps(receipt, indent=2) + "\n")
    for case, _, _, errors in results:
        print(f"{stage}/{case['path']}: {'FAIL (0/1)' if errors else 'PASS (1/1)'}")
        for error in errors:
            print(error)
    print(f"{stage}: {passed}/{len(cases)}")
    print(f"Evidence: {artifacts.relative_to(root.resolve()) if artifacts.is_relative_to(root.resolve()) else artifacts}")
    return passed == len(cases)


def suite_kind(root, stage):
    """The kind a stage's suite manifest declares; text stages have none."""
    suite = root / stage / "tests/suite.json"
    return json.loads(suite.read_text()).get("kind", "text") if suite.is_file() else "text"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", nargs="?")
    parser.add_argument("--released-units", action="store_true", help="run all declared component releases")
    parser.add_argument("--unit", help="exact declared work unit owned by this assignment")
    parser.add_argument("--app", default=str(ROOT / "dev/rustgm"))
    parser.add_argument("--bless", action="store_true")
    parser.add_argument("--student", action="store_true",
                        help="use the student execution checks in a maintainer checkout (automatic in exports)")
    parser.add_argument("--case", dest="case_paths", action="append", help="select one exact manifest path; repeat for a scoped batch")
    parser.add_argument("--jobs", type=int,
                        help="parallel cases (default: per-case width; a host-tools suite keeps its grader's)")
    parser.add_argument("--timeout", type=float, default=10)
    parser.add_argument("--evidence-root", type=Path,
                        help="retain full output under this directory inside obj (default: obj/tests)")
    parser.add_argument("--compact-evidence", action="store_true",
                        help="write the grade and only failing case outputs to a fresh evidence directory")
    args = parser.parse_args()
    if args.compact_evidence and (args.bless or args.released_units or not args.evidence_root):
        parser.error("--compact-evidence requires a comparison with --evidence-root")
    quiet_crash_reports()
    host_jobs = [] if args.jobs is None else ["--jobs", str(args.jobs)]
    args.jobs = default_jobs() if args.jobs is None else args.jobs
    if args.jobs < 1 or args.timeout <= 0:
        parser.error("jobs and timeout must be positive")
    if args.released_units and (args.stage or args.unit or args.bless or args.case_paths):
        parser.error("released-unit scheduling cannot select a stage, draft unit, cases or blessing")
    if not args.released_units and args.stage is None:
        parser.error("a stage or --released-units is required")
    try:
        if args.released_units:
            run_released(ROOT, lambda stage, unit: run_stage(ROOT, stage, [str(Path(args.app).resolve())],
                         jobs=args.jobs, timeout=args.timeout, evidence_root=args.evidence_root, unit=unit))
            return 0
        if suite_kind(ROOT, args.stage) == "host-tools":
            # Host-tool suites have their own grader (scripts/grade_host_tools.py).
            if args.bless or args.unit:
                parser.error("a host-tools suite has no text references to bless or units to select")
            import grade_host_tools
            selection = [argument for path in args.case_paths or [] for argument in ("--case", path)]
            return grade_host_tools.main(["--app", str(Path(args.app).resolve()), "--stage", args.stage,
                                          *host_jobs, *selection])
        if suite_kind(ROOT, args.stage) == "cargo":
            # PA46's Cargo builds have their own grader (scripts/grade_cargo.py), whose
            # pinned-toolchain oracle is recorded under obj/oracle-cache.
            if args.bless or args.unit:
                parser.error("a cargo suite has no text references to bless or units to select")
            import grade_cargo
            selection = [argument for path in args.case_paths or [] for argument in ("--case", path)]
            return grade_cargo.main(["--app", str(Path(args.app).resolve()), *host_jobs, *selection])
        return 0 if run_stage(ROOT, args.stage, [str(Path(args.app).resolve())],
                             bless=args.bless, jobs=args.jobs, timeout=args.timeout,
                             evidence_root=args.evidence_root, case_paths=args.case_paths,
                             unit=args.unit, compact=args.compact_evidence, student=args.student) else 1
    except (ValueError, OSError, KeyError) as error:
        print(f"harness error: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
