#!/usr/bin/env python3
"""PA46 reproducible self-hosting driver (modeled on CPPGM PA35 inception).

Works in both the maintainer repository (`dev/`) and exported student
repositories (`src/` + root `Cargo.toml`).

Stages:
  0. Stage 0 (seed): built once by pinned rustc (`cargo build --release --locked`).
  1. Stage 1 (self): Stage 0 compiles the frozen whole-graph source inventory
     (original Rust 1.98.0 core/alloc/std + locked dependencies + compiler) in
     strict mode with zero bring-up records, linked through CPPGM.
  2. Verification ladder: Stage 1 runs earlier assignment oracle suites via
     `RUSTGM_TEST_APP` (all active suites for acceptance, PA1-PA24 for the short check).
  3. Stage 2 (inception): Stage 1 compiles the exact same frozen graph and
     links with the exact same CPPGM and linker pins.
  4. Byte comparison: Stage 1 and Stage 2 native objects and linked compiler
     executables at -O3 must match byte for byte (`MATCH rustgm`).
  5. Negative controls: verify perturbed stage output and nonzero bring-up
     records are rejected by the strict comparison and receipt checks.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

import build_self_hosting as whole
import compare_self_hosting as cmp_stages
import hosted_configuration
from host_process import digest
import link_self_hosting as link_stage
import setup_rust_src
import self_host_cache as cache
import self_host_ladder

ROOT = Path(__file__).resolve().parents[1]
GRADED_OPTIMIZATION = 3

STDLIB_LIBRARY_SUBTREES = (
    "core",
    "stdarch",
    "portable-simd",
    "alloc",
    "unwind",
    "std_detect",
    "panic_abort",
    "backtrace",
    "std",
)
STDLIB_VENDOR_CRATES = (
    "cfg-if-1.0.4",
    "libc-0.2.185",
    "hashbrown-0.17.1",
    "rustc-demangle-0.1.27",
)
def stdlib_base():
    """The std graph in F1's configuration: each crate's planned features and
    the sysroot's recorded build-script output, in that crate's own scope."""
    core, guests, _ = hosted_configuration.guests()
    return {"core": core, "guests": guests}


def maintainer_configuration(root):
    """The std graph, then RustGM's own crates from `pa46/configuration.json`."""
    own = json.loads((Path(root) / "pa46/configuration.json").read_text())
    base = stdlib_base()
    return {"core": base["core"], "guests": [*base["guests"], *own["guests"]]}


def is_maintainer_repo(root):
    return (Path(root) / "dev/Cargo.toml").is_file()


def default_stage0(root):
    root = Path(root).resolve()
    if env_stage0 := os.environ.get("RUSTGM_STAGE0"):
        return Path(env_stage0).resolve()
    if is_maintainer_repo(root):
        return root / "obj/rust/release/rustgm"
    return root / "obj/student/release/rustgm"


def default_linker():
    linker = os.environ.get("RUSTGM_LINKER") or shutil.which("cc")
    if not linker:
        raise ValueError("host C linker `cc` not found; set RUSTGM_LINKER")
    return Path(linker).resolve(strict=True)


def copy_tree_regular(src, dst, *, cargo_target=None):
    """Freeze regular files, including Rust modules named target."""
    src = Path(src).resolve(strict=True)
    outputs = {src / "target"} if (src / "Cargo.toml").is_file() else set()
    if cargo_target is not None:
        outputs.add(Path(cargo_target).resolve())
    dst = Path(dst)
    dst.mkdir(parents=True, exist_ok=True)
    for directory, dirs, files in os.walk(src, followlinks=False):
        dirs[:] = sorted(d for d in dirs if d not in (".git", "__pycache__")
                         and Path(directory) / d not in outputs)
        rel = Path(directory).relative_to(src)
        target_dir = dst / rel
        target_dir.mkdir(parents=True, exist_ok=True)
        for name in sorted(files):
            if name == ".rustgm-verified-sha256":
                continue
            source_file = Path(directory) / name
            if source_file.is_symlink():
                continue
            target_file = target_dir / name
            shutil.copyfile(source_file, target_file)
            mode = 0o755 if (source_file.stat().st_mode & 0o111) else 0o644
            target_file.chmod(mode)


