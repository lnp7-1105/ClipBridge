import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from selfhost import ROOT, collect


class SelfHost(unittest.TestCase):
    def test_release_documents(self):
        source, server = collect(), collect(server=True)
        self.assertIn(b'MIT License', source['LICENSE'])
        self.assertEqual(server['LICENSE'], source['LICENSE'])
        self.assertEqual(server['README.md'], source['SELFHOST.md'])
        self.assertNotEqual(source['README.md'], source['SELFHOST.md'])
        self.assertIn(b'license = "MIT"', source['rust-client/Cargo.toml'])
        self.assertIn(b'qrcode', source['THIRD-PARTY-NOTICES.txt'])
        for signer in ('shortcuty', 'hubsign'):
            workflow = source[f'.github/workflows/{signer}.yml'].decode()
            self.assertIn(f'dist/{signer}/LICENSE', workflow)
            for name in ('剪桥临传', '剪桥历史'):
                self.assertIn(f'dist/{signer}/{name}1.0.shortcut', workflow)

    def test_compose(self):
        files = collect(server=True)
        compose = files['compose.yaml'].decode()
        for name in files:
            if name.endswith(('.mjs', '.html')):
                self.assertIn(f'./{name}:/srv/{name}:ro', compose)
        self.assertNotIn('8443:', compose)
        self.assertIn('network_mode: service:gateway', compose)
        self.assertIn('127.0.0.1:8443', files['Caddyfile'].decode())
        self.assertIn('create_host_path: false', compose)
        self.assertNotIn('build:', compose)

    def test_clean_archive_round_trip(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            archive = root / 'src.zip'
            cmd = [sys.executable, ROOT / 'selfhost.py', '--source', '--out', archive]
            subprocess.run(cmd, check=True)
            self.assertNotEqual(subprocess.run(cmd, stderr=subprocess.PIPE).returncode, 0)
            with zipfile.ZipFile(archive) as z:
                for name in z.namelist():
                    self.assertFalse(name.endswith(('.shortcut', '.exe', '.access', '.pem', '.key', '.id')))
                    self.assertFalse(any(s in name for s in ('pilot-private/', '.git/', '.pilot-ops/')))
                    self.assertNotIn(b'/home/' + b'dev/', z.read(name))
                z.extractall(root)
            server = root / 'server.zip'
            subprocess.run([sys.executable, root / 'ClipBridge/selfhost.py', '--server', '--out', server], check=True)
            with zipfile.ZipFile(server) as z:
                self.assertEqual({n.removeprefix('ClipBridge/'): z.read(n) for n in z.namelist()}, collect(True))


if __name__ == '__main__':
    unittest.main()
