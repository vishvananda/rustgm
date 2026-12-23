"""The PA46 whole-graph procedure keeps frozen inputs and a strict stage chain."""
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import build_self_hosting as whole
from compare_self_hosting import compare
from host_process import digest
import link_self_hosting as link_stage
from link_self_hosting import stage_inputs
from stage1_run import artifact


ELF_OBJECT = bytes.fromhex('7f454c4602010100000000000000000001003e00') + b'native object'


class StrictSelfHosting(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name).resolve()
        self.sources = self.home / 'inputs'
        self.sources.mkdir()
        for name in ('core.rs', 'dependency.rs', 'main.rs'):
            (self.sources / name).write_text('// original source\n')
        self.configuration = {
            'core': {'path': 'core.rs', 'disambiguator': 'frozen_core', 'cfg': ['checked']},
            'guests': [
                {'name': 'dependency', 'edition': '2018', 'path': 'dependency.rs'},
                {'name': 'app', 'edition': '2024', 'path': 'main.rs', 'cfg': []},
            ],
        }
        self.tools = {
            'cppgm': {'sha256': 'pinned cppgm'}, 'linker': {'sha256': 'pinned linker'},
            'backend_lock_sha256': 'pinned backend lock',
        }
        self.plan = self.home / 'graph.json'
        self.stage0 = self.home / 'stage0'
        self.stage0.write_bytes(b'maintainer compiler')
        with patch.object(whole, 'tool_pins', return_value=whole.link_pins(self.tools)):
            whole.freeze(self.configuration, self.sources, self.stage0, self.stage0, self.plan)
        self.stages = [self.home / f'stage{i}' / 'target' for i in (1, 2)]
        self.links = [stage.parent / 'native' / 'rustgm' for stage in self.stages]

    @staticmethod
    def measure(command, *, cwd, stdout, stderr, limit, environment, diagnostic=''):
        stdout.write_text('')
        stderr.write_text(diagnostic)
        output = Path(command[command.index('-o') + 1])
        if '--emit-object' in command:
            output.write_bytes(ELF_OBJECT)
        else:
            output.write_bytes(b'whole graph LowIR')
        links = Path(command[command.index('--native-links-output') + 1])
        links.write_text('{"schema":1,"target":"x86_64-linux","libraries":[]}')
        return {'argv': command, 'cwd': str(cwd), 'status': 0,
                'timed_out': False, 'signal': None}

    def build(self, index, compiler, diagnostic=''):
        def measure(*args, **kwargs):
            return self.measure(*args, **kwargs, diagnostic=diagnostic)

        with patch.object(whole, 'measure', side_effect=measure):
            return whole.build(self.plan, self.sources, compiler, digest(compiler),
                               self.stages[index], 20)

    def link(self, index, receipt):
        folder = self.stages[index]
        compiler = self.links[index]
        compiler.parent.mkdir()
        compiler.write_bytes(b'self-built compiler')
        target = folder / 'receipt.json'
        unit = whole.binary_unit(receipt['graph'])
        native = compiler.parent / f'unit-{unit}.o'
        native.write_bytes(ELF_OBJECT)
        whole.save(compiler.parent / 'receipt.json', {
            'state': 'complete',
            'target_receipt': str(target), 'target_sha256': digest(target),
            'linked_compiler': artifact(compiler),
            'units': stage_inputs(folder, receipt, None),
            'tools': self.tools,
            'objects': [{'unit': unit, 'path': str(native), 'sha256': digest(native)}],
            'implementation_sha256': {'link_self_hosting.py': 'pinned stage linker'},
        })

    def stages_and_links(self):
        first = self.build(0, self.stage0)
        self.link(0, first)
        second = self.build(1, self.links[0])
        self.link(1, second)
        return first, second

    def test_same_graph_reproduces_outputs_and_retains_compiler_chain(self):
        first, _ = self.stages_and_links()
        argument = first['command']['argv']
        self.assertLess(argument.index('dependency@2018=dependency.rs'),
                        argument.index('app@2024=main.rs'))
        self.assertEqual(argument[argument.index('--source-guest-cfg') + 1], 'app')
        self.assertEqual(argument[-1], 'core.rs')
        result = compare(*self.stages, *self.links)
        self.assertEqual(result['bringup_records'], 0)
        self.assertEqual(result['linked_compiler']['sha256'], digest(self.links[0]))
        self.assertEqual(set(result['outputs']), {'lowir', 'native_links'})

    def test_link_optimization_must_match_even_for_equal_artifacts(self):
        self.stages_and_links()
        for level, binary in enumerate(self.links):
            path = binary.parent / 'receipt.json'
            receipt = json.loads(path.read_bytes())
            receipt['tools']['object_optimization'] = level
            whole.save(path, receipt)
        with self.assertRaisesRegex(ValueError, 'different native link tools'):
            compare(*self.stages, *self.links)

    def freeze_pa46(self, transport):
        self.plan.unlink()
        self.tools['object_optimization'] = 3
        pins = whole.link_pins(self.tools)
        with patch.object(whole, 'tool_pins', return_value=pins):
            whole.freeze(self.configuration, self.sources, self.stage0, self.stage0, self.plan,
                         bootstrap={'artifact': transport, 'optimization': 3})

    def test_pa46_accepts_direct_object_transport_and_freezes_o3(self):
        self.freeze_pa46('object')
        first, _ = self.stages_and_links()
        self.assertEqual(first['command']['argv'][1:3], ['--emit-object', '--object-opt-level=3'])
        self.assertEqual(set(first['outputs']), {'object', 'native_links'})
        self.assertFalse(any(stage.joinpath('program.lowir').exists() for stage in self.stages))
        self.assertEqual(compare(*self.stages, *self.links)['outputs']['object']['sha256'],
                         digest(Path(first['outputs']['object']['path'])))
        path = self.links[1].parent / 'receipt.json'
        receipt = json.loads(path.read_bytes())
        receipt['tools']['object_optimization'] = 0
        whole.save(path, receipt)
        with self.assertRaisesRegex(ValueError, 'optimization differs from the frozen PA46'):
            compare(*self.stages, *self.links)

    def test_pa46_lowir_dumps_are_not_fixed_point_outputs(self):
        self.freeze_pa46('lowir')
        first = self.build(0, self.stage0)
        self.link(0, first)
        second = self.build(1, self.links[0])
        diagnostic = Path(second['outputs']['lowir']['path'])
        diagnostic.write_bytes(b'different serialization of the same whole graph')
        second['outputs']['lowir'] = artifact(diagnostic)
        whole.save(self.stages[1] / 'receipt.json', second)
        self.link(1, second)
        self.assertEqual(set(compare(*self.stages, *self.links)['outputs']), {'object'})
        native = self.links[1].parent / f"unit-{whole.binary_unit(second['graph'])}.o"
        native.write_bytes(ELF_OBJECT + b'different, even though the executable still matches')
        with self.assertRaisesRegex(ValueError, 'native compiler object differs between stages'):
            compare(*self.stages, *self.links)

    def test_pa46_direct_object_goes_straight_to_the_host_linker(self):
        self.tools = {
            'cppgm': {'sha256': digest(self.stage0)}, 'linker': {'sha256': digest(self.stage0)},
            'backend_lock_sha256': digest(link_stage.backend.ROOT / 'backend.lock.json'),
        }
        self.freeze_pa46('object')
        first = self.build(0, self.stage0)

        def linker(command, **_options):
            self.assertEqual(Path(command[1]).read_bytes(), ELF_OBJECT)
            Path(command[-1]).write_bytes(b'linked compiler')
            return {'argv': list(map(str, command)), 'status': 0, 'signal': None, 'timed_out': False}

        out = self.links[0].parent
        with (patch.object(link_stage.backend, 'load_tools', return_value={'cppgm': self.stage0}),
              patch.object(link_stage.backend, 'emit_object', side_effect=AssertionError('text path used')),
              patch.object(link_stage, 'measure', side_effect=linker)):
            with self.assertRaisesRegex(ValueError, 'optimization differs from the frozen PA46'):
                link_stage.link(self.stages[0], None, out, self.stage0, digest(self.stage0),
                                optimization=0)
            receipt = link_stage.link(self.stages[0], None, out, self.stage0, digest(self.stage0),
                                      optimization=3)
        self.assertEqual([row['name'] for row in receipt['commands']], ['link'])
        self.assertEqual(receipt['objects'][0]['sha256'], first['outputs']['object']['sha256'])

    def test_changed_source_byte_breaks_frozen_inventory(self):
        (self.sources / 'dependency.rs').write_text('// changed source\n')
        with self.assertRaisesRegex(ValueError, 'source inventory differs'):
            self.build(0, self.stage0)

    def test_zero_exit_with_a_waiver_fails_strict_stage(self):
        with self.assertRaisesRegex(ValueError, 'reports a bring-up record'):
            self.build(0, self.stage0, diagnostic='bringup-waived\tcontract\n')
        receipt = json.loads((self.stages[0] / 'receipt.json').read_bytes())
        self.assertEqual(receipt['state'], 'failed')

    def test_changed_lowir_cannot_reproduce_stage_one(self):
        first, _ = self.stages_and_links()
        lowir = Path(first['outputs']['lowir']['path'])
        lowir.write_bytes(b'whole graph LowIx')
        with self.assertRaisesRegex(ValueError, 'lowir differs between stages'):
            compare(*self.stages, *self.links)

    def test_stage_two_requires_the_linked_stage_one_compiler(self):
        first = self.build(0, self.stage0)
        self.link(0, first)
        second = self.build(1, self.stage0)
        self.link(1, second)
        with self.assertRaisesRegex(ValueError, 'stage 2 did not use'):
            compare(*self.stages, *self.links)


if __name__ == '__main__':
    unittest.main()
