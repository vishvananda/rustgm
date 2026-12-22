#!/usr/bin/env python3
"""Measure a prebuilt compiler on small, separately compiled Rust programs.

Run with make perf-codegen. See tests/codegen/README.md for the case inventory.
"""
import argparse
import gzip
import mmap
import os
from pathlib import Path
import re
import shutil
from statistics import mean
import subprocess
import sys
import time
import tomllib

from instruction_bench import ROOT, measure, sha256, write_json
from resource_policy import discover
from resource_runner import run as run_guarded
from storage import check_space, minimum_reserve

SOURCE = ROOT / 'tests/codegen'
TARGET = 'x86_64-unknown-linux-gnu'
ORDER = ('base', 'base', 'base', 'candidate', 'candidate', 'base')
LOWERING = {f'lowering-{name}': name for name in
            ('lookup', 'insert', 'contains', 'tree', 'words', 'vectors', 'library')}
CASES = {
    'minimal': 0, 'control': 2_500_000, 'scan': 30_000, 'lookup': 25_000, 'active': 25_000,
    'empty': 768, 'rows': 384, 'tree': 2_000,
    'snapshot': 1_200, 'hash': 96, 'undo': 90_000, 'table': 0,
    'journal': 90_000, 'journal-call': 90_000,
    **dict.fromkeys(LOWERING, 0),
}


def client(name):
    if name in LOWERING:
        return 'lowering'
    return name if name in ('minimal', 'table', 'journal', 'journal-call') else 'bench'


def source_args(unit):
    # Keep distinct executables so inlining a barrier in one case cannot
    # change the optimizer's view of the other caller.
    if unit == 'journal-call':
        return ['../../journal.rs', '--cfg', 'barrier_call']
    return ['../../' + unit + '.rs']


def tools():
    channel = tomllib.loads((ROOT / 'rust-toolchain.toml').read_text())['toolchain']['channel']
    compiler = subprocess.check_output(
        ['rustup', 'which', '--toolchain', channel, 'rustc'], cwd=ROOT, text=True, timeout=30).strip()
    rustc = Path(compiler).resolve(strict=True)
    linker = rustc.parents[1] / 'lib/rustlib' / TARGET / 'bin/rust-lld'
    return rustc, linker.resolve(strict=True)


def compiler_inputs(app, sysroot):
    """Include the real shared library even when two installations share the executable."""
    libs = sysroot / 'lib/rustlib' / TARGET / 'lib'
    hosted = libs / 'hosted-unwind'
    paths = [app]
    if hosted.is_dir():
        paths += [hosted / 'library.o', *sorted(hosted.glob('*.rmeta')), hosted / 'crates']
        with app.open('rb') as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as raw:
            pins = set(re.findall(rb'obj/backend/pins/[0-9a-f]{64}/liburc_c_api\.so', raw))
        if len(pins) != 1:
            raise ValueError(f'expected one in-process library pin in {app}')
        # Follow the same ancestor search as the in-process bridge.
        library = Path(os.fsdecode(pins.pop()))
        path = next((p / library for p in app.parents if (p / library).is_file()), None)
        if path is None:
            raise ValueError(f'cannot locate {library} above {app}')
        paths.append(path)
    elif app.name == 'rustc' and libs.is_dir():
        paths += sorted(libs.glob('*.rlib')) + sorted(libs.glob('*.rmeta'))
        paths += sorted((sysroot / 'lib').glob('*.so*'))
    else:
        raise ValueError(f'no installed libraries for {app} in {sysroot}')
    return {str(path): sha256(path) for path in paths}


def freeze(folder, rows):
    for source in SOURCE.glob('*.rs'):
        shutil.copyfile(source, folder / source.name)
    # Explicit rows exercise the imported constant separately at every site.
    with (folder / 'rows.rs').open('w') as f:
        print(f'static TABLE: [Definition; {rows}] = [', file=f)
        for i in range(rows):
            weights = 'weights: &[1, 2], ' if i % 16 == 0 else ''
            print(f'    Definition {{ id: {i}, {weights}..Definition::EMPTY }},', file=f)
        print('];', file=f)


