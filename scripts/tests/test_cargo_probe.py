"""Cargo probe rules that need no compiler: macro hosts that use macro hosts."""
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import cargo_probe


class NestedMacroHosts(unittest.TestCase):
    """`outer` is a macro crate whose library dependency `uses` expands the
    macro crate `inner`, as educe's enum-ordinalize uses its derive crate."""

    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        self.out = self.root / 'target'
        self.out.mkdir()
        rows = [self.unit('inner', 'proc-macro', []),
                self.unit('uses', 'lib', [('inner', 'libinner-h.so')]),
                self.unit('outer', 'proc-macro', [('uses', 'libuses-h.rlib')]),
                self.unit('other', 'proc-macro', [('uses', 'libuses-h.rlib')])]
        (self.root / 'record.jsonl').write_text(''.join(json.dumps(row) + '\n' for row in rows))
        patch = mock.patch.object(cargo_probe, 'hosted_names', return_value=set())
        patch.start()
        self.addCleanup(patch.stop)
        self.graph = cargo_probe.Graph(self.root)
        self.built = []

    def unit(self, name, kind, externs):
        package = self.root / name
        (package / 'src').mkdir(parents=True)
        source = package / 'src/lib.rs'
        source.write_text('')
        (self.out / f'{name}-h.d').write_text(f'{source}:\n')
        argv = ['rustc', '--crate-name', name, '--edition=2021', str(source),
                '--crate-type', kind, '-C', 'extra-filename=-h', '--out-dir', str(self.out)]
        for alias, artifact in externs:
            argv += ['--extern', f'{alias}={self.out / artifact}']
        return {'argv': argv, 'cwd': str(package),
                'env': {'CARGO_MANIFEST_DIR': str(package), 'CARGO_PKG_NAME': name}}

    def build_graph(self, graph, inputs, compiler, *, timeout, arguments):
        self.built.append((graph['crate'], [guest['name'] for guest in graph['guests']],
                           list(arguments)))
        if graph['crate'] in self.failing:
            raise ValueError('interface session failed')
        return {'cached': False, 'interface': {'path': f"/hosts/{graph['crate']}.interface"},
                'executable': {'path': f"/hosts/{graph['crate']}"}}

    def ensure(self, name, hosts, failing=()):
        self.failing = set(failing)
        return cargo_probe.ensure_host(self.graph, self.graph.units[f'{name}-h'],
                                       Path('/compiler'), hosts, self.build_graph)

    def test_inner_host_is_built_first_and_handed_to_the_user_guest(self):
        hosts = {}
        with mock.patch('builtins.print'):
            outer = self.ensure('outer', hosts)
        self.assertNotIn('error', outer)
        self.assertEqual(self.built, [
            ('inner', ['inner'], []),
            ('outer', ['uses', 'outer'],
             ['--source-guest-proc-macro-extern', 'uses=inner=/hosts/inner.interface',
              '--source-guest-proc-macro-host', 'uses=inner=/hosts/inner'])])
        self.assertEqual(sorted(hosts), ['inner-h', 'outer-h'])

    def test_each_inner_host_is_built_once_per_probe(self):
        hosts = {}
        with mock.patch('builtins.print'):
            self.ensure('outer', hosts)
            self.ensure('other', hosts)
        self.assertEqual([crate for crate, _, _ in self.built], ['inner', 'outer', 'other'])

    def test_an_unavailable_inner_host_makes_its_user_unavailable(self):
        hosts = {}
        with mock.patch('builtins.print'):
            outer = self.ensure('outer', hosts, failing={'inner'})
        self.assertEqual([crate for crate, _, _ in self.built], ['inner'])
        self.assertEqual(hosts['inner-h'], {'error': 'interface session failed'})
        self.assertIn('macro host inner:proc-macro:inner is unavailable', outer['error'])


if __name__ == '__main__':
    unittest.main()