def discover_student_configuration(root, sources_dir):
    """Derive a PA46 configuration from a student's Cargo.toml / Cargo.lock."""
    custom = root / "pa46/student-configuration.json"
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--manifest-path", str(root / "Cargo.toml"),
         "--locked", "--format-version", "1"],
        cwd=root, text=True, timeout=60,
    ))
    packages = {pkg["id"]: pkg for pkg in metadata["packages"]}
    resolve = metadata["resolve"]
    nodes = {node["id"]: node for node in resolve["nodes"]}
    root_id = resolve["root"]
    if not root_id:
        raise ValueError("student Cargo.toml has no root package")
    # Topological post-order over normal target dependencies.
    order, visiting, visited = [], set(), set()

    def visit(pkg_id):
        if pkg_id in visited:
            return
        if pkg_id in visiting:
            raise ValueError(f"dependency cycle involving {pkg_id}")
        visiting.add(pkg_id)
        for dep in nodes[pkg_id]["deps"]:
            kinds = dep.get("dep_kinds", [])
            if not kinds or any(k.get("kind") is None for k in kinds):
                visit(dep["pkg"])
        visiting.remove(pkg_id)
        visited.add(pkg_id)
        order.append(pkg_id)

    visit(root_id)
    base = stdlib_base()
    guests = list(base["guests"])
    vendor_dst = sources_dir / "vendor"
    for pkg_id in order:
        if pkg_id == root_id:
            continue
        pkg = packages[pkg_id]
        lib_target = next(
            (t for t in pkg["targets"] if any(k in ("lib", "rlib") for k in t["kind"])),
            None,
        )
        if lib_target is None:
            continue
        pkg_root = Path(pkg["manifest_path"]).parent
        folder_name = f"{pkg['name']}-{pkg['version']}"
        copy_tree_regular(pkg_root, vendor_dst / folder_name, cargo_target=metadata["target_directory"])
        rel_src = Path(lib_target["src_path"]).relative_to(pkg_root).as_posix()
        features = sorted(nodes[pkg_id].get("features", []))
        guests.append({
            "name": lib_target["name"].replace("-", "_"),
            "edition": lib_target.get("edition", pkg.get("edition", "2024")),
            "path": f"vendor/{folder_name}/{rel_src}",
            "cfg": [f'feature="{feat}"' for feat in features],
        })
    root_pkg = packages[root_id]
    root_features = [f'feature="{feat}"' for feat in sorted(nodes[root_id].get("features", []))]
    copy_tree_regular(root / "src", sources_dir / "src", cargo_target=metadata["target_directory"])
    if custom.is_file():
        return json.loads(custom.read_text())
    lib_target = next(
        (t for t in root_pkg["targets"] if any(k in ("lib", "rlib") for k in t["kind"])),
        None,
    )
    if lib_target is not None:
        rel_lib = Path(lib_target["src_path"]).relative_to(root).as_posix()
        guests.append({
            "name": lib_target["name"].replace("-", "_"),
            "edition": lib_target.get("edition", root_pkg.get("edition", "2024")),
            "path": rel_lib,
            "cfg": root_features,
        })
    bin_target = next(
        (t for t in root_pkg["targets"] if "bin" in t["kind"] and t["name"] == "rustgm"),
        next((t for t in root_pkg["targets"] if "bin" in t["kind"]), None),
    )
    if bin_target is None:
        raise ValueError("student Cargo.toml defines no binary target")
    rel_bin = Path(bin_target["src_path"]).relative_to(root).as_posix()
    guests.append({
        "name": "app",
        "edition": bin_target.get("edition", root_pkg.get("edition", "2024")),
        "path": rel_bin,
        "cfg": root_features,
    })
    return {"core": base["core"], "guests": guests}


def assemble_sources(root, work_dir, *, rust_src=None, crate_cache=None, skip_core_hash=False):
    root = Path(root).resolve()
    work_dir = Path(work_dir).resolve()
    sources = work_dir / "sources"
    config_path = work_dir / "configuration.json"
    if sources.exists():
        shutil.rmtree(sources)
    sources.mkdir(parents=True, exist_ok=True)
    library = setup_rust_src.ensure_rust_library(root, rust_src_override=rust_src, verify=not skip_core_hash)
    hosted_configuration.assemble(sources, library=library)
    if is_maintainer_repo(root):
        vendor = setup_rust_src.ensure_vendor_crates(root, cache_dir=crate_cache)
        for name, version, _ in setup_rust_src.PA37_CRATES:
            folder = f"{name}-{version}"
            copy_tree_regular(vendor / folder, sources / "vendor" / folder)
        copy_tree_regular(root / "dev/src", sources / "dev/src")
        copy_tree_regular(root / "dev/bin", sources / "dev/bin")
        # The executable supplies the dynamic object adapter. Freeze it even
        # for the text transport, since it is part of the compiler being built.
        adapter = Path("dev/backend-bridge/src/ffi.rs")
        (sources / adapter).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(root / adapter, sources / adapter)
        config = maintainer_configuration(root)
    else:
        config = discover_student_configuration(root, sources)
    config_path.write_text(json.dumps(config, indent=2) + "\n")
    return sources, config_path, config


def build_stage0(root):
    root = Path(root).resolve()
    if is_maintainer_repo(root):
        cmd = ["cargo", "build", "--manifest-path", str(root / "dev/Cargo.toml"), "--release", "--locked"]
        env = {**os.environ, "CARGO_TARGET_DIR": str(root / "obj/rust"), "CARGO_INCREMENTAL": "0"}
    else:
        cmd = ["cargo", "build", "--release", "--locked"]
        env = {**os.environ, "CARGO_TARGET_DIR": str(root / "obj/student")}
    subprocess.run(cmd, cwd=root, env=env, check=True)
    return default_stage0(root)


def do_freeze(root, work_dir, stage0, linker, *, artifact, optimization,
              rust_src=None, crate_cache=None, skip_core_hash=False):
    """Resolve all live inputs before retiring even the preceding source snapshot."""
    work_dir = Path(work_dir).resolve()
    work_dir.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=work_dir, prefix=".freeze-") as tmp:
        sources, config_path, config = assemble_sources(
            root, tmp, rust_src=rust_src, crate_cache=crate_cache, skip_core_hash=skip_core_hash
        )
        profile = {"artifact": artifact, "optimization": optimization}
        graph = whole.freeze(config, sources, stage0, linker, Path(tmp) / "graph.json", bootstrap=profile)
        identity = cache.build_identity(Path(root), graph, stage0, linker)
        cache.remove(work_dir / "sources")
        sources.rename(work_dir / "sources")
        config_path.replace(work_dir / "configuration.json")
        (Path(tmp) / "graph.json").replace(work_dir / "graph.json")
        cache.publish(work_dir / "inputs.json", {"seed": str(stage0), "identity": identity})
    return work_dir / "sources", work_dir / "graph.json", graph


