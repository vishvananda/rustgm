#!/usr/bin/python3
"""The `RUSTC` a build script sees: the pinned rustc, for probes only.

A build script compiled by RustGM may ask the compiler two things, as
proc-macro2's and quote's scripts do (spec.md, "Host tools"):

- its version (`--version` or `-vV`)
- whether a probe file inside the package compiles: a metadata-only library
  build with `--cap-lints=allow` into a folder under the script's `OUT_DIR`

Each answer comes from the pinned rustc and is recorded, with the probe file's
hash, as a configuration input of the script's run. Any other request fails.
"""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

ENVIRONMENT = {'PATH': '/usr/bin:/bin', 'LANG': 'C.UTF-8'}
VERSION_QUERIES = (['--version'], ['-vV'])
PROBE_FLAGS = {'--crate-type=lib', '--cap-lints=allow', '--emit=dep-info,metadata'}


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def probe(arguments, package, out_dir):
    """The probe file of a metadata-only compile probe, or an error."""
    rest = list(arguments)
    files, output = [], None
    while rest:
        argument = rest.pop(0)
        if argument in PROBE_FLAGS or argument.startswith(('--cfg=', '--edition=', '--crate-name=')):
            continue
        if argument in ('--out-dir', '--target'):
            if not rest:
                raise ValueError(f'probe option {argument} lacks a value')
            value = rest.pop(0)
            if argument == '--out-dir':
                output = Path(value)
            elif value != os.environ.get('TARGET'):
                raise ValueError('probe names a target other than the script\'s')
            continue
        if argument.startswith('-'):
            raise ValueError(f'probe uses an unsupported option {argument}')
        files.append(argument)
    if not PROBE_FLAGS <= set(arguments) or len(files) != 1 or output is None:
        raise ValueError('a compile probe is a metadata-only library build of one file')
    source = (package / files[0]).resolve()
    if not source.is_relative_to(package) or not source.is_file():
        raise ValueError('a compile probe reads a file inside the package')
    if not output.resolve().is_relative_to(out_dir):
        raise ValueError('a compile probe writes only under OUT_DIR')
    return source


def main():
    arguments = sys.argv[1:]
    compiler = Path(os.environ['RUSTGM_PROBE_COMPILER'])
    log = Path(os.environ['RUSTGM_PROBE_LOG'])
    package = Path.cwd().resolve()
    row = {'arguments': arguments, 'state': 'rejected'}
    try:
        if digest(compiler) != os.environ['RUSTGM_PROBE_SHA256']:
            raise ValueError('probe compiler differs from its pin')
        environment = dict(ENVIRONMENT)
        if arguments not in VERSION_QUERIES:
            source = probe(arguments, package, Path(os.environ['OUT_DIR']).resolve())
            row['input'] = {'path': source.relative_to(package).as_posix(),
                            'sha256': digest(source)}
            # A script decides itself whether its probe sees RUSTC_BOOTSTRAP.
            if 'RUSTC_BOOTSTRAP' in os.environ:
                environment['RUSTC_BOOTSTRAP'] = os.environ['RUSTC_BOOTSTRAP']
        result = subprocess.run([str(compiler), *arguments], stdin=subprocess.DEVNULL,
                                capture_output=True, timeout=60, env=environment, check=False)
        row.update(state='answered', status=result.returncode,
                   stdout_sha256=hashlib.sha256(result.stdout).hexdigest())
        sys.stdout.buffer.write(result.stdout)
        sys.stderr.buffer.write(result.stderr)
        return result.returncode
    finally:
        with log.open('a') as output:
            output.write(json.dumps(row, sort_keys=True) + '\n')


if __name__ == '__main__':
    try:
        raise SystemExit(main())
    except (OSError, KeyError, ValueError, subprocess.TimeoutExpired) as error:
        print(f'script probe: {error}', file=sys.stderr)
        raise SystemExit(1) from error
