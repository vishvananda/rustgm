"""Validate the current self-hosting build against its live inputs and on-disk artifacts."""
import contextlib
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

import build_self_hosting as whole
import compare_self_hosting as comparison
import link_self_hosting as linker_driver
from host_inputs import fingerprint
from host_process import digest
import native_links

INVALID = (OSError, ValueError, TypeError, KeyError, IndexError, AttributeError, OverflowError)
SCRIPTS = Path(__file__).resolve().parent


def publish(path, value):
    """A reader sees a complete record or no record, even after interruption."""
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as output:
        pending = Path(output.name)
        try:
            output.write((json.dumps(value, indent=2, sort_keys=True) + "\n").encode())
            output.flush()
            os.fsync(output.fileno())
            os.replace(pending, path)
        finally:
            pending.unlink(missing_ok=True)


@contextlib.contextmanager
def locked(work):
    work.mkdir(parents=True, exist_ok=True)
    with (work / ".self-host.lock").open("a") as handle:
        fcntl.flock(handle, fcntl.LOCK_EX)
        yield


def remove(folder):
    if folder.is_symlink():
        raise ValueError(f"refusing to replace a symlinked output: {folder}")
    if folder.exists():
        shutil.rmtree(folder)


def file_hashes(base, names):
    return {str(name): digest(base / name) if (base / name).is_file() else None
            for name in sorted(set(names))}


def tools(root):
    """Include the selected toolchain even when several rustup shims have identical bytes."""
    pins = {"python": digest(Path(sys.executable))}
    for name in ("cargo", "rustc"):
        result = subprocess.check_output([name, "--version", "--verbose"], cwd=root, timeout=30)
        pins[name] = hashlib.sha256(result).hexdigest()
    for tool in ("ld", "as", "ar", "cc", "c++"):
        path = shutil.which(tool, path=whole.ENVIRONMENT["PATH"])
        if path:
            pins[tool] = digest(Path(path))
    return pins


def build_identity(root, graph, seed, linker):
    names = ("Cargo.toml", "Cargo.lock", "build.rs", ".cargo/config", ".cargo/config.toml",
             "dev/Cargo.toml", "dev/Cargo.lock", "dev/build.rs", "rust-toolchain.toml",
             "rust-toolchain", "pa46/student-configuration.json", "pa46/configuration.json",
             "backend.local.json", "backend.lock.json", "backend.distribution.json")
    scripts = {*whole.SUPPORT, *linker_driver.SUPPORT, "build_self_hosting.py", "link_self_hosting.py",
               "self_host.py", "self_host_cache.py", "hosted_configuration.py", "setup_rust_src.py"}
    env = {k: v for k, v in os.environ.items()
           if k.startswith(("RUSTFLAGS", "RUSTC", "RUSTUP_", "CARGO_PROFILE_", "CARGO_TARGET_",
                            "CARGO_BUILD_", "CARGO_ENCODED_", "LD_")) and k != "CARGO_TARGET_DIR"}
    return fingerprint({"schema": 1, "graph": graph, "seed": str(seed), "linker": str(linker),
                        "toolchain": tools(root), "files": file_hashes(root, names),
                        "environment": env, "implementation": file_hashes(SCRIPTS, scripts)})


def verify_target(folder, compiler, graph):
    receipt, sha = comparison.stage_receipt(folder)
    if (receipt["graph"] != graph or receipt["rustgm"] != whole.artifact(compiler)
            or receipt["command"]["cwd"] != str(folder.parents[1] / "sources")
            or receipt["implementation_sha256"] != file_hashes(
                SCRIPTS, [*whole.SUPPORT, "build_self_hosting.py"])):
        raise ValueError("strict build inputs changed")
    whole.stage_artifacts(folder, receipt, verify=True)
    return receipt, sha


