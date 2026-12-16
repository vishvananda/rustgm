#!/usr/bin/env python3
"""Grade real upstream library and crate consumer suites (PA32, PA33, PA35, PA36)."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile
import time

import backend
from resource_runner import quiet_crash_reports
import build_self_hosting as whole
import hosted_configuration
import native_links
import setup_rust_src
from target_units import ENVIRONMENT, bringup_record

ROOT = Path(__file__).resolve().parents[1]
CORE_DISAMBIGUATOR = "core_1_98_88d9"
CORE_IDENTITY = f"core@{CORE_DISAMBIGUATOR}"
SOURCE_LIMITS = (
    "--source-contract-attempted-bytes=4294967295",
    "--source-contract-retained-bytes=67108864",
)
RUN_TIMEOUT = 60
COMPILE_TIMEOUT = 600


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def sha256_file(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def load_group_outcomes(folder, stage, group):
    outcomes_path = folder / group["outcomes"]
    if not outcomes_path.is_file():
        raise ValueError(f"{stage}: missing outcomes file {outcomes_path}")
    outcomes = json.loads(outcomes_path.read_text())
    programs_dir = (folder / group["programs_dir"]).resolve()
    declared = {}
    for case in outcomes["cases"]:
        source = (folder / case["path"]).resolve()
        if source.parent != programs_dir or source.stem != case["name"] or case["name"] in declared:
            raise ValueError(f"{stage}: invalid consumer case {case['name']}")
        if not source.is_file():
            raise ValueError(f"{stage}: missing source for {case['name']}")
        if sha256_file(source) != case["source_sha256"]:
            raise ValueError(f"{stage}: source SHA-256 mismatch for {case['path']}")
        if "compile_rejection" in case:
            diagnostic = case["compile_rejection"]
            if (not isinstance(diagnostic, str) or not diagnostic.strip()
                    or group["strategy"] == "standalone-core"
                    or group.get("reproducibility_case") == case["name"]
                    or any(key in case for key in ("stdout", "stdout_sha256", "status"))):
                raise ValueError(f"{stage}: invalid compile rejection for {case['name']}")
        else:
            stdout_path = (folder / case["stdout"]).resolve()
            if not stdout_path.is_file() or sha256_file(stdout_path) != case["stdout_sha256"]:
                raise ValueError(f"{stage}: missing or mismatched stdout oracle for {case['stdout']}")
        declared[case["name"]] = case
    present = {p.stem for p in programs_dir.glob("*.rs")}
    if present != set(declared):
        raise ValueError(f"{stage}: declared and present consumer programs differ: {sorted(present ^ set(declared))}")
    return outcomes


def load_groups(root, stage):
    folder = Path(root).resolve() / stage
    suite_path = folder / "tests/suite.json"
    if not suite_path.is_file():
        raise ValueError(f"{stage}: missing consumer suite manifest {suite_path}")
    suite = json.loads(suite_path.read_text())
    if suite.get("schema") != 1 or suite.get("kind") != "consumers" or suite.get("stage") != stage:
        raise ValueError(f"{stage}: malformed consumer suite manifest")
    raw_groups = suite["groups"] if "groups" in suite else [suite]
    if not raw_groups:
        raise ValueError(f"{stage}: consumer suite has no groups")
    loaded = []
    seen_names = set()
    for group in raw_groups:
        outcomes = load_group_outcomes(folder, stage, group)
        for case in outcomes["cases"]:
            if case["name"] in seen_names:
                raise ValueError(f"{stage}: duplicate consumer case across groups: {case['name']}")
            seen_names.add(case["name"])
        loaded.append((group, outcomes))
    return suite, loaded, folder


def load_suite(root, stage):
    suite, groups, folder = load_groups(root, stage)
    if len(groups) == 1:
        return suite, groups[0][1], folder
    combined = {
        "schema": 1,
        "stage": stage,
        "cases": [case for _, outcomes in groups for case in outcomes["cases"]],
    }
    return suite, combined, folder


def check_strict_diagnostics(stdout_path, stderr_path):
    for path in (stdout_path, stderr_path):
        if path.is_file() and bringup_record(path) is not None:
            raise ValueError(f"strict build emitted a bring-up record in {path.name}")


def run_compiler(command, *, cwd, env, stdout_path, stderr_path, timeout=COMPILE_TIMEOUT, rejection=None):
    started = time.monotonic()
    with stdout_path.open("wb") as out, stderr_path.open("wb") as err:
        try:
            result = subprocess.run(
                [str(arg) for arg in command],
                cwd=cwd, env=env, stdout=out, stderr=err, timeout=timeout, check=False,
            )
        except subprocess.TimeoutExpired as exc:
            raise ValueError(f"compiler timed out after {timeout}s") from exc
    elapsed = round(time.monotonic() - started, 3)
    check_strict_diagnostics(stdout_path, stderr_path)
    expected = 1 if rejection is not None else 0
    if result.returncode != expected:
        tail = stderr_path.read_text(errors="replace").strip().splitlines()[:12]
        raise ValueError(f"compiler exit {result.returncode}, expected {expected}: " + " | ".join(tail))
    if rejection is not None and rejection.encode() not in stderr_path.read_bytes():
        raise ValueError(f"missing rejection diagnostic {rejection!r}")
    return elapsed


def verify_execution(binary, case, scratch, repeats):
    expected_stdout = (scratch["folder"] / case["stdout"]).read_bytes()
    wanted_status = -signal.SIGABRT if case["status"] == "abort" else case["status"]
    expected_stderr = case["stderr"]
    observed = []
    for index in range(repeats):
        with tempfile.TemporaryDirectory(dir=scratch["work"], prefix=f"run-{case['name']}-{index}-") as rundir:
            try:
                proc = subprocess.run(
                    [str(binary), *case["args"]],
                    input=case["stdin"].encode(),
                    env=case["env"],
                    cwd=rundir,
                    capture_output=True,
                    timeout=RUN_TIMEOUT,
                    check=False,
                )
            except subprocess.TimeoutExpired as exc:
                raise ValueError(f"{case['name']}: execution timed out after {RUN_TIMEOUT}s") from exc
            left = sorted(os.listdir(rundir))
        if proc.returncode != wanted_status:
            raise ValueError(
                f"{case['name']} run {index}: exit {proc.returncode}, expected {wanted_status} "
                f"(stderr={proc.stderr.decode(errors='replace')[:200]!r})"
            )
        if isinstance(expected_stderr, str):
            if proc.stderr.decode(errors="replace") != expected_stderr:
                raise ValueError(
                    f"{case['name']} run {index}: stderr differs: {proc.stderr!r} != {expected_stderr!r}"
                )
        else:
            for piece in expected_stderr["contains"]:
                if piece.encode() not in proc.stderr:
                    raise ValueError(
                        f"{case['name']} run {index}: stderr missing {piece!r}: {proc.stderr!r}"
                    )
        if proc.stdout != expected_stdout:
            raise ValueError(
                f"{case['name']} run {index}: stdout differs ({len(proc.stdout)} vs {len(expected_stdout)} bytes)"
            )
        if left:
            raise ValueError(f"{case['name']} run {index}: left files in working directory: {left}")
        observed.append({"status": proc.returncode, "stdout_sha256": sha256_bytes(proc.stdout)})
    return observed


def link_executable(objects, native_plan_path, executable, tools):
    libraries = native_links.load(native_plan_path) if native_plan_path.is_file() else []
    command = ["cc", *[str(o) for o in objects], *native_links.arguments(libraries, ()), "-lm", "-o", str(executable)]
    result = subprocess.run(command, capture_output=True, timeout=120, check=False)
    if result.returncode != 0:
        raise ValueError(f"link failed ({result.returncode}): {result.stderr.decode(errors='replace')[:500]}")
    return libraries


def run_lint_manifest(app, folder, lint_rel, work):
    manifest = folder / lint_rel
    plan = json.loads(manifest.read_text())
    source_core = plan.get("source_core", False)
    edition = plan.get("edition", "2024")
    results = []
    for index, case in enumerate(plan["cases"]):
        source = manifest.parent / case["path"]
        cfg = ["--cfg", case["cfg"]] if "cfg" in case else []
        args = [str(app), "--emit-types", f"--edition={edition}", *cfg]
        if source_core:
            args += ["--source-core", "lint_case@lintcase",
                     "--crate-name", "lint_case", "--crate-disambiguator", "lintcase"]
        args.append(str(source))
        proc = subprocess.run(args, capture_output=True, timeout=30, check=False)
        status = case["status"]
        lint = case["lint"]
        if proc.returncode != status:
            raise ValueError(
                f"lint {case['path']}#{index}: exit {proc.returncode}, expected {status}: "
                f"{proc.stderr.decode(errors='replace')[:300]}"
            )
        if lint and case["diagnostic"].encode() not in proc.stderr:
            raise ValueError(f"lint {case['path']}#{index}: missing diagnostic {case['diagnostic']!r}")
        if re.search(rb"^warning\[", proc.stderr, re.M):
            raise ValueError(f"lint {case['path']}#{index}: unexpected warning: {proc.stderr!r}")
        results.append({"case": f"{case['path']}#{index}", "status": proc.returncode, "passed": True})
    return results


def build_standalone_core(app, library, out_dir, tools, *, check_reproducibility=True):
    compiler_env = {**ENVIRONMENT}
    core_src = library / "core/src/lib.rs"

    def compile_core(label):
        run_dir = out_dir / label
        run_dir.mkdir(parents=True, exist_ok=True)
        cmd = [
            app, "--emit-lowir", "--cap-lints=allow", "--edition=2024",
            "--crate-type=lib", "--crate-name", "core",
            "--crate-disambiguator", CORE_DISAMBIGUATOR,
            "--source-core", CORE_IDENTITY,
            "--source-profile", "module-body-operations-v14",
            *SOURCE_LIMITS, *core_cfgs(),
            "--metadata-output", run_dir / "core.rgcrate",
            "--native-links-output", run_dir / "core.native-links.json",
            "-o", run_dir / "core.lowir",
            core_src,
        ]
        elapsed = run_compiler(
            cmd, cwd=library.parent, env=compiler_env,
            stdout_path=run_dir / "compile.stdout", stderr_path=run_dir / "compile.stderr",
        )
        return {
            "seconds": elapsed,
            "rgcrate_sha256": sha256_file(run_dir / "core.rgcrate"),
            "lowir_sha256": sha256_file(run_dir / "core.lowir"),
            "native_links_sha256": sha256_file(run_dir / "core.native-links.json"),
        }

    # The reproducibility run compiles beside the first; neither reads the other's output.
    labels = ("run-a", "run-b") if check_reproducibility else ("run-a",)
    with ThreadPoolExecutor(max_workers=len(labels)) as pool:
        runs = dict(zip(labels, pool.map(compile_core, labels)))
    if check_reproducibility:
        for key in ("rgcrate_sha256", "lowir_sha256", "native_links_sha256"):
            if runs["run-a"][key] != runs["run-b"][key]:
                raise ValueError(f"standalone core is not reproducible: {key} differs between run-a and run-b")
        # Clean duplicate run-b artifacts after verifying byte equality.
        for name in ("core.rgcrate", "core.lowir", "core.native-links.json"):
            (out_dir / "run-b" / name).unlink(missing_ok=True)
    run_a = out_dir / "run-a"
    core_obj = run_a / "core.o"
    backend.emit_object(run_a / "core.lowir", core_obj, tools)
    # Build minimal compiler_builtins loader metadata.
    builtins_src = out_dir / "loader-builtins.rs"
    builtins_src.write_text("#![feature(compiler_builtins)]\n#![compiler_builtins]\n#![no_std]\n")
    builtins_meta = out_dir / "loader-builtins.rgcrate"
    run_compiler(
        [
            app, "--emit-lowir", "--edition=2024",
            "--crate-type=lib", "--crate-name", "compiler_builtins",
            "--crate-disambiguator", "pa32_loader_builtins",
            "--source-client", CORE_IDENTITY,
            "--extern", f"core={run_a / 'core.rgcrate'}",
            "--metadata-output", builtins_meta,
            "-o", out_dir / "loader-builtins.lowir",
            builtins_src,
        ],
        cwd=out_dir, env=compiler_env,
        stdout_path=out_dir / "builtins.stdout", stderr_path=out_dir / "builtins.stderr",
    )
    return {
        "runs": runs,
        "core_meta": run_a / "core.rgcrate",
        "core_obj": core_obj,
        "builtins_meta": builtins_meta,
        "reproducible": check_reproducibility,
    }


def core_cfgs():
    """core's cfgs in F1's configuration of the std graph."""
    core, _, _ = hosted_configuration.guests()
    arguments = []
    whole.cfg(arguments, "--cfg", None, core["cfg"])
    return arguments


def hosted_path(library, path):
    """A path of F1's configuration, which names an assembled sources tree."""
    if path == hosted_configuration.BUILTINS_PATH:
        return hosted_configuration.BUILTINS
    relative = Path(path)
    if relative.parts[0] != "library":
        raise ValueError(f"hosted configuration path is outside the library: {path}")
    return library.joinpath(*relative.parts[1:])


