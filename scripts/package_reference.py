#!/usr/bin/env python3
"""Package the release executable and pin it in a validated student export."""
import argparse
import gzip
import json
from pathlib import Path
import subprocess
import tarfile
import tempfile

from setup_backend import digest
from setup_reference import BINARY, MAX_SIZE, PROFILE, TARGET, export_identity


def dependency_notices(manifest):
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--format-version", "1",
        "--filter-platform", TARGET, "--manifest-path", manifest,
    ]))
    for package in metadata["packages"]:
        if package["source"] is None:
            continue
        root = Path(package["manifest_path"]).parent
        files = sorted(path for path in root.iterdir()
                       if path.is_file() and path.name.startswith(("LICENSE", "NOTICE", "COPYRIGHT")))
        if not files:
            raise ValueError(f"no license files for bundled dependency {package['name']}")
        for path in files:
            yield f"licenses/{package['name']}-{package['version']}/{path.name}", path


def package(binary, tree, output, repository, notices=()):
    identity = export_identity(tree)
    size = binary.stat().st_size
    if not 0 < size <= MAX_SIZE:
        raise ValueError("reference executable exceeds its size limit or is empty")
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="package-", dir=output) as directory:
        candidate = Path(directory) / "reference.tar.gz"
        with (candidate.open("xb") as raw, gzip.GzipFile(fileobj=raw, mode="wb", mtime=0, filename="") as compressed,
              tarfile.open(fileobj=compressed, mode="w") as archive, binary.open("rb") as source):
            member = tarfile.TarInfo(BINARY)
            member.size = size
            member.mode = 0o755
            archive.addfile(member, source)
            license_files = [
                (name, tree / name) for name in ("LICENSE", "NOTICE")
            ] + [
                (f"licenses/rust/{name}", tree / "third_party/rust" / name)
                for name in ("COPYRIGHT", "LICENSE-APACHE", "LICENSE-MIT")
            ]
            for name, path in sorted([*license_files, *notices]):
                member = tarfile.TarInfo(name)
                member.size = path.stat().st_size
                member.mode = 0o644
                with path.open("rb") as text:
                    archive.addfile(member, text)
        archive_hash = digest(candidate)
        name = f"rustgm-reference-{identity['source_commit'][:12]}-{archive_hash}.tar.gz"
        bundle = output / name
        candidate.replace(bundle)
    lock = {
        "schema": 1,
        **identity,
        "target": TARGET,
        "profile": PROFILE,
        "url": f"https://github.com/{repository}/releases/download/reference-binaries/{name}",
        "archive_sha256": archive_hash,
        "binary_sha256": digest(binary),
    }
    (tree / "reference.lock.json").write_text(json.dumps(lock, indent=2) + "\n")
    return bundle


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("tree", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--repository", required=True)
    parser.add_argument("--cargo-manifest", type=Path, required=True)
    args = parser.parse_args()
    print(package(args.binary, args.tree, args.output, args.repository,
                  dependency_notices(args.cargo_manifest)))


if __name__ == "__main__":
    main()