def linker_tools(folder):
    # rustc can supply its own search prefix. Put the audited GNU shim first.
    for name, body in {
        'cc': 'exec /usr/bin/cc "-B$BENCH_TOOLS/" -fuse-ld=lld "$@"',
        'ld.lld': ('set -- -flavor gnu "$@" -O1 --threads=1\n'
                   'printf "%s\\0" "$BENCH_LLD" "$@" > "$BENCH_LINK"\n'
                   'exec "$BENCH_LLD" "$@"'),
    }.items():
        path = folder / name
        path.write_text('#!/bin/sh\nset -eu\n' + body + '\n')
        path.chmod(0o755)


def verify_link(path, linker):
    args = path.read_bytes().split(b'\0')
    if (args[:3] != [os.fsencode(linker), b'-flavor', b'gnu']
            or args[-3:] != [b'-O1', b'--threads=1', b'']
            or any(arg.startswith(b'--threads') for arg in args[:-3])
            or b'--gc-sections' not in args or b'--no-gc-sections' in args):
        raise ValueError(f'linker settings differ in {path}')


def sections(program):
    output = subprocess.check_output(['size', '-A', '-d', program], text=True)
    values = {name: int(size) for name, size in re.findall(r'^(\.\S+)\s+(\d+)\s+', output, re.M)}
    if not values.get('.text'):
        raise ValueError(f'missing .text in {program}')
    return {'bytes': program.stat().st_size, 'sections': values}


def disassemble(root, images, units):
    """Save the linked code from the executions, outside the timed region."""
    assembly = {}
    for key in ('base', 'candidate'):
        assembly[key] = {}
        for unit in units:
            listing = subprocess.check_output(
                ['objdump', '-dC', '--no-show-raw-insn', '-j', '.text', 'program'],
                cwd=images[key] / unit, timeout=30)
            path = root / f'{key}-{unit}.asm.gz'
            path.write_bytes(gzip.compress(listing, compresslevel=3, mtime=0))
            assembly[key][unit] = path.name
    return assembly


def measured(folder, program, args, env):
    check_space(ROOT, minimum_reserve())
    folder.mkdir(parents=True)
    sample = measure(program, args, env, folder, 120)
    sample['argv'] = [str(program), *args]
    write_json(folder / 'measurement.json', sample)
    if sample['status'] or (folder / 'stderr').stat().st_size:
        message = (folder / 'stderr').read_text(errors='replace')
        raise ValueError(f'{program} returned {sample["status"]} in {folder}\n{message[-800:]}')
    return sample


def build(root, folder, app, sysroot, level, linker, units, metadata):
    env = dict(os.environ, BENCH_TOOLS=str(root), BENCH_LLD=str(linker))
    common = ['--edition=2024', '--target=' + TARGET, '--sysroot', str(sysroot),
              '-Copt-level=' + str(level), '-Ccodegen-units=1', '-Cpanic=unwind', '-Cstrip=debuginfo',
              '-Cdebug-assertions=no', '-Coverflow-checks=no', '-Clinker=' + str(root / 'cc')]
    records = {}

    def compile_unit(name, args, output, link):
        here = folder / name
        env['BENCH_LINK'] = str(here / 'link.args')
        sample = measured(here, app, [*common, *args, '-o', output], env)
        if (here / 'stdout').stat().st_size:
            raise ValueError(f'unexpected compiler output in {here}')
        if link:
            verify_link(here / 'link.args', linker)
            sample.update(sections(here / output))
        elif (here / 'link.args').exists():
            raise ValueError(f'unexpected link in {here}')
        sample['sha256'] = sha256(here / output)
        records[name] = sample

    for unit in ['models', *units]:
        if unit == 'models':
            args = ['--crate-type=rlib', *source_args(unit)]
            compile_unit(unit, args, 'libmodels.rlib', False)
        else:
            args = source_args(unit)
            if unit != 'lowering':
                args += ['--extern', 'models=../models/libmodels.rlib']
            compile_unit(unit, args, 'program', True)
        if metadata:
            compile_unit(unit + '.meta', [*args, '--emit=metadata'], 'only.rmeta', False)
    return records