PA35_BUILD_SCRIPTS = {
    "whole-graph-core-crates": (
        ("serde_core", "serde_core-1.0.228", "2021", ()),
    ),
    "whole-graph-alloc-crates": (
        ("zmij", "zmij-1.0.23", "2021", ()),
        ("serde_core", "serde_core-1.0.228", "2021", ("alloc",)),
        ("serde_json", "serde_json-1.0.151", "2021", ("alloc",)),
    ),
}


def prepare_script_outputs(strategy, app, vendor, work_dir):
    """Compile and run each crate's build.rs with RustGM (criterion F2)."""
    specs = PA35_BUILD_SCRIPTS.get(strategy, ())
    if not specs:
        return {}
    import grade_host_tools
    import host_tools

    results = {}
    rustc = grade_host_tools.pinned_rustc()
    for crate_name, folder_name, edition, features in specs:
        package = (vendor / folder_name).resolve(strict=True)
        entry = {"name": f"pa35-{crate_name}", "crate": folder_name,
                 "edition": edition, "features": list(features), "status": 0}
        relative = f"scripts/pa35-{crate_name}/build.rs"
        guest = {"name": "app", "edition": edition, "path": relative,
                 "cfg": grade_host_tools.feature_cfgs(features)}
        tool = host_tools.build(f"script-pa35-{crate_name}", [guest],
                                {relative: package / "build.rs"}, app,
                                timeout=COMPILE_TIMEOUT)
        run_dir = work_dir / f"script-{crate_name}"
        out_dir = run_dir / "out"
        out_dir.mkdir(parents=True, exist_ok=True)
        log = run_dir / "probes.jsonl"
        log.touch()
        env = grade_host_tools.script_environment(entry, package, out_dir, log, rustc)
        proc = subprocess.run([str(tool["executable"]["path"])], cwd=package, env=env,
                              capture_output=True, timeout=RUN_TIMEOUT, check=False)
        if proc.returncode != 0:
            raise ValueError(
                f"RustGM-built {crate_name}/build.rs failed (exit {proc.returncode}): "
                f"{proc.stderr.decode(errors='replace')[:400]}"
            )
        cfgs, variables = grade_host_tools.directives(proc.stdout.decode(errors="replace"))
        crate_env = grade_host_tools.crate_environment(entry, package, crate_name)
        crate_env.update(variables)
        if any(out_dir.rglob("*")):
            crate_env["OUT_DIR"] = str(grade_host_tools.generated_store(out_dir))
        results[crate_name] = {
            "cfgs": cfgs,
            "env": crate_env,
            "identity": tool["identity"],
            "executable_sha256": tool["executable"]["sha256"],
        }
    return results


