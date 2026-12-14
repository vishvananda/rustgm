"""Verdicts of the pinned rustc on frozen fixtures, reused by content.

The independent suites ask rustc to confirm each fixture's declared outcome.
That verdict depends only on the pinned host tools, the checker that frames the
rustc command, the case's metadata and the bytes of every file it declares, so
a verdict that passed is recorded under the hash of exactly those inputs and
reused until one of them changes. The candidate side of every check still runs.

`RUSTGM_RUSTC_ORACLE=fresh` asks rustc again for every case and refreshes the
records; scheduled CI runs the independent suites that way.
"""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import threading

from case_inputs import support_files

SCRIPTS = Path(__file__).resolve().parent

CACHE = Path("obj/oracle-cache/rustc")
# The scripts that frame each rustc command and judge its result.
FRAMING = ("check_native.py", "native_execution.py", "check_syntax.py", "crate_graph.py", "case_inputs.py", "rustc_oracle.py")
_identity = {}
_lock = threading.Lock()


def fresh():
    return os.environ.get("RUSTGM_RUSTC_ORACLE") == "fresh"


def identity():
    """The pinned host tools and the framing scripts, computed once per process."""
    with _lock:
        if not _identity:
            digest = hashlib.sha256()
            for command in (["rustc", "-vV"], ["cc", "--version"]):
                digest.update(subprocess.run(command, capture_output=True, check=True).stdout)
            for name in FRAMING:
                digest.update(name.encode() + b"\0" + (SCRIPTS / name).read_bytes())
            _identity["value"] = digest.hexdigest()
        return _identity["value"]


def key(root, checker, stage, mode, case):
    """Hash the checker's role, the case's metadata and every byte it declares."""
    digest = hashlib.sha256(identity().encode())
    digest.update(json.dumps([checker, stage, mode, case], sort_keys=True).encode())
    for name in [case["path"], *support_files(case)]:
        data = (root / stage / name).read_bytes()
        digest.update(f"\0{name}\0{len(data)}\0".encode())
        digest.update(data)
    return digest.hexdigest()


def lookup(root, record_key):
    """The recorded verdict, or None when it is missing, unreadable or a fresh run was asked for."""
    if fresh():
        return None
    try:
        return json.loads((root / CACHE / record_key[:2] / f"{record_key}.json").read_text())
    except (OSError, ValueError):
        return None


def store(root, record_key, verdict):
    """Record a verdict that passed; a partial write never becomes visible."""
    folder = root / CACHE / record_key[:2]
    folder.mkdir(parents=True, exist_ok=True)
    temporary = folder / f".{record_key}.{os.getpid()}.{threading.get_ident()}"
    temporary.write_text(json.dumps(verdict, sort_keys=True))
    temporary.replace(folder / f"{record_key}.json")
