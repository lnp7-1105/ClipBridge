"""Export only universal v1.0 sources or the ready-to-run Compose directory."""
import argparse
from pathlib import Path
import zipfile

ROOT = Path(__file__).resolve().parent
SERVER = """pilot.mjs cloud.mjs text-session.mjs resident.mjs pairing.mjs pair.html
cloud-keys.mjs cloud-client.mjs relay.mjs history.mjs compose.yaml Caddyfile LICENSE""".split()
RUST = """README.md Cargo.toml Cargo.lock build.rs build-windows.sh package.sh assets/clipbridge.ico
assets/clipbridge.rc assets/clipbridge.svg assets/build_icon.py src/lib.rs src/main.rs
src/desktop.rs src/native.rs src/ui.rs src/worker.rs src/setup.rs src/endpoint.rs""".split()
PHONE = """README.md v11.md build.py access.cherri phone_workflow.py v11.cherri v11_workflow.py
test_access.py test_v11_workflow.py history.cherri history_workflow.py
test_history_workflow.py sign.sh shortcuty.py test_shortcuty.py hubsign.mjs hubsign.test.mjs""".split()
SOURCE = (SERVER + ['rust-client/' + f for f in RUST] + ['shortcuts/' + f for f in PHONE]
          + ['selfhost.py', 'test_selfhost.py', 'selfhost.test.mjs', 'SELFHOST.md', '.gitignore',
             'README.md', 'THIRD-PARTY-NOTICES.txt', 'docs/自建部署.md', 'docs/快捷指令与历史.md',
             '.github/workflows/shortcuty.yml', '.github/workflows/hubsign.yml'])


def collect(server=False):
    files = {}
    for name in (SERVER + ['SELFHOST.md'] if server else SOURCE):
        path = ROOT / name
        if name.startswith('.github/workflows/') and not path.exists():
            # The public checkout ships inactive examples. Source ZIPs include the workflow files.
            path = ROOT / 'docs/workflows' / (path.name + '.example')
        if path.resolve() != path or not path.is_file():
            raise ValueError('需要普通源码文件 ' + name)
        files[name] = path.read_bytes()
    if server:
        files['README.md'] = files.pop('SELFHOST.md')
    return files


def main():
    parser = argparse.ArgumentParser()
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument('--source', action='store_true', help='通用客户端和服务端源码')
    group.add_argument('--server', action='store_true', help='可直接部署的 Compose 目录')
    parser.add_argument('--out', required=True, type=Path, help='新的 ZIP 文件')
    args = parser.parse_args()
    try:
        files = collect(args.server)
        args.out.parent.mkdir(parents=True, exist_ok=True)
        with zipfile.ZipFile(args.out, 'x', zipfile.ZIP_DEFLATED) as archive:
            for name, content in files.items():
                archive.writestr('ClipBridge/' + name, content)
    except (ValueError, OSError) as error:
        parser.error(str(error))


if __name__ == '__main__':
    main()
