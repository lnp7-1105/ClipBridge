from io import BytesIO
from pathlib import Path
import tempfile
import unittest
from unittest.mock import call, patch
import zipfile

import iphone_release as release


class IphoneRelease(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.work = Path(tmp.name)
        unsigned = self.work / 'shortcuts/dist'
        unsigned.mkdir(parents=True)
        for name in release.NAMES:
            (unsigned / (name + '-unsigned.shortcut')).write_bytes(name.encode())
        self.output = self.work / 'local.zip'
        for p in (patch.object(release, 'OUTPUT', self.output), patch.object(release, 'verify_payload')):
            self.addCleanup(p.stop)
            p.start()

    def make_package(self):
        return release.package(self.work, lambda name: name.encode())

    def test_license_must_not_be_a_symlink(self):
        try:
            (self.work / 'LICENSE').symlink_to(release.ROOT / 'LICENSE')
        except OSError as error:
            self.skipTest(str(error))
        with patch.object(release, 'ROOT', self.work), self.assertRaisesRegex(ValueError, 'LICENSE'):
            self.make_package()

    def test_only_verified_files_and_license(self):
        data = self.make_package()
        self.assertEqual(release.verify_payload.call_args_list,
                         [call(n.encode(), (n + '.shortcut').encode()) for n in release.NAMES])
        with zipfile.ZipFile(BytesIO(data)) as archive:
            self.assertEqual(archive.namelist(), [n + '.shortcut' for n in release.NAMES] + ['LICENSE'])
            self.assertEqual(archive.read('LICENSE'), (release.ROOT / 'LICENSE').read_bytes())
        self.assertEqual(data, self.make_package())
        release.verify_payload.side_effect = [None, ValueError('wrong workflow')]
        with self.assertRaises(ValueError):
            self.make_package()

    @patch('iphone_release.subprocess.check_output')
    def test_release_must_match_and_not_have_asset(self, view):
        for repo, tag in [('org/name', 'v2.0'), ('org/name', 'v1.0'), ('--help', 'v1.0.0')]:
            with self.assertRaises(ValueError):
                release.check_target(repo, tag)
        view.assert_not_called()
        view.return_value = b'{"tagName":"v1.0.0","assets":[{"name":"ClipBridge-iPhone-signed.zip"}]}'
        with self.assertRaisesRegex(ValueError, '不会覆盖'):
            release.check_target('org/name', 'v1.0.0')

    @patch('iphone_release.subprocess.run')
    @patch('iphone_release.subprocess.check_output', return_value=b'{"tagName":"v1.0.0","assets":[]}')
    def test_upload_checks_archive_and_never_clobbers(self, view, run):
        data = self.make_package()
        self.output.write_bytes(data + b'unexpected')
        with self.assertRaises(ValueError):
            release.upload(self.work, 'org/name', 'v1.0.0')
        run.assert_not_called()
        self.output.write_bytes(data)
        with patch('builtins.print'):
            release.upload(self.work, 'org/name', 'v1.0.0')
        self.assertEqual((self.work / release.ASSET).read_bytes(), data)
        run.assert_called_once_with(['gh', 'release', 'upload', 'v1.0.0', release.ASSET,
                                     '--repo', 'org/name'], cwd=self.work, check=True)


if __name__ == '__main__':
    unittest.main()
