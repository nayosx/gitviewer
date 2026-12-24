"""Tests for local deployment transaction logic without touching an installed app."""
import importlib.util
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location('deploy_local', Path(__file__).with_name('deploy_local.py'))
deploy = importlib.util.module_from_spec(spec)
spec.loader.exec_module(deploy)


class DeploymentTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.installed = self.root / 'GitViewerRust.app'
        self.new = self.root / 'new.app'
        self.installed.mkdir()
        self.new.mkdir()
        (self.installed / 'version').write_text('old')
        (self.new / 'version').write_text('new')
        self.backups = self.root / 'backups'
        self.backups.mkdir()
        self.patches = [mock.patch.object(deploy, 'BACKUPS', self.backups),
                        mock.patch.object(deploy, 'JOURNAL', self.backups / 'transaction.json'),
                        mock.patch.object(deploy, 'validate_bundle', side_effect=deploy.digest_tree),
                        mock.patch.object(deploy, 'signing_team', return_value='not set'),
                        mock.patch.object(deploy, 'require_stopped')]
        for patch in self.patches:
            patch.start()

    def tearDown(self):
        for patch in reversed(self.patches):
            patch.stop()
        self.temp.cleanup()

    @staticmethod
    def ditto(*args, **_kwargs):
        shutil.copytree(args[-2], args[-1], symlinks=True)

    def test_replacement_preserves_previous_and_records_transaction(self):
        with mock.patch.object(deploy, 'run', side_effect=self.ditto):
            previous = deploy.replace(self.installed, self.new)
        self.assertEqual((self.installed / 'version').read_text(), 'new')
        self.assertEqual((previous / 'version').read_text(), 'old')
        self.assertTrue(deploy.JOURNAL.is_file())

    def test_failed_second_rename_restores_original(self):
        real_rename = deploy.os.rename
        def rename(source, destination):
            if '.new-' in str(source):
                raise OSError('simulated replacement failure')
            return real_rename(source, destination)
        with mock.patch.object(deploy, 'run', side_effect=self.ditto), mock.patch.object(deploy.os, 'rename', side_effect=rename):
            with self.assertRaises(OSError):
                deploy.replace(self.installed, self.new)
        self.assertEqual((self.installed / 'version').read_text(), 'old')
        self.assertFalse(deploy.JOURNAL.exists())

    def test_recover_after_interrupted_rename(self):
        previous = self.root / '.GitViewerRust.app.previous-test'
        self.installed.rename(previous)
        deploy.write_journal({'installation': str(self.installed), 'previous': str(previous), 'stage': 'unused'})
        self.assertTrue(deploy.recover_interrupted(self.installed))
        self.assertEqual((self.installed / 'version').read_text(), 'old')
        self.assertFalse(deploy.JOURNAL.exists())

    def test_digest_changes_with_content_and_permissions(self):
        before = deploy.digest_tree(self.installed)
        (self.installed / 'version').write_text('changed')
        self.assertNotEqual(before, deploy.digest_tree(self.installed))
        before = deploy.digest_tree(self.installed)
        (self.installed / 'version').chmod(0o700)
        self.assertNotEqual(before, deploy.digest_tree(self.installed))


if __name__ == '__main__':
    unittest.main()