def execute(folder, images, cases):
    records = {}
    for name in cases:
        executable = images / client(name) / 'program'
        if name in LOWERING:
            args = [LOWERING[name]]
            checksum = re.escape(LOWERING[name].encode()) + rb' [0-9a-f]{16}\n'
        else:
            args = [name, str(CASES[name])] if CASES[name] else []
            checksum = rb'[0-9]+\n'
        sample = measured(folder / name, executable, args, dict(os.environ))
        answer = (folder / name / 'stdout').read_bytes()
        if not re.fullmatch(checksum, answer):
            raise ValueError(f'invalid checksum in {folder / name}')
        sample['checksum'] = answer.decode().strip()
        records[name] = sample
    if 'journal' in records and 'journal-call' in records:
        if records['journal']['checksum'] != records['journal-call']['checksum']:
            raise ValueError(f'journal variants disagree in {folder}')
    return records


def compare(samples):
    """Compare only balanced pairs, keeping the first two controls separate."""
    if tuple(key for key, _ in samples) != ORDER:
        raise ValueError('incomplete comparison')
    names = samples[0][1].keys()
    if not names or any(record.keys() != names for _, record in samples):
        raise ValueError('samples have missing or inconsistent cases')
    summary = {}
    for name in names:
        values = [record[name] for _, record in samples]
        counts = [v['instructions'] for v in values]
        if min(counts) <= 0:
            raise ValueError(f'missing instruction counts for {name}')
        left, right = [counts[2], counts[5]], counts[3:5]
        aa = abs(counts[0] - counts[1]) / mean(counts[:2])
        summary[name] = {
            'base': mean(left), 'candidate': mean(right), 'change': mean(right) / mean(left) - 1,
            'calibration': aa, 'base_spread': abs(left[0] - left[1]) / mean(left),
            'candidate_spread': abs(right[0] - right[1]) / mean(right),
            'base_ms': mean(values[i]['wall_seconds'] for i in (2, 5)) * 1000,
            'candidate_ms': mean(values[i]['wall_seconds'] for i in (3, 4)) * 1000,
        }
    return summary


def show(label, results):
    print(f'\n{label:<18}  base M   candidate M    change    A/A   pair spread    base ms    cand ms')
    for key, row in results.items():
        spread = max(row['base_spread'], row['candidate_spread'])
        print(f"{key:<17} {row['base']/1e6:8.2f}   {row['candidate']/1e6:10.2f}"
              f"  {row['change']:+8.2%} {row['calibration']:6.2%} {spread:9.2%}"
              f" {row['base_ms']:11.2f} {row['candidate_ms']:10.2f}")