def do_stage1(root, work_dir, stage0, linker, *, artifact='lowir', optimization=GRADED_OPTIMIZATION, timeout=1800,
              rust_src=None, crate_cache=None, skip_core_hash=False, force=False):
    stage0 = Path(stage0).resolve(strict=True)
    linker = Path(linker).resolve(strict=True)
    work_dir = Path(work_dir).resolve()
    _, _, graph = do_freeze(
        root, work_dir, stage0, linker, artifact=artifact, optimization=optimization,
        rust_src=rust_src, crate_cache=crate_cache, skip_core_hash=skip_core_hash,
    )
    identity = json.loads((work_dir / "inputs.json").read_bytes())["identity"]
    return cache.stage(work_dir, 1, stage0, graph["stage0_sha256"], linker, identity, timeout, force=force)


def do_stage2(work_dir, linker, *, artifact='lowir', optimization=GRADED_OPTIMIZATION, timeout=3600,
              force=False):
    work_dir = Path(work_dir).resolve()
    linker = Path(linker).resolve(strict=True)
    graph = json.loads((work_dir / "graph.json").read_bytes())
    if whole.bootstrap_profile(graph) != {"artifact": artifact, "optimization": optimization}:
        raise ValueError("stage 2 must use the frozen stage 1 artifact and optimization profile")
    inputs = json.loads((work_dir / "inputs.json").read_bytes())
    seed = Path(inputs["seed"])
    if (digest(seed) != graph["stage0_sha256"]
            or whole.fingerprint(whole.inventory(work_dir / "sources")) != graph["source_sha256"]):
        raise ValueError("stage 1 seed or source snapshot changed")
    first = work_dir / "stage1"
    target, sha = cache.verify_target(first / "target", seed, graph)
    link = cache.verify_link(first / "native", target, sha, linker)
    compiler = link["linked_compiler"]
    return cache.stage(work_dir, 2, Path(compiler["path"]), compiler["sha256"], linker,
                       inputs["identity"], timeout, force=force)


def do_compare(work_dir):
    work_dir = Path(work_dir).resolve()
    result = cmp_stages.compare(
        work_dir / "stage1/target",
        work_dir / "stage2/target",
        work_dir / "stage1/native/rustgm",
        work_dir / "stage2/native/rustgm",
    )
    linked = result["linked_compiler"]
    print(f"MATCH rustgm: {work_dir / 'stage2/native/rustgm'} ({linked['bytes']} bytes, sha256={linked['sha256']})")
    return result


def do_ladder(root, work_dir, stages, *, jobs=4, evidence_root=None, app=None, receipt_name="ladder-receipt.json",
              graded=False, force=False):
    root = Path(root).resolve()
    work_dir = Path(work_dir).resolve()
    stage1_bin = Path(app).resolve(strict=True) if app is not None else (work_dir / "stage1/native/rustgm")
    if not stage1_bin.is_file():
        raise ValueError(f"missing stage 1 executable: {stage1_bin}; run `stage1` first")
    ev_root = Path(evidence_root) if evidence_root else (work_dir / "ladder-tests")
    plan = [(f"text:{stage}", [
        sys.executable, str(root / "scripts/course.py"), stage, "--app", str(stage1_bin),
        "--jobs", str(jobs), "--evidence-root", str(ev_root),
    ]) for stage in stages]
    if not graded and receipt_name == "ladder-receipt.json":
        receipt_name = "ladder-progress.json"
    return self_host_ladder.run(root, work_dir, stage1_bin, plan, work_dir / receipt_name,
                                graded=graded, force=force, text_ladder=True)