def verify_link(folder, target, target_sha, linker):
    binary = folder / "rustgm"
    if binary.is_symlink() or not binary.is_file() or not os.access(binary, os.X_OK):
        raise ValueError("missing linked compiler")
    graph = target["graph"]
    unit = whole.binary_unit(graph)
    profile = whole.bootstrap_profile(graph)
    _, pins, implementation, objects = comparison.link_receipt(
        folder.parent / "target", target_sha, binary,
        {"sha256": digest(binary), "bytes": binary.stat().st_size},
        [{"unit": unit, "crate_name": "app", "library": False}],
        graph_row={"unit": unit, "crate": "app", "artifacts": target["outputs"]}, profile=profile)
    sources = [*linker_driver.SUPPORT, "build_self_hosting.py", "stage1_run.py", "link_self_hosting.py"]
    if (whole.link_pins(pins) != graph["tools"] or pins["linker"]["path"] != str(linker)
            or implementation != file_hashes(SCRIPTS, sources)
            or digest(Path(objects[0]["path"])) != objects[0]["sha256"]):
        raise ValueError("native object or link inputs changed")
    receipt = json.loads((folder / "receipt.json").read_bytes())
    obj = objects[0]["path"]
    expected = []
    if profile["artifact"] == "lowir":
        expected.append((f"unit-{unit}-object", [
            pins["cppgm"]["path"], f"-O{profile['optimization']}", "-c",
            target["outputs"]["lowir"]["path"], "-o", obj]))
    expected.append(("link", [str(linker), obj, *native_links.arguments(receipt["libraries"], ()),
                              "-lm", "-o", str(folder / "rustgm.incomplete")]))
    if ([(row["name"], row["argv"]) for row in receipt["commands"]] != expected
            or any(row["cwd"] != str(folder) for row in receipt["commands"])):
        raise ValueError("native link commands differ from their frozen profile")
    for row in receipt["commands"]:
        if row["status"] != 0 or row["timed_out"] or row["signal"] is not None:
            raise ValueError("failed native link command")
    return receipt


def recorded(folder, identity, kind):
    path = folder / kind / "receipt.json"
    return {"identity": identity, "receipt_sha256": digest(path)}


def stage(work, number, compiler, compiler_sha, linker, identity, timeout, *, force=False):
    """Commit frontend and link receipts separately. A failed link can retry its target."""
    base = work / f"stage{number}"
    if base.is_symlink():
        raise ValueError(f"invalid stage directory {base}")
    base.mkdir(exist_ok=True)
    plan = work / "graph.json"
    graph = json.loads(plan.read_bytes())
    if digest(compiler) != compiler_sha or whole.tool_pins(linker) != graph["tools"]:
        raise ValueError("stage compiler or tools differ from their pins")
    key = fingerprint([identity, number, compiler_sha, str(compiler)])
    target, native = base / "target", base / "native"
    compiled, linked = base / "compiled.json", base / "linked.json"
    reuse = {"frontend": False, "link": False}
    try:
        if force or json.loads(compiled.read_bytes()) != recorded(base, key, "target"):
            raise ValueError("fresh build required")
        if target.is_symlink():
            raise ValueError("symlinked target")
        receipt, sha = verify_target(target, compiler, graph)
        reuse["frontend"] = True
    except INVALID:
        compiled.unlink(missing_ok=True)
        linked.unlink(missing_ok=True)
        remove(target)
        print(f"Stage {number} compiling frozen graph with {compiler}", flush=True)
        whole.build(plan, work / "sources", compiler, compiler_sha, target, timeout)
        receipt, sha = verify_target(target, compiler, graph)
        publish(compiled, recorded(base, key, "target"))
    try:
        if native.is_symlink() or json.loads(linked.read_bytes()) != recorded(base, key, "native"):
            raise ValueError("fresh link required")
        link = verify_link(native, receipt, sha, linker)
        reuse["link"] = True
    except INVALID:
        linked.unlink(missing_ok=True)
        remove(native)
        level = whole.bootstrap_profile(graph)["optimization"]
        print(f"Stage {number} linking at -O{level}", flush=True)
        linker_driver.link(target, None, native, linker, graph["tools"]["linker"],
                           timeout=timeout, optimization=level)
        link = verify_link(native, receipt, sha, linker)
        publish(linked, recorded(base, key, "native"))
    print(f"Stage {number} verified {link['linked_compiler']['sha256']} "
          f"(reused frontend={reuse['frontend']}, link={reuse['link']})", flush=True)
    return receipt, {**link, "reused": reuse}
