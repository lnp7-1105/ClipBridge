import os
import select
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from selfhost import ROOT, collect


class SelfHost(unittest.TestCase):
    @unittest.skipUnless(sys.platform.startswith("linux"), "Linux terminal")
    def test_registration_terminal_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'register.sh').write_bytes(collect(server=True)['register.sh'])
            docker = root / 'docker'
            docker.write_text("""#!/bin/sh
case "$*" in
'compose -f compose.yaml up -d bridge') exit 0 ;;
'compose -f compose.yaml exec -T bridge node enrollment.mjs issue')
    [ ! -f registered ] || exit 0
    printf 'https://sync.example.org/#cb-connect=%043d' 0
    [ ! -f failed ] ;;
*) exit 1 ;;
esac
""")
            docker.chmod(0o700)
            link = root / 'connection.txt'

            def run(*args, ci=False, stdin_tty=True, stdout_tty=True, expected=0):
                master, slave = os.openpty()
                try:
                    env = {'PATH': tmp + ':' + os.defpath}
                    if ci:
                        env['CI'] = 'true'
                    result = subprocess.run(['sh', '-x', 'register.sh', *args], cwd=root,
                        env=env, stdin=slave if stdin_tty else subprocess.DEVNULL,
                        stdout=slave if stdout_tty else subprocess.PIPE,
                        stderr=subprocess.PIPE, timeout=5)
                    self.assertEqual(result.returncode, expected)
                    self.assertFalse(b'#cb-connect=0' in result.stderr)
                    output = result.stdout
                    if stdout_tty:
                        output = os.read(master, 4096) if select.select([master], [], [], 0)[0] else b''
                    self.assertFalse(any(root.glob('connection.txt.*')))
                    return output.decode().splitlines()
                finally:
                    os.close(slave)
                    os.close(master)

            lines = run()
            self.assertEqual(lines.count('https://sync.example.org/#cb-connect=' + '0' * 43), 1)
            self.assertTrue(any('粘贴专属地址' in line for line in lines))
            self.assertFalse(link.exists())
            (root / 'registered').touch()
            lines = run()
            self.assertTrue(any('已有电脑登记' in line for line in lines))
            self.assertFalse(any('#cb-connect=' in line for line in lines))
            self.assertFalse(link.exists())
            (root / 'registered').unlink()
            (root / 'failed').touch()
            self.assertFalse(any('#cb-connect=' in line for line in run(expected=1)))
            (root / 'failed').unlink()
            for args, options in [(('--file',), {}), ((), {'ci': True}),
                                  ((), {'stdin_tty': False}), ((), {'stdout_tty': False})]:
                self.assertFalse(any('#cb-connect=' in line for line in run(*args, **options)))
                self.assertEqual(link.stat().st_mode & 0o777, 0o600)
                link.unlink()

    @unittest.skipUnless(sys.platform.startswith("linux"), "Linux registration script")
    def test_admin_registration(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            files = collect(server=True)
            for name in ('register.sh', 'compose.yaml'):
                (root / name).write_bytes(files[name])
            docker = root / 'docker'
            docker.write_text("""#!/bin/sh
case "$*" in
'compose -f compose.yaml up -d bridge') touch started ;;
'compose -f compose.yaml exec -T bridge node enrollment.mjs issue') printf 'https://sync.example.org/#cb-connect=%043d' 0 ;;
'compose -f compose.yaml exec -T bridge node enrollment.mjs') read -r answer && [ "$answer" = y ] && touch confirmed ;;
*) exit 1 ;;
esac
""")
            docker.chmod(0o700)
            def register(*args):
                result = subprocess.run(['sh', 'register.sh', *args], cwd=root,
                    env={'PATH': tmp + ':' + os.defpath},
                    input='y\n', text=True, capture_output=True)
                self.assertFalse('#cb-connect=' in result.stdout + result.stderr)
                return result.returncode
            target = root / 'windows.id'
            self.assertNotEqual(register('cbw1-' + 'a' * 64), 0)
            self.assertFalse(target.exists())
            self.assertEqual(register(), 0)
            self.assertTrue((root / 'started').exists())
            link = root / 'connection.txt'
            self.assertEqual(link.stat().st_mode & 0o777, 0o600)
            self.assertTrue(link.read_text().startswith('https://sync.example.org/#cb-connect='))
            self.assertEqual(register(), 0)
            with link.open('a') as stream:
                stream.write('\nkeep my notes')
            self.assertNotEqual(register(), 0)
            self.assertTrue(link.read_text().endswith('keep my notes'))
            self.assertFalse((root / 'confirmed').exists())
            self.assertEqual(register('--approve'), 0)
            self.assertTrue((root / 'confirmed').exists())
            link.unlink()
            link.symlink_to('started')
            self.assertNotEqual(register(), 0)
            link.unlink()
            link.write_text('unrelated')
            self.assertNotEqual(register(), 0)
            self.assertEqual(link.read_text(), 'unrelated')
            link.unlink()
            self.assertEqual(target.read_bytes(), b'')
            legacy = 'cbw1-' + 'a' * 64
            target.write_text(legacy)
            self.assertEqual(register(), 0)
            self.assertEqual(target.read_text(), legacy)
            target.unlink()
            target.symlink_to('started')
            self.assertNotEqual(register(), 0)

    def test_release_documents(self):
        source, server = collect(), collect(server=True)
        self.assertIn(b'MIT License', source['LICENSE'])
        self.assertEqual(server['LICENSE'], source['LICENSE'])
        self.assertEqual(server['README.md'], source['SELFHOST.md'])
        self.assertNotEqual(source['README.md'], source['SELFHOST.md'])
        self.assertIn(b'v1.0.0', source['CHANGELOG.md'])
        for asset in ('Windows-x64', 'Server', 'Source', 'iPhone-signed'):
            self.assertIn(f'/releases/latest/download/ClipBridge-{asset}.zip', source['README.md'].decode())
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