def full_ladder_plan(root, stage1_bin, work_dir, *, jobs=2,
                     include_native=True, include_workloads=True,
                     include_host_tools=True, include_hosted=True):
    """Build the ordered F4 verification command list covering every active suite."""
    root = Path(root).resolve()
    stage1_bin = Path(stage1_bin).resolve()
    ev_root = Path(work_dir).resolve() / "full-ladder"
    stages = json.loads((root / "assignments.json").read_text())["stages"]
    active = [s for s in stages if s.get("status") != "planned"]
    text_stages = [
        s["path"] for s in active
        if s.get("suite_kind", "text") == "text"
    ]
    consumer_stages = [s["path"] for s in active if s.get("suite_kind") == "consumers"]
    host_tool_stages = [s["path"] for s in active if s.get("suite_kind") == "host-tools"]
    cargo_stages = [s["path"] for s in active if s.get("suite_kind") == "cargo"]

    checks = []
    for stage in text_stages:
        checks.append((
            f"text:{stage}",
            [sys.executable, str(root / "scripts/course.py"), stage,
             "--app", str(stage1_bin), "--jobs", str(jobs),
             "--evidence-root", str(ev_root / "course")],
        ))
    if include_workloads:
        for stage in consumer_stages:
            checks.append((
                f"consumers:{stage}",
                [sys.executable, str(root / "scripts/grade_consumers.py"), stage,
                 "--app", str(stage1_bin), "--jobs", str(jobs),
                 "--evidence-root", str(ev_root / "consumers")],
            ))
        if (root / "scripts/grade_pa34_driver.py").is_file():
            checks.append((
                "driver:pa34",
                [sys.executable, str(root / "scripts/grade_pa34_driver.py"),
                 "--app", str(stage1_bin)],
            ))
        if (root / "scripts/check_host_graph.py").is_file() and is_maintainer_repo(root):
            checks.append((
                "host-graph:archive",
                [sys.executable, str(root / "scripts/check_host_graph.py"),
                 "--app", str(stage1_bin), "--out", str(ev_root / "host-graph-archive")],
            ))
            checks.append((
                "host-graph:local",
                [sys.executable, str(root / "scripts/check_host_graph.py"),
                 "--local", "--app", str(stage1_bin), "--out", str(ev_root / "host-graph-local")],
            ))
    if include_host_tools:
        for stage in host_tool_stages:
            checks.append((
                f"host-tools:{stage}",
                [sys.executable, str(root / "scripts/grade_host_tools.py"),
                 "--stage", stage, "--app", str(stage1_bin), "--jobs", str(jobs),
                 "--evidence-root", str(ev_root / "host-tools")],
            ))
        # Cargo drives the stage 1 compiler as rustc (PA45).
        for stage in cargo_stages:
            checks.append((
                f"cargo:{stage}",
                [sys.executable, str(root / "scripts/grade_cargo.py"),
                 "--app", str(stage1_bin), "--jobs", str(jobs),
                 "--evidence-root", str(ev_root / "cargo")],
            ))
    if include_native and (root / "scripts/check_native.py").is_file():
        for stage in text_stages:
            manifest_path = root / stage / "tests/manifest.json"
            if not manifest_path.is_file():
                continue
            cases = json.loads(manifest_path.read_text()).get("cases", [])
            if any("native" in case for case in cases):
                checks.append((
                    f"native:{stage}",
                    [sys.executable, str(root / "scripts/check_native.py"), stage,
                     "--app", str(stage1_bin), "--jobs", str(jobs)],
                ))
    if include_hosted:
        active_set = {s["path"] for s in active}
        if "pa40" in active_set and (root / "scripts/check_pa40_unwind.py").is_file():
            checks.append((
                "hosted:pa40-unwind",
                [sys.executable, str(root / "scripts/check_pa40_unwind.py"),
                 "--app", str(stage1_bin)],
            ))
        if "pa41" in active_set and (root / "scripts/check_pa41_editions.py").is_file():
            checks.append((
                "hosted:pa41-editions",
                [sys.executable, str(root / "scripts/check_pa41_editions.py"),
                 "--app", str(stage1_bin)],
            ))
        if "pa42" in active_set and (root / "scripts/check_export_census.py").is_file():
            checks.append((
                "hosted:pa42-target-intrinsics",
                [sys.executable, str(root / "scripts/check_export_census.py"),
                 "--target-intrinsics", "--hosted", "std", "--check-target-profile",
                 "--app", str(stage1_bin), "--out", str(ev_root / "pa42-target-profile")],
            ))
            checks.append((
                "hosted:pa42-fixtures",
                [sys.executable, str(root / "scripts/check_hosted_fixture.py"),
                 "--assignment", "pa42", "--run-supported", "--out", str(ev_root / "pa42-hosted"),
                 "--app", str(stage1_bin)],
            ))
        if "pa43" in active_set and (root / "scripts/check_pa43_hosted.py").is_file():
            checks.append((
                "hosted:pa43-async",
                [sys.executable, str(root / "scripts/check_pa43_hosted.py"),
                 "--app", str(stage1_bin), "--out", str(ev_root / "pa43-hosted")],
            ))
        if "pa44" in active_set and (root / "scripts/check_pa44_source_transport.py").is_file():
            checks.append((
                "hosted:pa44-fixtures",
                [sys.executable, str(root / "scripts/check_hosted_fixture.py"),
                 "--assignment", "pa44", "--app", str(stage1_bin), "--out", str(ev_root / "pa44-hosted")],
            ))
            checks.append((
                "hosted:pa44-source-transport",
                [sys.executable, str(root / "scripts/check_pa44_source_transport.py"),
                 "--app", str(stage1_bin), "--out", str(ev_root / "pa44-source-transport")],
            ))
        if "pa46" in active_set and (root / "scripts/check_hosted_fixture.py").is_file():
            checks.append((
                "hosted:pa46-fixtures",
                [sys.executable, str(root / "scripts/check_hosted_fixture.py"),
                 "--assignment", "pa46", "--app", str(stage1_bin), "--out", str(ev_root / "pa46-hosted")],
            ))
    return checks


def prepare_ladder_sources(root, checks):
    """Finish installing shared inputs before any grader fingerprints them."""
    labels = {label for label, _ in checks}
    consumers = any(label.startswith("consumers:") for label in labels)
    hosts = {stage for stage in setup_rust_src.HOST_TOOL_CRATES if f"host-tools:{stage}" in labels}
    cargo = "cargo:pa45" in labels
    if consumers or hosts or cargo:
        setup_rust_src.ensure_rust_library(root)
    # PA32 and PA33 fingerprint the same vendor tree that PA37 and the
    # host-tool checks use. A fresh installation must not change it mid-run.
    crates = dict.fromkeys(setup_rust_src.PA37_ALL_CRATES if "consumers:pa37" in labels else ())
    for stage in sorted(hosts):
        crates.update(dict.fromkeys(setup_rust_src.HOST_TOOL_CRATES[stage]))
    if cargo:
        # PA45's crates.io graph, as attributed for it.
        sources = json.loads((root / "third_party/sources.json").read_bytes())
        crates.update(dict.fromkeys((entry["name"], entry["version"], entry["sha256"])
                                    for entry in sources.get("crates", [])
                                    if entry.get("owning_assignment") == "pa45"))
    if crates:
        setup_rust_src.ensure_vendor_crates(
            root, crates=tuple(crates), cache_dir=os.environ.get("RUSTGM_CRATE_CACHE")
        )


