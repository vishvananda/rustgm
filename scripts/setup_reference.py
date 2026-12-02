#!/usr/bin/env python3
"""Install the RustGM reference executable pinned by an assignments export."""
import argparse
import json
import os
from pathlib import Path
import platform
import re
import shutil
import sys
import tarfile
import tempfile
import urllib.request

from setup_backend import digest

ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-unknown-linux-gnu"
PROFILE = "release"
BINARY = "rustgm"
MAX_SIZE = 256 * 1024**2


def export_identity(root):
    export = json.loads((root / "export.json").read_text())
    backend_path = root / "backend.lock.json"
    backend = json.loads(backend_path.read_text())
    identity = {
        "source_commit": export["source_commit"],
        "backend_commit": backend["commit"],
        "backend_lock_sha256": export["backend_lock_sha256"],
    }
    if (any(not re.fullmatch(r"[0-9a-f]{40}", identity[key])
            for key in ("source_commit", "backend_commit"))
            or digest(backend_path) != identity["backend_lock_sha256"]):
        raise ValueError("export and backend lock have inconsistent identities")
    return identity


def read_lock(root):
    lock = json.loads((root / "reference.lock.json").read_text())
    if (lock["schema"] != 1 or lock["target"] != TARGET or lock["profile"] != PROFILE
            or any(lock[key] != value for key, value in export_identity(root).items())):
        raise ValueError("reference lock does not match this student export")
    for key in ("archive_sha256", "binary_sha256"):
        if not re.fullmatch(r"[0-9a-f]{64}", lock[key]):
            raise ValueError(f"invalid reference {key}")
    name = re.escape(f"rustgm-reference-{lock['source_commit'][:12]}-{lock['archive_sha256']}.tar.gz")
    if not re.fullmatch(rf"https://github\.com/[\w.-]+/[\w.-]+/releases/download/reference-binaries/{name}",
                        lock["url"]):
        raise ValueError("unexpected RustGM reference download URL")
    return lock


def download(url, archive):
    request = urllib.request.Request(url, headers={"User-Agent": "RustGM-reference-setup"})
    with urllib.request.urlopen(request, timeout=60) as source, archive.open("xb") as target:
        size = 0
        while block := source.read(1024**2):
            size += len(block)
            if size > MAX_SIZE:
                raise ValueError("reference archive exceeds its size limit")
            target.write(block)


def install(root, bundle=None):
    if (platform.system(), platform.machine()) != ("Linux", "x86_64"):
        raise ValueError("the reference executable requires Linux x86-64")
    lock = read_lock(root)
    destination = root / "obj/reference"
    destination.mkdir(parents=True, exist_ok=True)
    binary = destination / BINARY
    if bundle is None and binary.is_file() and os.access(binary, os.X_OK):
        if digest(binary) == lock["binary_sha256"]:
            return binary
    with tempfile.TemporaryDirectory(prefix="install-", dir=destination) as temporary:
        directory = Path(temporary)
        if bundle is None:
            bundle = directory / "bundle.tar.gz"
            download(lock["url"], bundle)
        if bundle.stat().st_size > MAX_SIZE or digest(bundle) != lock["archive_sha256"]:
            raise ValueError("reference archive SHA-256 does not match the lock")
        candidate = directory / BINARY
        with tarfile.open(bundle, "r:gz") as archive:
            member = archive.next()
            if (member is None or member.name != BINARY or not member.isfile()
                    or not 0 < member.size <= MAX_SIZE):
                raise ValueError("reference archive must begin with a regular rustgm executable")
            with archive.extractfile(member) as source, candidate.open("xb") as output:
                shutil.copyfileobj(source, output)
            required = {"LICENSE", "NOTICE"}
            seen = set()
            while member := archive.next():
                if (not member.isfile() or member.size > 1024**2 or member.name in seen
                        or (member.name not in {"LICENSE", "NOTICE"} and not re.fullmatch(
                            r"licenses/[A-Za-z0-9_-][A-Za-z0-9_.-]*/(?:LICENSE|NOTICE|COPYRIGHT)[A-Za-z0-9_.-]*",
                            member.name))):
                    raise ValueError("reference archive contains unexpected entries")
                seen.add(member.name)
            if not required <= seen:
                raise ValueError("reference archive lacks its license or notice")
        if digest(candidate) != lock["binary_sha256"]:
            raise ValueError("reference executable SHA-256 does not match the lock")
        candidate.chmod(0o755)
        candidate.replace(binary)
    return binary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", type=Path, help="verify and install a local copy of the pinned archive")
    args = parser.parse_args()
    try:
        print(install(ROOT, args.bundle))
    except (OSError, ValueError, KeyError, TypeError, tarfile.TarError) as error:
        print(f"reference setup: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