def run(args, root):
    rustc, linker = tools()
    base = args.baseline.resolve(strict=True) if args.baseline else rustc
    candidate = args.candidate.resolve(strict=True)
    programs = {
        'base': (base, (args.baseline_sysroot or base.parents[1]).resolve(strict=True)),
        'candidate': (candidate, (args.sysroot or candidate.parents[1]).resolve(strict=True)),
    }
    if (rustc, rustc.parents[1]) not in programs.values():
        programs['oracle'] = (rustc, rustc.parents[1])
    cases = args.case or list(CASES)
    if len(set(cases)) != len(cases):
        raise ValueError('select each case at most once')
    units = list(dict.fromkeys(client(case) for case in cases))
    root.mkdir(parents=True)
    freeze(root, args.rows)
    linker_tools(root)
    files = [*sorted(root.glob('*.rs')), root / 'cc', root / 'ld.lld', linker, Path('/usr/bin/cc'),
             ROOT / 'rust-toolchain.toml', Path(__file__).resolve(), ROOT / 'scripts/instruction_bench.py']

    def inputs():
        result = {key: compiler_inputs(*tool) for key, tool in programs.items()}
        result['common'] = {str(p): sha256(p) for p in files}
        return result

    pins = inputs()
    write_json(root / 'inputs.json', pins)
    images, hashes, sizes = {}, {}, {}
    builds, runs = [], []
    order = ('base', 'candidate') if args.run_only else ORDER
    for index, key in enumerate((*order, *(['oracle'] if 'oracle' in programs else []))):
        folder = root / f'{index}-{key}'
        # rustc embeds its working directory in rlib metadata. Give every
        # sample the same empty directory, moving it aside after the build.
        work = root / 'work'
        record = build(root, work, *programs[key], args.level, linker, units, args.also_metadata)
        work.rename(folder)
        products = {unit: row['sha256'] for unit, row in record.items()}
        if hashes.setdefault(key, products) != products:
            raise ValueError(f'{key} produced different binaries in {folder}')
        images.setdefault(key, folder)
        sizes[key] = {name: {k: record[name][k] for k in ('bytes', 'sections')} for name in units}
        if key != 'oracle':
            builds.append((key, record))
    expected = {}
    for index, key in enumerate((*(['oracle'] if 'oracle' in programs else []), *ORDER)):
        record = execute(root / f'run-{index}-{key}', images[key], cases)
        for name, row in record.items():
            if expected.setdefault(name, row['checksum']) != row['checksum']:
                raise ValueError(f'{name} checksum mismatch for {key} in {root}')
        if key != 'oracle':
            runs.append((key, record))
    for key, folder in images.items():
        for unit in units:
            if sha256(folder / unit / 'program') != hashes[key][unit]:
                raise ValueError(f'{key} {unit} changed while running')
    if pins != inputs():
        raise ValueError('compiler, sysroot, library, linker or source changed during measurement')
    result = {'level': args.level, 'rows': args.rows, 'order': ORDER, 'checksums': expected,
              'products': hashes, 'sizes': sizes, 'builds': builds, 'runs': runs,
              'compile': {} if args.run_only else compare(builds), 'execute': compare(runs)}
    if args.assembly:
        result['assembly'] = disassemble(root, images, units)
    write_json(root / 'summary.json', result)
    if result['compile']:
        show('Compile', result['compile'])
    show('Execute', result['execute'])
    print('\nLinked bytes       base   candidate      text A      text B    reloc A    reloc B')
    for name in units:
        a, b = sizes['base'][name], sizes['candidate'][name]
        def fields(key):
            return ''.join(f'{r["sections"].get(key, 0):11d}' for r in (a, b))
        print(f'{name:<12} {a["bytes"]:10d} {b["bytes"]:10d} {fields(".text")} {fields(".rela.dyn")}')
    print(f'\n{len(cases)} checksums agreed with pinned rustc. Results in {root / "summary.json"}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--worker', action='store_true', help=argparse.SUPPRESS)
    parser.add_argument('--candidate', type=Path, default=ROOT / 'obj/toolchain/bin/rustgm')
    parser.add_argument('--sysroot', type=Path, help='explicit candidate sysroot')
    parser.add_argument('--baseline', type=Path, help='defaults to pinned rustc')
    parser.add_argument('--baseline-sysroot', type=Path)
    parser.add_argument('--case', action='append', choices=CASES)
    parser.add_argument('--level', type=int, choices=[0, 1, 2, 3], default=3)
    parser.add_argument('--rows', type=int, default=512)
    parser.add_argument('--assembly', action='store_true', help='save compressed objdump listings of the measured programs')
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--run-only', action='store_true', help='build once per compiler and measure execution')
    mode.add_argument('--also-metadata', action='store_true', help='add separate --emit=metadata measurements')
    args = parser.parse_args()
    if not 1 <= args.rows <= 8192:
        parser.error('--rows must be in 1..8192')
    folder = ROOT / 'obj/codegen-bench' / str(time.time_ns())
    started = time.monotonic()
    try:
        if not args.worker:
            # Acquire the measurement slot before the checkout's storage lock.
            command = [sys.executable, 'scripts/storage.py', 'run', '--prune-under',
                       'obj/codegen-bench', '--', sys.executable, str(Path(__file__).resolve()),
                       '--worker', *sys.argv[1:]]
            return run_guarded(ROOT, command, kind='exclusive' if discover(ROOT) else 'ordinary')
        run(args, folder)
        print(f'Measured and verified in {time.monotonic() - started:.2f} s')
    except (OSError, ValueError, subprocess.SubprocessError) as exc:
        print(f'codegen benchmark failed in {folder}: {exc}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