def whole_graph_guests(strategy, library, vendor, script_outputs=None):
    """The session's guests, each with its features and recorded build-script
    output in its own scope (criterion F1): core's, alloc's, or std's graph."""
    script_outputs = script_outputs or {}
    _, hosted, _ = hosted_configuration.guests()
    names = [guest["name"] for guest in hosted]
    if strategy == "whole-graph-core-crates":
        hosted = hosted[:names.index("compiler_builtins") + 1]
    elif strategy not in ("whole-graph-std", "whole-graph-unicode"):
        hosted = hosted[:names.index("alloc") + 1]
    guests = [("--source-guest", f"{guest['name']}@{guest['edition']}={hosted_path(library, guest['path'])}")
              for guest in hosted]
    cfgs = core_cfgs()
    env = {**ENVIRONMENT}
    guest_cfgs = []
    for guest in hosted:
        whole.cfg(guest_cfgs, "--source-guest-cfg", guest["name"], guest["cfg"])
    for guest in hosted:
        for key, value in sorted(guest.get("env", {}).items()):
            guest_cfgs += ["--source-guest-env", f"{guest['name']}={key}={value}"]

    def add_crate(name, edition, root_path, features=()):
        guests.append(("--source-guest", f"{name}@{edition}={root_path}"))
        crate_cfgs = [f'feature="{feature}"' for feature in features]
        script = script_outputs.get(name, {})
        crate_cfgs += script.get("cfgs", [])
        whole.cfg(guest_cfgs, "--source-guest-cfg", name, crate_cfgs)
        for key, value in sorted(script.get("env", {}).items()):
            guest_cfgs.extend(("--source-guest-env", f"{name}={key}={value}"))

    if strategy == "whole-graph-core-crates":
        add_crate("itoa", "2021", f"{vendor}/itoa-1.0.18/src/lib.rs")
        add_crate("serde_core", "2021", f"{vendor}/serde_core-1.0.228/src/lib.rs")
    elif strategy == "whole-graph-alloc-crates":
        add_crate("itoa", "2021", f"{vendor}/itoa-1.0.18/src/lib.rs")
        add_crate("memchr", "2021", f"{vendor}/memchr-2.7.6/src/lib.rs")
        add_crate("zmij", "2021", f"{vendor}/zmij-1.0.23/src/lib.rs")
        add_crate("serde_core", "2021", f"{vendor}/serde_core-1.0.228/src/lib.rs", ("alloc",))
        add_crate("serde_json", "2021", f"{vendor}/serde_json-1.0.151/src/lib.rs", ("alloc",))
    elif strategy == "whole-graph-unicode":
        guests += [
            ("--source-guest", f"unicode_ident@2021={vendor}/unicode-ident-1.0.24/src/lib.rs"),
            ("--source-guest", f"tinyvec_macros@2018={vendor}/tinyvec_macros-0.1.1/src/lib.rs"),
            ("--source-guest", f"tinyvec@2018={vendor}/tinyvec-1.10.0/src/lib.rs"),
            ("--source-guest", f"unicode_normalization@2018={vendor}/unicode-normalization-0.1.25/src/lib.rs"),
        ]
        guest_cfgs += [
            "--source-guest-cfg", "unicode_ident",
            "--source-guest-cfg", "tinyvec_macros",
            "--source-guest-cfg", "tinyvec",
            "--source-guest-cfg", 'tinyvec=feature="alloc"',
            "--source-guest-cfg", 'tinyvec=feature="default"',
            "--source-guest-cfg", 'tinyvec=feature="tinyvec_macros"',
            "--source-guest-cfg", "unicode_normalization",
            "--source-guest-cfg", 'unicode_normalization=feature="default"',
            "--source-guest-cfg", 'unicode_normalization=feature="std"',
        ]
    flat_guests = [item for pair in guests for item in pair]
    return cfgs, flat_guests, guest_cfgs, env