def do_full_ladder(root, work_dir, *, jobs=2, app=None, receipt_name="full-ladder-receipt.json",
                   graded=False, force=False, include_native=True, include_workloads=True,
                   include_host_tools=True, include_hosted=True):
    """Criterion F4: run every active text, consumer, driver, host-tool, native and hosted suite."""
    root = Path(root).resolve()
    work_dir = Path(work_dir).resolve()
    stage1_bin = Path(app).resolve(strict=True) if app is not None else (work_dir / "stage1/native/rustgm")
    if not stage1_bin.is_file():
        raise ValueError(f"missing stage 1 executable: {stage1_bin}; run `stage1` first")
    ev_root = work_dir / "full-ladder"
    cache.remove(ev_root)
    ev_root.mkdir(parents=True)
    checks = full_ladder_plan(
        root, stage1_bin, work_dir, jobs=jobs,
        include_native=include_native, include_workloads=include_workloads,
        include_host_tools=include_host_tools, include_hosted=include_hosted,
    )
    prepare_ladder_sources(root, checks)
    if not graded:
        receipt_name = "full-ladder-progress.json"
    return self_host_ladder.run(root, work_dir, stage1_bin, checks, work_dir / receipt_name,
                                graded=graded, force=force)


def parse_bridge_directives(stdout):
    """Parse cargo:: build-script directives emitted by dev/backend-bridge/build.rs."""
    search, libraries, envs = [], [], {}
    for raw in stdout.splitlines():
        line = raw.strip()
        for prefix in ("cargo::", "cargo:"):
            if not line.startswith(prefix):
                continue
            rest = line[len(prefix):]
            if rest.startswith("error="):
                raise ValueError(f"backend-bridge build.rs error: {rest[len('error='):]}")
            if rest.startswith("rustc-link-search="):
                spec = rest[len("rustc-link-search="):]
                _, sep, folder = spec.partition("=")
                search.append(folder if sep else spec)
            elif rest.startswith("rustc-link-lib="):
                spec = rest[len("rustc-link-lib="):]
                kind, sep, name = spec.partition("=")
                libraries.append({"kind": kind if sep else "dylib", "name": name if sep else spec})
            elif rest.startswith("rustc-env="):
                key, sep, value = rest[len("rustc-env="):].partition("=")
                if not sep or not key:
                    raise ValueError(f"malformed backend-bridge rustc-env: {line}")
                envs[key] = value
            break
    if not search or not any(lib["name"] == "urc_c_api" and lib["kind"] == "static" for lib in libraries):
        raise ValueError(f"backend-bridge build.rs omitted urc_c_api linkage: search={search}, libs={libraries}")
    return search, libraries, envs


