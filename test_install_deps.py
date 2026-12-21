"""Exercise the generated installer with a private PATH and simulated system tools."""
import os
from pathlib import Path
import select
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from selfhost import ROOT, install_script
import one_command


@unittest.skipUnless(sys.platform.startswith('linux'), 'Linux installer')
class InstallerDeps(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.script = install_script()

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.bin = self.home / 'bin'
        self.bin.mkdir()
        # No package manager, sudo, Docker or network client from the host.
        for name in ('awk', 'cat', 'chmod', 'dd', 'dirname', 'dpkg', 'grep', 'install',
                     'ln', 'mktemp', 'readlink', 'rm', 'sh', 'touch', 'uname'):
            (self.bin / name).symlink_to(shutil.which(name))
        self.tool('id', 'echo 1000')
        self.tool('sudo', '''[ "$1" = -H ] && shift
if [ "$1" = /usr/bin/docker ]; then
    [ "$2 $3" = "--host unix:///var/run/docker.sock" ] || exit 7
    shift 3
    export SYSTEM_USER=yes
    exec "$HOME/bin/docker" "$@"
fi
exec "$@"''')
        self.tool('apt-cache', '''case "$2" in
 docker-compose-v2) v=${COMPOSE_V2:-"(none)"} ;;
 docker-compose-plugin) v=${PLUGIN:-"(none)"} ;;
 docker-compose) v=${COMPOSE:-"(none)"} ;;
 docker-cli) v=${CLI:-"(none)"} ;;
 *) v="(none)" ;;
esac
echo "  Candidate: $v"''')
        self.tool('apt-get', '''echo "$*" >> "$HOME/apt.calls"
[ "$1" = update ] && exit 0
[ "$1 $2 $3 $4" = "-y --no-remove --no-install-recommends install" ] || exit 9
[ -z "${FAIL_APT:-}" ] || exit 8
shift 4
for pkg in "$@"; do
 case "$pkg" in
    python3) ln -s "$PYTHON" "$HOME/bin/python3" ;;
    docker.io|docker-ce) ln -s "$HOME/engine" "$HOME/bin/docker"; touch "$HOME/daemon" ;;
    docker-compose*) touch "$HOME/compose" ;;
 esac
done''')
        self.tool('systemctl', '''if [ "$*" = "show docker -p ActiveState --value" ]; then echo inactive; exit 0; fi
[ "$*" = "enable --now docker" ] || [ "$*" = "start docker" ] || exit 8
[ -z "${FAIL_START:-}" ] || exit 9
touch "$HOME/running"''')
        self.tool('curl', 'echo fixture')
        self.tool('sha256sum', '''cat >/dev/null
[ "${1:-}" = -c ] && exit 0
echo "${CHECKSUM:-invalid}  -"''')
        self.tool('engine', '''case "$*" in
 'context inspect --format {{.Endpoints.docker.Host}}') echo "${TEST_CONTEXT:-unix:///var/run/docker.sock}" ;;
 'compose version --short')
    if [ -f "$HOME/compose" ] || { [ -f "$HOME/user-plugin" ] && [ -z "${SYSTEM_USER:-}" ]; }; then
        echo v2.31.0
    else exit 1; fi ;;
 'info --format {{.ServerVersion}}') [ -e "$HOME/running" ] && echo 28.0.0 ;;
 'ps -aq --filter '*|'volume ls -q --filter '*) exit 0 ;;
 'compose -f compose.yaml up -d bridge') [ -e "$HOME/running" ] && touch "$HOME/started" ;;
 'compose -f compose.yaml exec -T bridge node enrollment.mjs issue') printf 'https://sync.example.org/#cb-connect=%043d' 0 ;;
 *) exit 7 ;;
esac''', root=self.home)
        self.apt = self.home / 'apt.calls'
        self.target = self.home / 'ClipBridge'
        self.sources = self.home / 'apt/sources.list.d'
        self.sources.mkdir(parents=True)
        self.env = dict(PATH=str(self.bin), HOME=str(self.home), PYTHON=sys.executable)
        script = self.script
        for old, new in [('/etc/os-release', str(self.home / 'os-release')),
                         ('/etc/apt/', str(self.home / 'apt') + '/'),
                         ('/usr/bin/python3', str(self.bin / 'python3')),
                         ('/usr/sbin/dockerd', str(self.home / 'daemon')),
                         ('[ ! -S "${host#unix://}" ]', '[ ! -S "$HOME/docker.sock" ]')]:
            self.assertIn(old, script)
            script = script.replace(old, new)
        self.installer = self.home / 'install.sh'
        self.installer.write_text(script)

    def tool(self, name, body, root=None):
        path = (root or self.bin) / name
        path.write_text('#!/bin/sh\nset -eu\n' + body + '\n')
        path.chmod(0o700)

    def existing_engine(self, compose=False):
        (self.bin / 'docker').symlink_to(self.home / 'engine')
        (self.home / 'running').touch()
        if compose:
            (self.home / 'compose').touch()

    def launch(self, distro='debian:trixie', ok=True, command=None, **extra):
        osid, codename = distro.split(':')
        (self.home / 'os-release').write_text(f'ID={osid}\nVERSION_CODENAME={codename}\n')
        master, slave = os.openpty()
        try:
            os.write(master, b'sync.example.org\n')
            r = subprocess.run(command or ['/bin/sh', self.installer],
                               cwd=self.home, env={**self.env, **extra}, stdin=slave, stdout=slave,
                               stderr=subprocess.PIPE, timeout=10)
            output = os.read(master, 8192) if select.select([master], [], [], 0)[0] else b''
            self.assertNotIn(b'#cb-connect=', r.stderr)
            self.assertEqual(r.returncode == 0, ok, r.stderr.decode(errors='replace')[-400:])
            self.assertEqual(output.count(b'#cb-connect='), int(ok))
            self.assertEqual((self.home / 'started').is_file(), ok)
        finally:
            os.close(master)
            os.close(slave)

    def test_fresh_debian(self):
        self.launch(COMPOSE='2.26.1-4', CLI='26.1.5')
        self.assertIn('install python3 docker-compose docker.io docker-cli', self.apt.read_text())

    def test_fresh_ubuntu_has_python(self):
        (self.bin / 'python3').symlink_to(sys.executable)
        self.launch('ubuntu:noble', COMPOSE_V2='2.30.0-1')
        self.assertIn('install docker-compose-v2 docker.io', self.apt.read_text())

    def test_debian_12_fallback_requires_verified_key(self):
        self.launch('debian:bookworm', COMPOSE='1.29.2', ok=False)
        self.assertFalse(list(self.sources.iterdir()))
        self.assertFalse(self.target.exists())
        digest = next(x.split('=')[1] for x in self.script.splitlines() if x.strip().startswith('digest='))
        self.launch('debian:bookworm', COMPOSE='1.29.2', CHECKSUM=digest)
        self.assertIn('docker-compose-plugin docker-ce docker-ce-cli containerd.io', self.apt.read_text())
        self.assertIn('Suites: bookworm', (self.sources / 'clipbridge-docker.sources').read_text())

    def test_existing_engine_only_needs_plugin(self):
        (self.bin / 'python3').symlink_to(sys.executable)
        self.existing_engine()
        self.launch(PLUGIN='5.0.0')
        self.assertTrue(self.apt.read_text().endswith('install docker-compose-plugin\n'))

    def system_engine_with_private_plugin(self):
        self.existing_engine()
        (self.home / 'user-plugin').touch()
        (self.bin / 'python3').symlink_to(sys.executable)
        # Simulate system CLI and an inaccessible socket, even when tests run as root.
        script = self.installer.read_text()
        for check, replacement in [('[ "$(readlink -f "$(command -v docker)")" = /usr/bin/docker ]', 'true'),
                                   ('[ -S /var/run/docker.sock ] && [ ! -w /var/run/docker.sock ]',
                                    '[ -f "$HOME/running" ]')]:
            self.assertEqual(script.count(check), 1)
            script = script.replace(check, replacement)
        self.installer.write_text(script)

    def test_user_plugin_does_not_mask_missing_sudo_plugin(self):
        self.system_engine_with_private_plugin()
        self.launch(PLUGIN='5.0.0')
        self.assertTrue(self.apt.read_text().endswith('install docker-compose-plugin\n'))

    def test_stopped_system_engine_with_user_plugin(self):
        self.system_engine_with_private_plugin()
        (self.home / 'running').unlink()
        (self.home / 'daemon').touch(mode=0o700)
        self.launch(PLUGIN='5.0.0')
        self.assertTrue(self.apt.read_text().endswith('install docker-compose-plugin\n'))

    def test_only_python_missing(self):
        self.existing_engine(compose=True)
        self.launch()
        self.assertTrue(self.apt.read_text().endswith('install python3\n'))

    def test_preinstalled_skips_system_changes(self):
        self.existing_engine(compose=True)
        (self.bin / 'python3').symlink_to(sys.executable)
        self.launch('other:unknown')
        self.assertFalse(self.apt.exists())

    def test_start_stopped_daemon_without_reinstall(self):
        self.existing_engine(compose=True)
        (self.bin / 'python3').symlink_to(sys.executable)
        (self.home / 'running').unlink()
        (self.home / 'daemon').touch(mode=0o700)
        self.launch()
        self.assertFalse(self.apt.exists())

    def test_block_remote_and_existing_targets_before_apt(self):
        self.launch(ok=False, DOCKER_HOST='tcp://invalid.example.org')
        self.launch('other:unknown', ok=False)
        self.target.symlink_to(self.home / 'missing')
        self.launch(ok=False)
        self.target.unlink()
        self.existing_engine()
        self.launch(ok=False, TEST_CONTEXT='ssh://invalid.example.org')
        self.assertFalse(self.apt.exists())

    def test_install_and_service_failures_stop_before_deployment(self):
        self.launch(ok=False, COMPOSE='2.26.1', FAIL_APT='yes')
        self.launch(ok=False, COMPOSE='2.26.1', FAIL_START='yes')
        self.assertFalse(self.target.exists())

    def test_privileged_docker_path(self):
        self.existing_engine(compose=True)
        with patch.object(one_command, 'docker', side_effect=['unix:///var/run/docker.sock', 'v2.30.0']) as docker, \
             patch('shutil.which', return_value='/usr/bin/docker'), patch.object(Path, 'is_socket', return_value=True), \
             patch('os.access', return_value=False), patch.dict(os.environ, self.env, clear=True):
            privileged = one_command.prepare_docker()
            self.assertTrue(privileged)
            docker.assert_called_with('compose', 'version', '--short', privileged=True)
        shutil.copyfile(ROOT / 'register.sh', self.home / 'register.sh')
        self.launch(command=one_command.registration(privileged))
