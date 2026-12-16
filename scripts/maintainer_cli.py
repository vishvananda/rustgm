"""Build only the registered test harnesses and exercise an explicit compiler."""
import hashlib
import os
from pathlib import Path
import re
import subprocess
import tempfile

from maintainer_batch import inventory, selection, toolchain_environment


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def fingerprint(root, version):
    """The compiler under test is a runtime input, never a harness dependency."""
    key = hashlib.sha256(version)
    tests = root / "dev/tests"
    for path in [Path(__file__), *sorted(tests.rglob("*.rs"))]:
        key.update(os.fsencode(path) + b"\0" + digest(path).encode())
    return key.hexdigest()


def build(root, group, key, env):
    cache = root / "obj/rust/maintainer-cli"
    cache.mkdir(parents=True, exist_ok=True)
    binary = cache / group
    stamp = binary.with_suffix(".sha256")
    if (binary.is_file() and os.access(binary, os.X_OK) and stamp.is_file()
            and stamp.read_text().split() == [key, digest(binary)]):
        return binary
    print(f"Building {group} without the compiler library", flush=True)
    source = root / "dev/tests/suites" / group.removeprefix("suite_") / "mod.rs"
    with tempfile.TemporaryDirectory(dir=cache) as folder:
        output = Path(folder) / group
        subprocess.run(["rustc", "--test", "--edition=2024", "--crate-name", group,
                        str(source), "-o", str(output)], cwd=root, env=env, check=True)
        record = output.with_suffix(".sha256")
        record.write_text(f"{key} {digest(output)}\n")
        output.replace(binary)
        record.replace(stamp)
    return binary


def selected(group, selectors, listing, ignored, native, *, explicit):
    tests = inventory(listing, group, selectors)
    skipped = {m[1] for m in re.finditer(r"^(\S+): test$", ignored, re.M)}
    chosen = [test for test in tests if (test in skipped) == native]
    if explicit:
        for suite, case in selectors:
            if not any(test.startswith(suite + "::") for test in chosen):
                raise ValueError(f"no tests in this mode for {suite}")
            if case and f"{suite}::{case}" not in chosen:
                raise ValueError(f"no test in this mode for {suite}::{case}")
    return chosen


def run(suites, args, *, root):
    app = Path(args.app).resolve(strict=True)
    if not app.is_file() or not os.access(app, os.X_OK):
        raise ValueError(f"expected an executable compiler: {app}")
    groups = selection(suites, args.suites or sorted(suites), [])
    env = {**os.environ, **toolchain_environment(root),
           "CARGO_MANIFEST_DIR": str(root / "dev"), "RUSTGM_TEST_APP": str(app)}
    # Only a normal Cargo build may bind a compiler at compile time.
    env.pop("CARGO_BIN_EXE_rustgm", None)
    version = subprocess.check_output(["rustc", "-vV"], cwd=root, env=env)
    key = fingerprint(root, version)
    identity = digest(app)
    print(f"Testing {app} (sha256 {identity})", flush=True)
    total = 0
    failed = []
    for group, selectors in groups.items():
        binary = build(root, group, key, env)

        def listing(*flags):
            return subprocess.check_output([binary, "--list", *flags], cwd=root / "dev",
                                           env=env, text=True)

        tests = selected(group, selectors, listing(), listing("--ignored"), args.ignored,
                         explicit=bool(args.suites))
        if not tests:
            continue
        total += len(tests)
        flags = ["--ignored"] if args.ignored else []
        result = subprocess.run([binary, *flags, "--exact", "--test-threads=2", *tests],
                                cwd=root / "dev", env=env)
        if result.returncode:
            failed.append(group)
    if not total:
        raise ValueError("no tests selected in this mode")
    if digest(app) != identity:
        raise ValueError("the compiler changed during testing")
    mode = "ignored" if args.ignored else "regular"
    print(f"{total} {mode} tests selected, {len(failed)} failed groups", flush=True)
    return int(bool(failed))
