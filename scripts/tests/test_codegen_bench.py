"""The small native benchmark compares paired samples and the actual linked inputs."""
import gzip
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import codegen_bench as bench


class CodegenBench(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)

    def test_controls_do_not_contribute_to_the_estimate(self):
        values = [1000, 1200, 94, 79, 81, 106]
        trials = [(arm, {'case': {'instructions': n, 'wall_seconds': n / 2000}})
                  for arm, n in zip(bench.ORDER, values)]
        result = bench.compare(trials)['case']
        self.assertEqual(result['base'], 100)
        self.assertEqual(result['candidate'], 80)
        self.assertAlmostEqual(result['change'], -0.2)
        self.assertAlmostEqual(result['calibration'], 200 / 1100)
        self.assertAlmostEqual(result['base_spread'], 0.12)
        self.assertAlmostEqual(result['base_ms'], 50)
        self.assertAlmostEqual(result['candidate_ms'], 40)
        with self.assertRaises(ValueError):
            bench.compare(trials[:-1])
        with self.assertRaises(ValueError):
            bench.compare([*trials[:-1], ('base', {})])
        trials[2][1]['case']['instructions'] = 0
        with self.assertRaises(ValueError):
            bench.compare(trials)

    def test_linker_input_must_match(self):
        receipt = self.root / 'link'
        flags = [b'/pinned', b'-flavor', b'gnu', b'--gc-sections', b'-O1', b'--threads=1', b'']
        receipt.write_bytes(b'\0'.join(flags))
        bench.verify_link(receipt, '/pinned')
        with self.assertRaises(ValueError):
            bench.verify_link(receipt, '/other')
        receipt.write_bytes(b'\0'.join(flags).replace(b'--threads=1', b'--threads=8'))
        with self.assertRaises(ValueError):
            bench.verify_link(receipt, '/pinned')
        receipt.write_bytes(b'\0'.join([*flags[:3], b'--no-gc-sections', *flags[3:]]))
        with self.assertRaises(ValueError):
            bench.verify_link(receipt, '/pinned')

    def test_local_library_is_part_of_compiler_identity(self):
        path = 'obj/backend/pins/' + 'a' * 64 + '/liburc_c_api.so'
        app = self.root / 'bin/rustgm'
        app.parent.mkdir()
        app.write_text('load ' + path)
        library = self.root / path
        library.parent.mkdir(parents=True)
        hosted = self.root / 'lib/rustlib' / bench.TARGET / 'lib/hosted-unwind'
        hosted.mkdir(parents=True)
        for name in ('library.o', 'crates', 'std.rmeta'):
            (hosted / name).write_text(name)
        with self.assertRaises(ValueError):
            bench.compiler_inputs(app, self.root)
        library.write_text('first')
        before = bench.compiler_inputs(app, self.root)
        library.write_text('second')
        after = bench.compiler_inputs(app, self.root)
        self.assertEqual(set(before), set(after))
        self.assertEqual([p for p in before if before[p] != after[p]], [str(library)])

    def test_table_has_separate_initializers_and_a_nonempty_control(self):
        bench.freeze(self.root, 64)
        text = (self.root / 'rows.rs').read_text()
        self.assertEqual(text.count('..Definition::EMPTY'), 64)
        self.assertEqual(text.count('weights: &[1, 2]'), 4)

    def test_journal_clients_only_change_the_barrier_location(self):
        direct, separate = map(bench.client, ('journal', 'journal-call'))
        self.assertNotEqual(direct, separate)
        self.assertEqual(bench.CASES[direct], bench.CASES[separate])
        self.assertEqual(bench.source_args(separate), [*bench.source_args(direct), '--cfg', 'barrier_call'])

        def mismatch(folder, program, args, env):
            self.assertEqual(program, self.root / folder.name / 'program')
            folder.mkdir()
            (folder / 'stdout').write_bytes(b'1\n' if folder.name == direct else b'2\n')
            return {}

        with patch.object(bench, 'measured', side_effect=mismatch):
            with self.assertRaisesRegex(ValueError, 'journal variants disagree'):
                bench.execute(self.root, self.root, (direct, separate))

    def test_lowering_program_checks_its_case_and_hex_result(self):
        def run(folder, program, args, env):
            self.assertEqual(program, self.root / 'lowering/program')
            self.assertEqual(args, [folder.name.removeprefix('lowering-')])
            folder.mkdir()
            (folder / 'stdout').write_bytes(b'lookup 0123456789abcdef\n')
            return {}

        with patch.object(bench, 'measured', side_effect=run):
            result = bench.execute(self.root, self.root, ['lowering-lookup'])
            self.assertEqual(result['lowering-lookup']['checksum'], 'lookup 0123456789abcdef')
            with self.assertRaisesRegex(ValueError, 'invalid checksum'):
                bench.execute(self.root, self.root, ['lowering-insert'])
        self.assertEqual(bench.client('lookup'), 'bench')

    def test_disassembly_uses_each_measured_image(self):
        images = {'base': self.root / '0-base', 'candidate': self.root / '1-candidate'}
        units = ('minimal', 'bench')

        def listing(command, *, cwd, timeout):
            self.assertEqual(command[-1], 'program')
            return str(cwd).encode()

        with patch.object(bench.subprocess, 'check_output', side_effect=listing):
            files = bench.disassemble(self.root, images, units)
        for arm, folder in images.items():
            for unit in units:
                encoded = (self.root / files[arm][unit]).read_bytes()
                self.assertEqual(gzip.decompress(encoded), str(folder / unit).encode())