def do_bridge(root, work_dir, compiler, linker, *, optimization=GRADED_OPTIMIZATION, timeout=1800,
              jobs=4, rust_src=None, crate_cache=None, skip_core_hash=False, ladder_through=24):
    """Criterion F3: build dev/backend-bridge (build.rs + rustgm-inprocess + handshake) with `compiler`."""
    import backend
    import host_tools

    root = Path(root).resolve()
    work_dir = Path(work_dir).resolve()
    compiler = Path(compiler).resolve(strict=True)
    linker = Path(linker).resolve(strict=True)
    if not is_maintainer_repo(root):
        raise ValueError("dev/backend-bridge self-hosting requires the maintainer repository")

    bridge_dir = work_dir / "bridge"
    if bridge_dir.exists():
        shutil.rmtree(bridge_dir)
    bridge_dir.mkdir(parents=True)

    # 1. Compile and execute dev/backend-bridge/build.rs with `compiler` (no rustc).
    print(f"F3 bridge: compiling dev/backend-bridge/build.rs with {compiler}...", flush=True)
    rel_script = "scripts/backend-bridge/build.rs"
    script_tool = host_tools.build(
        "script-backend-bridge",
        [{"name": "app", "edition": "2024", "path": rel_script, "cfg": []}],
        {rel_script: root / "dev/backend-bridge/build.rs"},
        compiler,
        timeout=timeout,
    )
    script_env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "LANG": "C.UTF-8",
        "CARGO_MANIFEST_DIR": str(root / "dev/backend-bridge"),
    }
    script_run = subprocess.run(
        [str(script_tool["executable"]["path"])],
        cwd=root / "dev/backend-bridge",
        env=script_env,
        capture_output=True,
        text=True,
        timeout=60,
        check=False,
    )
    if script_run.returncode != 0:
        raise ValueError(
            f"backend-bridge build.rs failed (exit {script_run.returncode}): {script_run.stderr[:400]}"
        )
    search, libraries, envs = parse_bridge_directives(script_run.stdout)
    (bridge_dir / "build-script.stdout").write_text(script_run.stdout)

    # 2. Assemble sources including dev/backend-bridge/{src,bin}.
    sources, _, base_config = assemble_sources(
        root, bridge_dir, rust_src=rust_src, crate_cache=crate_cache, skip_core_hash=skip_core_hash
    )
    copy_tree_regular(root / "dev/backend-bridge/src", sources / "dev/backend-bridge/src")
    copy_tree_regular(root / "dev/backend-bridge/bin", sources / "dev/backend-bridge/bin")

    base_guests = [g for g in base_config["guests"] if g["name"] != "app"]
    bridge_lib = {
        "name": "rustgm_backend_bridge",
        "edition": "2024",
        "path": "dev/backend-bridge/src/lib.rs",
        "cfg": ["bridge_handshake"],
        "env": envs,
    }
    built = {}
    for bin_name, bin_path in (
        ("rustgm-bridge-handshake", "dev/backend-bridge/bin/handshake.rs"),
        ("rustgm-inprocess", "dev/backend-bridge/bin/inprocess.rs"),
    ):
        bin_dir = bridge_dir / bin_name
        bin_dir.mkdir(parents=True)
        cfg = {
            "core": base_config["core"],
            "guests": [
                *base_guests,
                bridge_lib,
                {"name": "app", "edition": "2024", "path": bin_path, "cfg": [], "env": envs},
            ],
        }
        graph_path = bin_dir / "graph.json"
        graph = whole.freeze(cfg, sources, compiler, linker, graph_path,
                             bootstrap={"artifact": "lowir", "optimization": optimization})
        print(f"F3 bridge: compiling {bin_name} with {compiler}...", flush=True)
        t_receipt = whole.build(graph_path, sources, compiler, graph["stage0_sha256"],
                                bin_dir / "target", timeout)
        print(f"F3 bridge: linking {bin_name} through CPPGM -O{optimization} + liburc_c_api.a...", flush=True)
        l_receipt = link_stage.link(
            bin_dir / "target", None, bin_dir / "native",
            linker, graph["tools"]["linker"], timeout=timeout, optimization=optimization,
            extra_libraries=libraries, extra_search=search, binary_name=bin_name,
        )
        built[bin_name] = {
            "frontend": t_receipt["command"],
            "linked": l_receipt["linked_compiler"],
            "extra_static_archives": l_receipt["tools"].get("extra_static_archives", {}),
        }
        print(
            f"F3 bridge: {bin_name} OK ({l_receipt['linked_compiler']['bytes']} bytes, "
            f"sha256={l_receipt['linked_compiler']['sha256'][:16]})",
            flush=True,
        )

    # 3. Verify the stage-1-built handshake binary through backend.test_bridge.
    handshake_bin = Path(built["rustgm-bridge-handshake"]["linked"]["path"])
    backend.test_bridge(producer=handshake_bin)

    # 4. Verify stage-1-built rustgm-inprocess emits a native ELF object in-process without fallback.
    inproc_bin = Path(built["rustgm-inprocess"]["linked"]["path"])
    probe_obj = bridge_dir / "inprocess-probe.o"
    probe_res = subprocess.run(
        [str(inproc_bin), "--emit-object", f"--object-opt-level={optimization}",
         "--no-text-fallback", "-o", str(probe_obj), str(root / "pa11/tests/spec/entry/empty.rs")],
        cwd=root, capture_output=True, text=True, timeout=120, check=False,
    )
    if probe_res.returncode != 0 or not probe_obj.is_file():
        raise ValueError(f"stage-1 rustgm-inprocess --emit-object failed: {probe_res.stderr[:400]}")
    backend.verify_object(probe_obj)
    probe_obj.unlink(missing_ok=True)

    # 5. Run the PA1..PA24 ladder on the self-built rustgm-inprocess compiler.
    ladder_receipt = None
    if ladder_through > 0:
        ladder_receipt = do_ladder(
            root, bridge_dir, [f"pa{n}" for n in range(1, ladder_through + 1)],
            jobs=jobs, app=inproc_bin, receipt_name="inprocess-ladder-receipt.json",
        )
    summary = {
        "schema": 1,
        "compiler": {"path": str(compiler), "sha256": digest(compiler)},
        "build_script": {
            "identity": script_tool["identity"],
            "executable_sha256": script_tool["executable"]["sha256"],
            "search": search,
            "libraries": libraries,
            "env": envs,
        },
        "binaries": built,
        "handshake_verified": True,
        "inprocess_object_verified": True,
        "ladder_through": ladder_through,
        "ladder_passed": True if ladder_receipt is None else ladder_receipt["passed"],
    }
    (bridge_dir / "bridge-summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(f"F3 bridge: PASS (build.rs + handshake + in-process object + PA1..PA{ladder_through})", flush=True)
    return summary


def do_negative_controls(work_dir):
    """Verify perturbed stage output and nonzero bring-up records are rejected."""
    work_dir = Path(work_dir).resolve()
    s1_target = work_dir / "stage1/target"
    s2_target = work_dir / "stage2/target"
    s1_bin = work_dir / "stage1/native/rustgm"
    s2_bin = work_dir / "stage2/native/rustgm"
    with tempfile.TemporaryDirectory(dir=work_dir, prefix=".neg-control-") as scratch:
        scratch = Path(scratch)
        # A changed native binary fails without requiring a LowIR dump.
        perturbed = scratch / "rustgm-perturbed"
        shutil.copyfile(s2_bin, perturbed)
        with perturbed.open("r+b") as file:
            file.seek(-1, 2)
            byte = file.read(1)[0]
            file.seek(-1, 2)
            file.write(bytes([byte ^ 1]))
        try:
            cmp_stages.compare(s1_target, s2_target, s1_bin, perturbed)
        except ValueError as err:
            if "linked RustGM compiler differs" not in str(err):
                raise ValueError(f"perturbed stage 2 failed for unexpected reason: {err}") from err
        else:
            raise ValueError("negative control failed: perturbed stage 2 executable was accepted")

        # 2. Nonzero bring-up record must fail strict verification.
        dirty = scratch / "stage1-bringup"
        dirty.mkdir()
        (dirty / "compile.stdout").write_bytes(b"")
        (dirty / "compile.stderr").write_text("bringup-blocker\tsynthetic\tnegative-control\n")
        dirty_receipt = json.loads((s1_target / "receipt.json").read_text())
        if "command" in dirty_receipt and "argv" in dirty_receipt["command"]:
            dirty_receipt["command"]["argv"] = [
                arg.replace(str(s1_target), str(dirty)) for arg in dirty_receipt["command"]["argv"]
            ]
        try:
            whole.verify_stage(dirty, dirty_receipt)
        except ValueError as err:
            if "bring-up" not in str(err):
                raise ValueError(f"bring-up negative control failed for unexpected reason: {err}") from err
        else:
            raise ValueError("negative control failed: nonzero bring-up record was accepted")
    print("PA46 negative controls: PASS (perturbed output + bring-up record rejected)", flush=True)
    return {"perturbed_stage2_rejected": True, "bringup_record_rejected": True}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--work", type=Path, default=ROOT / "obj/pa46", help="working directory under obj/")
    parser.add_argument("--stage0", type=Path, help="stage 0 compiler binary")
    parser.add_argument("--linker", type=Path, help="host C linker (default: cc)")
    parser.add_argument("--rust-src", type=Path, help="pinned Rust 1.98.0 library directory")
    parser.add_argument("--crate-cache", type=Path, help=".crate cache directory")
    parser.add_argument("--optimization", type=int, choices=range(4), default=GRADED_OPTIMIZATION)
    parser.add_argument("--artifact", choices=("object", "lowir"), default="object",
                        help="backend transport (default: object)")
    parser.add_argument("--jobs", type=int, default=int(os.environ.get("RUSTGM_TEST_JOBS", "4")))
    parser.add_argument("--stage1-timeout", type=int, default=1800)
    parser.add_argument("--stage2-timeout", type=int, default=3600)
    parser.add_argument("--force-rebuild", action="store_true", help="ignore saved builds and ladder evidence")
    parser.add_argument("--skip-core-hash", action="store_true")
    sub = parser.add_subparsers(dest="action", required=True)
    sub.add_parser("stage0", help="build stage 0 compiler with pinned rustc")
    sub.add_parser("stage1", help="freeze source graph and build/link stage 1")
    sub.add_parser("stage2", help="build/link stage 2 using stage 1")
    sub.add_parser("compare", help="byte-compare stage 1 and stage 2 artifacts")
    sub.add_parser("negative-controls", help="verify perturbed input and bring-up record fail")
    ladder = sub.add_parser("ladder", help="run assignment oracle suites with stage 1")
    ladder_sel = ladder.add_mutually_exclusive_group(required=True)
    ladder_sel.add_argument("--stage", help="single assignment, e.g. pa12")
    ladder_sel.add_argument("--through", type=int, help="run pa1..paN with stage 1")
    bridge_cmd = sub.add_parser("bridge", help="F3: build dev/backend-bridge with stage 1 and verify handshake + in-process ladder")
    bridge_cmd.add_argument("--compiler", type=Path, help="compiler binary (default: stage 1)")
    bridge_cmd.add_argument("--through", type=int, default=24, help="PA ladder ceiling for rustgm-inprocess (0 to skip)")
    full_cmd = sub.add_parser("complete-ladder", help="F4: run every active text, consumer, driver, host-tool, native and hosted suite on stage 1")
    full_cmd.add_argument("--compiler", type=Path, help="compiler binary (default: stage 1)")
    full_cmd.add_argument("--skip-native", action="store_true")
    full_cmd.add_argument("--skip-workloads", action="store_true")
    full_cmd.add_argument("--skip-host-tools", action="store_true")
    full_cmd.add_argument("--skip-hosted", action="store_true")
    complete_cmd = sub.add_parser("complete", help="Full F1-F4 gate: stage1 + bridge + complete-ladder + stage2 + compare + negative controls")
    complete_cmd.add_argument("--build-stage0", action="store_true", help="refresh the default Cargo seed before freezing")
    complete_cmd.add_argument("--bridge-through", type=int, default=24, help="PA ladder ceiling for self-built rustgm-inprocess")
    test_cmd = sub.add_parser("test", help="short bootstrap: stage1 + PA1..PA24 + stage2 + compare + negative controls")
    test_cmd.add_argument("--through", type=int, default=24, help="ladder ceiling (default: 24)")
    test_cmd.add_argument("--build-stage0", action="store_true", help="refresh the default Cargo seed before freezing")
    args = parser.parse_args()
    if args.action in ("test", "complete") and args.optimization != GRADED_OPTIMIZATION:
        parser.error("the graded self-hosting test requires -O3 for both self-hosted stages")

    if args.action == "test" and args.through != 24:
        parser.error("the short bootstrap requires PA1–24. Use ladder for a partial check")
    if args.action == "complete" and args.bridge_through != 24:
        parser.error("the graded PA46 test requires the complete bridge ladder")
    if args.action in ("test", "complete") and (args.skip_core_hash or args.jobs < 1):
        parser.error("graded self-hosting requires verified sources and positive jobs")
    try:
        with cache.locked(args.work.resolve()):
            return run(args)
    except OSError as error:
        print(f"self-hosting workspace error: {error}", file=sys.stderr)
        return 1


def run(args):
    artifact = args.artifact
    work_dir = args.work.resolve()
    try:
        if args.action == "stage0":
            binary = build_stage0(ROOT)
            print(f"Stage 0 ready: {binary}")
            return 0
        linker = args.linker.resolve(strict=True) if args.linker else default_linker()
        if args.action in ("test", "complete", "stage1"):
            (work_dir / "summary.json").unlink(missing_ok=True)
            (work_dir / "complete-summary.json").unlink(missing_ok=True)
            stage0 = args.stage0 or default_stage0(ROOT)
            if not args.stage0 and not os.environ.get("RUSTGM_STAGE0"):
                stage0 = build_stage0(ROOT)
        if args.action == "stage1":
            do_stage1(
                ROOT, work_dir, stage0, linker,
                artifact=artifact, optimization=args.optimization, timeout=args.stage1_timeout, force=args.force_rebuild,
                rust_src=args.rust_src, crate_cache=args.crate_cache, skip_core_hash=args.skip_core_hash,
            )
        elif args.action == "stage2":
            do_stage2(work_dir, linker, artifact=artifact, optimization=args.optimization,
                      force=args.force_rebuild, timeout=args.stage2_timeout)
        elif args.action == "compare":
            do_compare(work_dir)
        elif args.action == "negative-controls":
            do_negative_controls(work_dir)
        elif args.action == "ladder":
            stages = [args.stage] if args.stage else [f"pa{n}" for n in range(1, args.through + 1)]
            do_ladder(ROOT, work_dir, stages, jobs=args.jobs)
        elif args.action == "bridge":
            compiler = args.compiler or (work_dir / "stage1/native/rustgm")
            do_bridge(
                ROOT, work_dir, compiler, linker,
                optimization=args.optimization, timeout=args.stage1_timeout, jobs=args.jobs,
                rust_src=args.rust_src, crate_cache=args.crate_cache,
                skip_core_hash=args.skip_core_hash, ladder_through=args.through,
            )
        elif args.action == "complete-ladder":
            compiler = args.compiler or (work_dir / "stage1/native/rustgm")
            do_full_ladder(
                ROOT, work_dir, jobs=args.jobs, app=compiler,
                include_native=not args.skip_native,
                include_workloads=not args.skip_workloads,
                include_host_tools=not args.skip_host_tools,
                include_hosted=not args.skip_hosted,
            )
        elif args.action == "complete":
            started = time.monotonic()
            s1_target, s1_link = do_stage1(
                ROOT, work_dir, stage0, linker,
                artifact=artifact, optimization=args.optimization, timeout=args.stage1_timeout, force=args.force_rebuild,
                rust_src=args.rust_src, crate_cache=args.crate_cache, skip_core_hash=args.skip_core_hash,
            )
            stage1_bin = Path(s1_link["linked_compiler"]["path"])
            bridge_summary = None
            if is_maintainer_repo(ROOT):
                bridge_summary = do_bridge(
                    ROOT, work_dir, stage1_bin, linker,
                    optimization=args.optimization, timeout=args.stage1_timeout, jobs=args.jobs,
                    rust_src=args.rust_src, crate_cache=args.crate_cache,
                    skip_core_hash=args.skip_core_hash, ladder_through=args.bridge_through,
                )
            full_receipt = do_full_ladder(ROOT, work_dir, jobs=args.jobs, app=stage1_bin,
                                          graded=True, force=args.force_rebuild)
            s2_target, s2_link = do_stage2(
                work_dir, linker, artifact=artifact, optimization=args.optimization,
                force=args.force_rebuild, timeout=args.stage2_timeout,
            )
            cmp_result = do_compare(work_dir)
            neg_result = do_negative_controls(work_dir)
            summary = {
                "schema": 1,
                "stage": "pa46",
                "scope": "complete",
                "stage0_sha256": s1_target["rustgm"]["sha256"],
                "passed": True,
                "total_seconds": round(time.monotonic() - started, 2),
                "stage1": {"frontend": s1_target["command"], "linked": s1_link["linked_compiler"], "reused": s1_link["reused"]},
                "stage2": {"frontend": s2_target["command"], "linked": s2_link["linked_compiler"], "reused": s2_link["reused"]},
                "bridge": bridge_summary,
                "full_ladder": {"total": full_receipt["total"], "passed": full_receipt["passed"]},
                "artifact": artifact,
                "optimization": args.optimization,
                "comparison": cmp_result,
                "negative_controls": neg_result,
            }
            cache.publish(work_dir / "complete-summary.json", summary)
            print(f"PA46 complete-self-hosting: PASS in {summary['total_seconds']:.1f}s "
                  f"(summary: {work_dir / 'complete-summary.json'})")
        elif args.action == "test":
            started = time.monotonic()
            s1_target, s1_link = do_stage1(
                ROOT, work_dir, stage0, linker,
                artifact=artifact, optimization=args.optimization, timeout=args.stage1_timeout, force=args.force_rebuild,
                rust_src=args.rust_src, crate_cache=args.crate_cache, skip_core_hash=args.skip_core_hash,
            )
            ladder_receipt = do_ladder(
                ROOT, work_dir, [f"pa{n}" for n in range(1, args.through + 1)], jobs=args.jobs,
                graded=True, force=args.force_rebuild,
            )
            s2_target, s2_link = do_stage2(
                work_dir, linker, artifact=artifact, optimization=args.optimization,
                force=args.force_rebuild, timeout=args.stage2_timeout
            )
            cmp_result = do_compare(work_dir)
            neg_result = do_negative_controls(work_dir)
            summary = {
                "schema": 1,
                "stage": "pa46",
                "scope": "bootstrap",
                "stage0_sha256": s1_target["rustgm"]["sha256"],
                "passed": True,
                "total_seconds": round(time.monotonic() - started, 2),
                "stage1": {"frontend": s1_target["command"], "linked": s1_link["linked_compiler"], "reused": s1_link["reused"]},
                "stage2": {"frontend": s2_target["command"], "linked": s2_link["linked_compiler"], "reused": s2_link["reused"]},
                "ladder": {"through": args.through, "passed": ladder_receipt["passed"]},
                "artifact": artifact,
                "optimization": args.optimization,
                "comparison": cmp_result,
                "negative_controls": neg_result,
            }
            cache.publish(work_dir / "summary.json", summary)
            print(f"Bootstrap: PASS in {summary['total_seconds']:.1f}s (summary: {work_dir / 'summary.json'})")
        return 0
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        print(f"PA46 self-hosting failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