def run_consumer_case(strategy, app, folder, case, work_root, tools, repeats, *,
                      core_ctx=None, library=None, vendor=None, script_outputs=None, keep_artifacts=False):
    name = case["name"]
    case_dir = work_root / name
    case_dir.mkdir(parents=True, exist_ok=True)
    source = folder / case["path"]
    lowir = case_dir / f"{name}.lowir"
    links = case_dir / f"{name}.native-links.json"
    obj = case_dir / f"{name}.o"
    exe = case_dir / name
    try:
        if strategy == "standalone-core":
            cmd = [
                app, "--emit-lowir", "--cap-lints=allow", "--edition=2024",
                "--crate-name", name.replace("-", "_"),
                "--crate-disambiguator", f"pa32_{name.replace('-', '_')}",
                "--source-client", CORE_IDENTITY,
                "--extern", f"core={core_ctx['core_meta']}",
                "--extern", f"compiler_builtins={core_ctx['builtins_meta']}",
                "--native-links-output", links,
                "-o", lowir, source,
            ]
            compile_s = run_compiler(
                cmd, cwd=folder, env={**ENVIRONMENT},
                stdout_path=case_dir / "compile.stdout", stderr_path=case_dir / "compile.stderr",
            )
            backend.emit_object(lowir, obj, tools)
            link_executable([obj, core_ctx["core_obj"]], links, exe, tools)
        else:
            cfgs, guests, guest_cfgs, env = whole_graph_guests(strategy, library, vendor, script_outputs)
            cmd = [
                app, "--emit-lowir", "--cap-lints=allow", "--edition=2024",
                "--crate-name", "core", "--crate-disambiguator", CORE_DISAMBIGUATOR,
                "--source-core", CORE_IDENTITY,
                *SOURCE_LIMITS, *cfgs,
                *guests,
                "--source-guest", f"app@2024={source}",
                *guest_cfgs,
                "--source-guest-cfg", "app",
                "--native-links-output", links,
                "-o", lowir,
                library / "core/src/lib.rs",
            ]
            rejection = case.get("compile_rejection")
            compile_s = run_compiler(
                cmd, cwd=folder, env=env, rejection=rejection,
                stdout_path=case_dir / "compile.stdout", stderr_path=case_dir / "compile.stderr",
            )
            if rejection is not None:
                return {
                    "name": name, "passed": True, "compile_seconds": compile_s,
                    "compile_rejection": rejection, "runs": [],
                }
            backend.emit_object(lowir, obj, tools)
            link_executable([obj], links, exe, tools)
        lowir_sha = sha256_file(lowir)
        links_sha = sha256_file(links) if links.is_file() else None
        runs = verify_execution(exe, case, {"folder": folder, "work": case_dir}, repeats)
        result = {
            "name": name, "passed": True, "compile_seconds": compile_s,
            "lowir_sha256": lowir_sha, "native_links_sha256": links_sha, "runs": runs,
        }
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        result = {"name": name, "passed": False, "error": str(error)}
    finally:
        if not keep_artifacts:
            for artifact in (lowir, obj, exe):
                artifact.unlink(missing_ok=True)
    return result


