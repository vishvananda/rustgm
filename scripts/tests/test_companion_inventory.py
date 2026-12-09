"""Whole releases claim exact, disjoint companion sources without loosening discovery."""
from hashlib import sha256
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from course import load_cases
from export_assignments import companion_files


class CompanionInventory(unittest.TestCase):
    def setUp(self):
        scratch = TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        self.stage = 'pa42'
        self.tests = self.root / self.stage / 'tests'
        self.tests.mkdir(parents=True)
        self.put('assignments.json', {'stages': [{'path': self.stage, 'status': 'implemented'}]})
        case = {'path': 'tests/text.rs', 'exit_status': 0}
        self.manifest = {'schema': 1, 'mode': '--emit-lowir', 'edition': '2024', 'cases': [case],
                         'companion_inventory': 'tests/companion-inventory.json'}
        self.put('pa42/tests/manifest.json', self.manifest)
        self.body = b'fn main() {}\n'
        for name in ('text.rs', 'native.rs'):
            (self.tests / name).write_bytes(self.body)
        self.hash = sha256(self.body).hexdigest()
        self.inventory = {'schema': 1, 'stage': self.stage,
                          'suites': [{'id': 'native', 'files': {'tests/native.rs': self.hash}}]}
        self.update_inventory()

    def put(self, path, value):
        (self.root / path).write_text(json.dumps(value) + '\n')

    def update_inventory(self):
        self.put('pa42/tests/companion-inventory.json', self.inventory)

    def test_exact_ownership(self):
        _, cases = load_cases(self.root, self.stage)
        self.assertEqual([case['path'] for case in cases], ['tests/text.rs'])
        (self.tests / 'unknown.rs').write_bytes(self.body)
        with self.assertRaisesRegex(ValueError, 'undiscovered or missing fixtures'):
            load_cases(self.root, self.stage)

    def test_export_keeps_the_exact_inventory_and_claimed_sources(self):
        with patch('export_assignments.git_json', return_value=self.inventory) as read:
            paths = companion_files('version', self.stage, self.manifest)
            self.assertEqual(paths, {'pa42/tests/companion-inventory.json', 'pa42/tests/native.rs'})
            read.assert_called_once_with('version', 'pa42/tests/companion-inventory.json')
        self.inventory['suites'][0]['files']['../../dev/src/private.rs'] = self.hash
        with patch('export_assignments.git_json', return_value=self.inventory):
            with self.assertRaises(ValueError):
                companion_files('version', self.stage, self.manifest)

    def test_changed_and_duplicate_inputs(self):
        (self.tests / 'native.rs').write_bytes(b'fn wrong() {}\n')
        with self.assertRaisesRegex(ValueError, 'invalid or changed companion source'):
            load_cases(self.root, self.stage)
        (self.tests / 'native.rs').write_bytes(self.body)
        self.inventory['suites'][0]['files']['tests/text.rs'] = self.hash
        self.update_inventory()
        with self.assertRaisesRegex(ValueError, 'also declared by text cases'):
            load_cases(self.root, self.stage)


if __name__ == '__main__':
    unittest.main()
