"""Bootstrap a fresh installation from the public server files bundled by selfhost.py."""
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path


def domain_prompt():
    print('剪桥 · 首次部署    请先将域名解析到本机，确保 80 和 443 端口可用。')
    while True:
        try:
            name = input('服务器域名（例如 sync.example.org）  ').strip()
        except (EOFError, KeyboardInterrupt):
            sys.exit('已取消部署。')
        if not name:
            sys.exit('已取消部署。')
        if name.isascii():
            name = re.sub(r'^https://', '', name.lower())
            if name.endswith('/'):
                name = name[:-1]
            if len(name) <= 253 and re.fullmatch(
                    r'(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}', name):
                return name
        print('请输入有效域名，不要包含端口、路径或参数。直接回车取消。')


def docker(*args, privileged=False):
    command = (['sudo', '-H', '/usr/bin/docker', '--host', 'unix:///var/run/docker.sock']
               if privileged else ['docker'])
    try:
        return subprocess.check_output([*command, *args], stderr=subprocess.DEVNULL,
                                       timeout=120 if privileged else 20, text=True).strip()
    except (OSError, subprocess.SubprocessError):
        sys.exit('无法使用 Docker。请检查 Docker 服务、当前账户权限和 Compose 插件。')


def prepare_docker():
    if not sys.platform.startswith('linux') or not shutil.which('docker'):
        sys.exit('请在装有 Docker 和 Docker Compose 的 Linux 服务器上运行。')
    # Compose reads the environment before the deployment directory's config.
    for key in list(os.environ):
        if key.startswith('COMPOSE_') or key == 'CLIPBRIDGE_DOMAIN':
            del os.environ[key]
    # Bind mounts refer to paths on the daemon's host.
    host = os.environ.get('DOCKER_HOST')
    if not host or os.environ.get('DOCKER_CONTEXT'):
        host = docker('context', 'inspect', '--format', '{{.Endpoints.docker.Host}}')
    if not host.startswith('unix:///'):
        sys.exit('请使用本机 Docker 的 Unix 套接字，不能通过远程 Docker 安装。')
    # A newly installed system daemon normally has a root-owned socket. Keep
    # files in the invoking user's home and never grant permanent group access.
    socket = Path('/var/run/docker.sock')
    privileged = (host in ('unix:///var/run/docker.sock', 'unix:///run/docker.sock')
                  and socket.is_socket() and not os.access(socket, os.W_OK)
                  and Path(shutil.which('docker')).resolve() == Path('/usr/bin/docker'))
    if privileged:
        print('当前账户无权访问本机 Docker，将通过 sudo 运行 Docker 命令。', flush=True)
    version = re.match(r'v?(\d+)\.(\d+)', docker('compose', 'version', '--short', privileged=privileged))
    if not version or tuple(map(int, version.groups())) < (2, 17):
        sys.exit('请安装 Docker Compose v2.17 或更新版本。')
    return privileged


def registration(privileged):
    return ['sh', 'register.sh'] + (['--sudo-docker'] if privileged else [])


def resume():
    os.chdir(Path(__file__).resolve().parent)
    privileged = prepare_docker()
    os.execvp('sh', [*registration(privileged), *sys.argv[1:]])


def install(files):
    if not sys.stdin.isatty():
        sys.exit('请在交互终端直接粘贴命令，以便输入域名。')
    target = Path.home() / 'ClipBridge'
    if os.path.lexists(target):
        sys.exit('~/ClipBridge 已存在，未覆盖。请检查原部署目录。')
    os.chdir(target.parent)
    privileged = prepare_docker()
    domain = domain_prompt()
    # compose.yaml fixes the project name independently of the install directory.
    label = 'label=com.docker.compose.project=clipbridge'
    if (docker('ps', '-aq', '--filter', label, privileged=privileged)
            or docker('volume', 'ls', '-q', '--filter', label, privileged=privileged)
            or docker('volume', 'ls', '-q', '--filter', 'name=^clipbridge_(pairing|certificates|gateway_config)$',
                      privileged=privileged)):
        sys.exit('检测到已有剪桥容器或数据卷，已停止。请检查原部署目录。')
    os.umask(0o077)
    try:
        target.mkdir(mode=0o700)
        os.chdir(target)
        for name, content in files.items():
            if not re.fullmatch(r'[a-zA-Z0-9_-][a-zA-Z0-9_.-]*', name):
                sys.exit('安装包文件名无效。')
            with open(name, 'x', encoding='utf-8') as f:
                f.write(content)
                # The non-root Node container must be able to read the bind mounts.
                os.fchmod(f.fileno(), 0o644)
        with open('.env', 'x', encoding='ascii') as f:
            f.write('CLIPBRIDGE_DOMAIN=' + domain + '\n')
    except OSError:
        sys.exit('写入失败，请检查 ~/ClipBridge 目录和磁盘空间。未启动服务。')
    print('已配置 ~/ClipBridge，正在启动剪桥。首次拉取镜像可能需要几分钟。', flush=True)
    result = subprocess.run(registration(privileged))
    if result.returncode:
        sys.exit('部署尚未完成。请检查 Docker 和端口占用后运行 python3 -I ~/ClipBridge/deploy.py 重试。')