def whole_graph_digests(strategy, app, folder, case, work_root, library, vendor, script_outputs=None):
    """Compile one case again in its own directory; return the digests of what it wrote."""
    repro_dir = work_root / f"repro-{case['name']}"
    repro_dir.mkdir(parents=True, exist_ok=True)
    cfgs, guests, guest_cfgs, env = whole_graph_guests(strategy, library, vendor, script_outputs)
    lowir = repro_dir / "program.lowir"
    links = repro_dir / "program.native-links.json"
    cmd = [
        app, "--emit-lowir", "--cap-lints=allow", "--edition=2024",
        "--crate-name", "core", "--crate-disambiguator", CORE_DISAMBIGUATOR,
        "--source-core", CORE_IDENTITY,
        *SOURCE_LIMITS, *cfgs,
        *guests,
        "--source-guest", f"app@2024={folder / case['path']}",
        *guest_cfgs,
        "--source-guest-cfg", "app",
        "--native-links-output", links,
        "-o", lowir,
        library / "core/src/lib.rs",
    ]
    try:
        elapsed = run_compiler(
            cmd, cwd=folder, env=env,
            stdout_path=repro_dir / "compile.stdout", stderr_path=repro_dir / "compile.stderr",
        )
        return {"seconds": elapsed, "lowir_sha256": sha256_file(lowir),
                "native_links_sha256": sha256_file(links) if links.is_file() else None}
    finally:
        lowir.unlink(missing_ok=True)


