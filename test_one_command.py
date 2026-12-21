import os
from pathlib import Path
import select
import shutil
import subprocess
import sys
import tempfile
import unittest

from selfhost import ROOT, SERVER, collect


@unittest.skipUnless(sys.platform.startswith('linux'), 'Linux installer')
class OneCommand(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'deploy.txt'
            subprocess.run([sys.executable, ROOT / 'selfhost.py', '--command',
                            '--out', path], check=True)
            cls.command = path.read_text(encoding='ascii')
            script = Path(tmp) / 'install.sh'
            subprocess.run([sys.executable, ROOT / 'selfhost.py', '--installer',
                            '--out', script], check=True)
            cls.script = script.read_bytes()

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.home = Path(directory.name)
        self.target = self.home / 'ClipBridge'
        self.docker = self.home / 'docker'
        self.docker.write_text("""#!/bin/sh
set -eu
case "$*" in
'context inspect --format {{.Endpoints.docker.Host}}') echo unix:///var/run/docker.sock ;;
'info --format {{.ServerVersion}}') echo 28.0.0 ;;
'compose version --short') echo "${VERSION:-v2.17.0}" ;;
'ps -aq --filter label=com.docker.compose.project=clipbridge') echo "${OLD_CONTAINER:-}" ;;
'volume ls -q --filter label=com.docker.compose.project=clipbridge') echo "${OLD_VOLUME:-}" ;;
'volume ls -q --filter name=^clipbridge_(pairing|certificates|gateway_config)$') echo "${NAME_CONFLICT:-}" ;;
'compose -f compose.yaml up -d bridge')
    [ -z "${CLIPBRIDGE_DOMAIN:-}${COMPOSE_PROJECT_NAME:-}" ] || exit 4
    touch "$HOME/started"
    [ -z "${FAIL_UP:-}" ] ;;
'compose -f compose.yaml exec -T bridge node enrollment.mjs issue')
    printf 'https://sync.example.org/#cb-connect=%043d' 0 ;;
*) exit 8 ;;
esac
""")
        self.docker.chmod(0o700)
        for tool in ('sudo', 'apt-get', 'systemctl'):
            (self.home / tool).symlink_to('/bin/false')

    def launch(self, domain='sync.example.org', *, command=None, ok=True, **options):
        env = dict(HOME=str(self.home), PATH=str(self.home) + ':' + os.defpath,
                   CLIPBRIDGE_DOMAIN='other.example.org', COMPOSE_PROJECT_NAME='other', **options)
        master, slave = os.openpty()
        try:
            os.write(master, (domain + '\n').encode())
            run = subprocess.run(['bash', '-c', command or self.command], cwd=self.home,
                                 stdin=slave, stdout=slave, stderr=subprocess.PIPE, env=env, timeout=10)
            self.assertEqual(run.returncode == 0, ok)
            self.assertNotIn(b'#cb-connect=', run.stderr)
            if select.select([master], [], [], 0)[0]:
                return os.read(master, 4096).decode()
            return ''
        finally:
            os.close(slave)
            os.close(master)

    def test_interactive_install_and_retry(self):
        self.assertEqual(self.command.splitlines(), [self.command])
        output = self.launch('bad/path\na:8443\ninvalid$(id).org\nhttps://Sync.Example.ORG/')
        self.assertEqual(output.count('请输入有效域名'), 3)
        self.assertEqual(output.count('#cb-connect='), 1)
        self.assertTrue((self.home / 'started').exists())
        self.assertEqual(self.target.stat().st_mode & 0o777, 0o700)
        config = self.target / '.env'
        self.assertEqual(config.stat().st_mode & 0o777, 0o600)
        self.assertTrue(config.read_text().strip().endswith('=sync.example.org'))
        self.assertFalse((self.target / 'connection.txt').exists())
        for name, data in collect(True).items():
            if name != 'README.md':
                self.assertTrue((self.target / name).read_bytes() == data)
                self.assertEqual((self.target / name).stat().st_mode & 0o777, 0o644)
        (self.home / 'started').unlink()
        self.launch('other.example.org', ok=False)
        self.assertFalse((self.home / 'started').exists())
        self.assertTrue(config.read_text().strip().endswith('=sync.example.org'))

    def test_refuse_existing_projects_and_incompatible_hosts(self):
        for opts in [dict(OLD_CONTAINER='yes'), dict(OLD_VOLUME='yes'), dict(NAME_CONFLICT='yes'),
                     dict(VERSION='2.16.9'), dict(DOCKER_HOST='ssh://invalid.example.org')]:
            self.launch(ok=False, **opts)
            self.assertFalse(self.target.exists())
        self.launch('', ok=False)
        self.assertFalse(self.target.exists())
        self.target.symlink_to(self.home / 'missing')
        self.launch(ok=False)
        self.assertFalse((self.home / 'missing').exists())
        self.assertFalse((self.home / 'started').exists())

    def test_corrupt_paste_does_not_install(self):
        self.launch(command=self.command[:-4], ok=False)
        self.assertFalse(self.target.exists())
        self.assertFalse((self.home / 'started').exists())

    @unittest.skipUnless(shutil.which('curl') and shutil.which('script'), 'curl and util-linux')
    def test_curl_installer_reads_domain_from_tty(self):
        script = self.home / 'install.sh'
        self.assertIn(self.command.partition(' ')[2].encode(), self.script)
        env = dict(HOME=str(self.home), PATH=str(self.home) + ':' + os.defpath)
        def run():
            return subprocess.run(['script', '-qec', 'curl -qfsS "file://$HOME/install.sh" | sh',
                                   '/dev/null'], cwd=self.home, env=env, capture_output=True,
                                  input=b'sync.example.org\n', timeout=10)
        script.write_bytes(self.script.rsplit(b')', 1)[0])
        self.assertNotEqual(run().returncode, 0)
        self.assertFalse(self.target.exists())
        script.write_bytes(self.script)
        result = run()
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stdout.count(b'#cb-connect='), 1)
        self.assertFalse((self.target / 'connection.txt').exists())

    def test_piped_install_without_terminal_stops(self):
        result = subprocess.run(['sh'], input=self.script, cwd=self.home, start_new_session=True,
                                env=dict(HOME=str(self.home), PATH=str(self.home) + ':' + os.defpath),
                                capture_output=True, timeout=10)
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(self.target.exists())

    def test_ci_keeps_link_private(self):
        self.assertNotIn('#cb-connect=', self.launch(CI='true'))
        self.assertEqual((self.target / 'connection.txt').stat().st_mode & 0o777, 0o600)

    def test_start_failure_keeps_retry_files(self):
        self.assertNotIn('#cb-connect=', self.launch(FAIL_UP='1', ok=False))
        self.assertTrue((self.target / 'register.sh').is_file())
        self.assertFalse((self.target / 'connection.txt').exists())
        retry = 'python3 -I ~/ClipBridge/deploy.py'
        (self.home / 'started').unlink()
        self.launch(command=retry, DOCKER_HOST='tcp://invalid.example.org', ok=False)
        self.assertFalse((self.home / 'started').exists())
        self.assertEqual(self.launch(command=retry).count('#cb-connect='), 1)
        self.assertTrue((self.home / 'started').exists())

    def test_reject_symlinked_installer_source(self):
        for name in [*SERVER, 'SELFHOST.md', 'selfhost.py']:
            (self.home / name).write_bytes((ROOT / name).read_bytes())
        (self.home / 'one_command.py').symlink_to(ROOT / 'one_command.py')
        result = subprocess.run([sys.executable, 'selfhost.py', '--command', '--out', 'command.txt'],
                                cwd=self.home, capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.home / 'command.txt').exists())


if __name__ == '__main__':
    unittest.main()
