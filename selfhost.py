"""Export the public sources, Compose directory or single-command installer."""
import argparse
import base64
import hashlib
import lzma
from pathlib import Path
import zipfile

ROOT = Path(__file__).resolve().parent
SERVER = """pilot.mjs enrollment.mjs cloud.mjs text-session.mjs resident.mjs pairing.mjs pair.html
cloud-keys.mjs cloud-client.mjs relay.mjs history.mjs compose.yaml Caddyfile register.sh LICENSE""".split()
RUST = """README.md Cargo.toml Cargo.lock build.rs build-windows.sh package.sh assets/clipbridge.ico
assets/ClipBridgeSans-Regular.otf assets/ClipBridgeSans-Bold.otf assets/build_fonts.py
assets/clipbridge.rc assets/clipbridge.svg assets/build_icon.py src/lib.rs src/main.rs
src/desktop.rs src/native.rs src/ui.rs src/worker.rs src/setup.rs src/prompt.rs src/endpoint.rs""".split()
PHONE = """README.md v11.md build.py access.cherri phone_workflow.py v11.cherri v11_workflow.py
test_access.py test_v11_workflow.py history.cherri history_workflow.py
test_history_workflow.py sign.sh shortcuty.py test_shortcuty.py hubsign.mjs hubsign.test.mjs""".split()
SOURCE = (SERVER + ['rust-client/' + f for f in RUST] + ['shortcuts/' + f for f in PHONE]
          + ['selfhost.py', 'one_command.py', 'install-deps.sh', 'test_selfhost.py', 'test_one_command.py',
             'test_install_deps.py',
             'iphone_release.py', 'test_iphone_release.py',
             'selfhost.test.mjs', 'SELFHOST.md', '.gitignore',
             'README.md', 'CHANGELOG.md', 'THIRD-PARTY-NOTICES.txt', 'docs/自建部署.md', 'docs/快捷指令与历史.md',
             '.github/workflows/shortcuty.yml', '.github/workflows/hubsign.yml'])


def public_file(name):
    path = ROOT / name
    if path.resolve() != path or not path.is_file():
        raise ValueError('需要普通源码文件 ' + name)
    return path.read_bytes()


def collect(server=False):
    files = {name: public_file(name) for name in (SERVER + ['SELFHOST.md'] if server else SOURCE)}
    if server:
        files['README.md'] = files.pop('SELFHOST.md')
    return files


def install_command(interpreter='python3'):
    # Ship only runtime files and their license. Do not collect local deployment state.
    files = collect(server=True)
    del files['README.md']
    public = {name: data.decode('utf-8') for name, data in files.items()}
    bootstrap = public_file('one_command.py').decode('utf-8')
    public['deploy.py'] = bootstrap + '\nresume()\n'
    payload = lzma.compress((bootstrap + '\ninstall(' + repr(public) + ')\n').encode())
    digest = hashlib.sha256(payload).hexdigest()
    # Keep stdin attached to the terminal for both the prompt and registration.
    command = (
        interpreter + " -I -c 'import base64,hashlib,lzma,sys;"
        "p=base64.b64decode(sys.argv[1],validate=True);"
        f'hashlib.sha256(p).hexdigest()=="{digest}" or sys.exit("Incomplete installer");'
        "exec(lzma.decompress(p))' " + base64.b64encode(payload).decode('ascii')
    )
    if len(command) >= 128 * 1024:
        raise ValueError('安装命令过长，请改用服务端 ZIP')
    return command


def install_script():
    # Parse the whole group before running anything. For "curl ... | sh", stdin
    # is the download, so return it to the operator's terminal for the prompt.
    return (
        '#!/bin/sh\n'
        '# ClipBridge installer for Linux. Check dependencies before deploying.\n'
        '(\n'
        '    set -eu\n'
        '    if [ ! -t 0 ]; then exec </dev/tty; fi\n'
        + public_file('install-deps.sh').decode('utf-8') + '\n'
        'exec ' + install_command('"$python"') + '\n'
        ')\n'
    )


def main():
    parser = argparse.ArgumentParser()
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument('--source', action='store_true', help='通用客户端和服务端源码')
    group.add_argument('--server', action='store_true', help='可直接部署的 Compose 目录')
    group.add_argument('--command', action='store_true', help='可复制到 Linux 终端的一行部署命令')
    group.add_argument('--installer', action='store_true', help='可通过 curl 下载的独立安装脚本')
    parser.add_argument('--out', required=True, type=Path, help='新的 ZIP、命令文本或安装脚本文件')
    args = parser.parse_args()
    try:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        if args.command or args.installer:
            command = install_script() if args.installer else install_command()
            with args.out.open('x', encoding='utf-8', newline='\n') as out:
                out.write(command)
            return
        files = collect(args.server)
        with zipfile.ZipFile(args.out, 'x', zipfile.ZIP_DEFLATED) as archive:
            for name, content in files.items():
                archive.writestr('ClipBridge/' + name, content)
    except (ValueError, OSError) as error:
        parser.error(str(error))


if __name__ == '__main__':
    main()