def reproducibility(case, first_result, second):
    """Two independent compiles of one case must write identical bytes."""
    if (second["lowir_sha256"] != first_result["lowir_sha256"]
            or second["native_links_sha256"] != first_result["native_links_sha256"]):
        raise ValueError(f"reproducibility failed for {case['name']}: second compile differed from first")
    return {"case": case["name"], "reproducible": True, "seconds": second["seconds"],
            "lowir_sha256": second["lowir_sha256"]}


def run_stage(root, stage, app, *, jobs=2, repeats=3, selected=None, unit=None, rust_src=None,
              crate_cache=None, evidence_root=None, skip_repro=False, skip_core_hash=False):
    suite, groups, folder = load_groups(root, stage)
    if unit is not None:
        groups = [(g, o) for g, o in groups if g.get("unit") == unit]
        if not groups:
            raise ValueError(f"{stage}: unknown consumer unit: {unit}")
    app = Path(app).resolve(strict=True)
    tools = backend.load_tools(("cppgm",))
    library = setup_rust_src.ensure_rust_library(root, rust_src_override=rust_src, verify=not skip_core_hash)
    crate_list = setup_rust_src.PA35_ALL_CRATES if any(
        g["strategy"] in ("whole-graph-core-crates", "whole-graph-alloc-crates") for g, _ in groups
    ) else setup_rust_src.PA35_CRATES
    vendor = (
        setup_rust_src.ensure_vendor_crates(root, crates=crate_list, cache_dir=crate_cache)
        if suite.get("requires_pa35_crates")
        else None
    )
    if selected:
        all_names = {c["name"] for _, outcomes in groups for c in outcomes["cases"]}
        unknown = [name for name in selected if name not in all_names]
        if unknown:
            raise ValueError(f"{stage}: unknown consumer case(s): {', '.join(unknown)}")
    artifact_base = Path(evidence_root) if evidence_root else (Path(root).resolve() / "obj/tests")
    if not artifact_base.is_absolute():
        artifact_base = Path(root).resolve() / artifact_base
    out = artifact_base / stage / str(time.time_ns())
    out.mkdir(parents=True, exist_ok=True)
    started = time.monotonic()
    receipt = {
        "schema": 1,
        "stage": stage,
        "strategy": groups[0][0]["strategy"] if len(groups) == 1 else "grouped",
        "app": str(app),
        "app_sha256": sha256_file(app),
        "scope": "filtered" if selected or unit or skip_repro or skip_core_hash or repeats != 3 else "full",
        "library": str(library),
        "repeats": repeats,
        "cases": [],
    }
    if len(groups) > 1:
        receipt["groups"] = []
    core_ctx = None
    total_cases = 0
    total_passed = 0
    extra_ok = True
    try:
        lint_rel = suite.get("lint_manifest")
        lints_done = False
        for group_index, (group, outcomes) in enumerate(groups):
            strategy = group["strategy"]
            cases = outcomes["cases"]
            if selected:
                wanted = set(selected)
                cases = [c for c in cases if c["name"] in wanted]
                if not cases:
                    continue
            total_cases += len(cases)
            group_label = group.get("unit") or strategy
            group_work = out if len(groups) == 1 else (out / f"group-{group_index}-{group_label}")
            group_work.mkdir(parents=True, exist_ok=True)
            script_outputs = prepare_script_outputs(strategy, app, vendor, group_work / "build-scripts")
            if strategy == "standalone-core":
                print(f"{stage}: building standalone core ({'2x reproducibility' if not skip_repro else '1x'})...", flush=True)
                core_ctx = build_standalone_core(
                    app, library, group_work / "core", tools, check_reproducibility=not skip_repro
                )
                receipt["core"] = {
                    "runs": core_ctx["runs"],
                    "reproducible": core_ctx["reproducible"],
                }
                print(
                    f"{stage}: standalone core OK ({core_ctx['runs']['run-a']['seconds']:.2f}s"
                    + (f", run-b {core_ctx['runs']['run-b']['seconds']:.2f}s byte-identical" if not skip_repro else "")
                    + ")",
                    flush=True,
                )

            def worker(case, _strategy=strategy, _work=group_work, _scripts=script_outputs):
                return run_consumer_case(
                    _strategy, app, folder, case, _work / "consumers", tools, repeats,
                    core_ctx=core_ctx, library=library, vendor=vendor, script_outputs=_scripts,
                )

            repro_name = group.get("reproducibility_case")
            repro_case = (next((c for c in cases if c["name"] == repro_name), None)
                          if repro_name and not skip_repro and strategy != "standalone-core" and not selected else None)
            with ThreadPoolExecutor(max_workers=jobs) as pool:
                second = (pool.submit(whole_graph_digests, strategy, app, folder, repro_case, group_work,
                                      library, vendor, script_outputs)
                          if repro_case else None)
                lints_future = (pool.submit(run_lint_manifest, app, folder, lint_rel, out)
                                if lint_rel and not lints_done else None)
                results = list(pool.map(worker, cases))
                second_result = None
                second_error = None
                if second is not None:
                    try:
                        second_result = second.result()
                    except (OSError, ValueError, subprocess.SubprocessError) as error:
                        second_error = error
                lint_rows = None
                lint_error = None
                if lints_future is not None:
                    try:
                        lint_rows = lints_future.result()
                    except ValueError as error:
                        lint_error = error
                    lints_done = True
            receipt["cases"].extend(results)
            group_passed = 0
            for row in results:
                if row["passed"]:
                    group_passed += 1
                    total_passed += 1
                    print(f"{stage}/{row['name']}: PASS ({row['compile_seconds']:.2f}s)", flush=True)
                else:
                    print(f"{stage}/{row['name']}: FAIL — {row['error']}", flush=True)

            group_repro = None
            first_row = next((r for r in results if r["name"] == repro_name and r["passed"]), None)
            if repro_case is not None and first_row is not None:
                try:
                    if second_error is not None:
                        raise second_error
                    group_repro = reproducibility(repro_case, first_row, second_result)
                    print(f"{stage}/reproducibility ({repro_name}): PASS", flush=True)
                except (OSError, ValueError, subprocess.SubprocessError) as error:
                    group_repro = {"case": repro_name, "reproducible": False, "error": str(error)}
                    print(f"{stage}/reproducibility ({repro_name}): FAIL — {error}", flush=True)
                    extra_ok = False
            if len(groups) == 1:
                if group_repro is not None:
                    receipt["reproducibility"] = group_repro
                if script_outputs:
                    receipt["build_scripts"] = script_outputs
            else:
                receipt["groups"].append({
                    "unit": group_label,
                    "strategy": strategy,
                    "passed": group_passed == len(cases) and (group_repro is None or group_repro.get("reproducible", False)),
                    "build_scripts": script_outputs,
                    "reproducibility": group_repro,
                })
            if lint_rows is not None:
                receipt["lints"] = {"passed": True, "cases": lint_rows}
                print(f"{stage}/lints: PASS ({len(lint_rows)}/{len(lint_rows)})", flush=True)
            elif lint_error is not None:
                receipt["lints"] = {"passed": False, "error": str(lint_error)}
                print(f"{stage}/lints: FAIL — {lint_error}", flush=True)
                extra_ok = False
        receipt["passed"] = total_passed == total_cases and extra_ok
        receipt["total_seconds"] = round(time.monotonic() - started, 3)
    finally:
        if core_ctx is not None:
            for artifact in (core_ctx["core_obj"], core_ctx["core_meta"],
                             core_ctx["core_meta"].with_suffix(".lowir"), core_ctx["builtins_meta"]):
                artifact.unlink(missing_ok=True)
        (out / "results.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(f"{stage}: {total_passed}/{total_cases} consumers passed in {receipt.get('total_seconds', 0):.1f}s")
    print(f"Evidence: {out}")
    return receipt.get("passed", False)


def main():
    quiet_crash_reports()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", choices=("pa32", "pa33", "pa35", "pa36"))
    parser.add_argument("--app", default=str(ROOT / "dev/rustgm"))
    parser.add_argument("--jobs", type=int, default=int(os.environ.get("RUSTGM_TEST_JOBS", "2")))
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--case", dest="cases", action="append", help="run only selected consumer name(s)")
    parser.add_argument("--unit", help="run only one consumer group unit (e.g. core-crates, alloc-crates)")
    parser.add_argument("--rust-src", type=Path, help="override pinned Rust 1.98.0 library path")
    parser.add_argument("--crate-cache", type=Path, help="override .crate cache directory for PA35")
    parser.add_argument("--evidence-root", type=Path, help="store receipts under this directory")
    parser.add_argument("--skip-reproducibility", action="store_true")
    parser.add_argument("--skip-core-hash", action="store_true")
    args = parser.parse_args()
    if args.jobs < 1 or args.repeats < 1:
        parser.error("jobs and repeats must be positive")
    try:
        ok = run_stage(
            ROOT, args.stage, args.app,
            jobs=args.jobs, repeats=args.repeats, selected=args.cases, unit=args.unit,
            rust_src=args.rust_src, crate_cache=args.crate_cache,
            evidence_root=args.evidence_root,
            skip_repro=args.skip_reproducibility, skip_core_hash=args.skip_core_hash,
        )
        return 0 if ok else 1
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        print(f"consumer grading error: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
