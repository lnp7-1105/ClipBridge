"""Build and verify on the maintainer's computer. Upload only on explicit request."""
import argparse
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile

from selfhost import PHONE, ROOT
from shortcuts.shortcuty import NAMES, verify_payload

VERSION = '1.0.0'
ASSET = f'ClipBridge-iPhone-{VERSION}-signed.zip'
OUTPUT = ROOT / 'dist' / ASSET


def build(work):
    compiler = 'cherri.exe' if sys.platform == 'win32' else 'cherri'
    tool = Path('.pilot-ops/shortcuts') / compiler
    (work / tool).parent.mkdir(parents=True)
    shutil.copy2(ROOT / tool, work / tool)
    (work / 'shortcuts').mkdir()
    for name in PHONE:
        shutil.copyfile(ROOT / 'shortcuts' / name, work / 'shortcuts' / name)
    for args in (['build.py', '--v11'], ['build.py', '--history'], ['test_access.py'],
                 ['test_v11_workflow.py'], ['test_history_workflow.py'], ['test_shortcuty.py']):
        subprocess.run([sys.executable, 'shortcuts/' + args[0], *args[1:]], cwd=work, check=True)


def package(work, read):
    # Rebuild a fixed archive. Never include the rest of a signing or build directory.
    license_file = ROOT / 'LICENSE'
    if license_file.resolve() != license_file or not license_file.is_file():
        raise ValueError('LICENSE 必须是普通文件')
    result = BytesIO()
    with zipfile.ZipFile(result, 'w') as archive:
        for name in NAMES:
            original = (work / 'shortcuts/dist' / (name + '-unsigned.shortcut')).read_bytes()
            filename = name + '.shortcut'
            signed = read(filename)
            if not 0 < len(signed) <= 1048576:
                raise ValueError('签名文件大小异常')
            verify_payload(original, signed)
            archive.writestr(zipfile.ZipInfo(filename), signed)
        archive.writestr(zipfile.ZipInfo('LICENSE'), license_file.read_bytes())
    return result.getvalue()


def check_target(repo, tag):
    if not re.fullmatch(r'[a-zA-Z0-9][a-zA-Z0-9-]*/[a-zA-Z0-9_][a-zA-Z0-9_.-]*', repo):
        raise ValueError('请提供 GitHub 仓库 OWNER/REPO')
    if tag != 'v' + VERSION and not (VERSION.endswith('.0') and tag == 'v' + VERSION[:-2]):
        raise ValueError('指定标签与发布包版本不一致')
    raw = subprocess.check_output(['gh', 'release', 'view', tag, '--repo', repo,
                                   '--json', 'tagName,assets'])
    release = json.loads(raw)
    if release['tagName'] != tag:
        raise ValueError('GitHub Release 标签不一致')
    if any(asset['name'] == ASSET for asset in release['assets']):
        raise ValueError('该 Release 已有同名附件，不会覆盖')


def upload(work, repo, tag):
    check_target(repo, tag)
    # Only upload the exact bytes we checked, from an isolated directory.
    with OUTPUT.open('rb') as source:
        data = source.read(3 * 1024 * 1024 + 1)
    if len(data) > 3 * 1024 * 1024:
        raise ValueError('发布包大小异常')
    with zipfile.ZipFile(BytesIO(data)) as archive:
        if any(f.file_size > 1048576 for f in archive.infolist()):
            raise ValueError('发布包条目大小异常')
        if package(work, archive.read) != data:
            raise ValueError('发布包与本机打包结果不一致')
    (work / ASSET).write_bytes(data)
    subprocess.run(['gh', 'release', 'upload', tag, ASSET, '--repo', repo], cwd=work, check=True)
    print(f'已上传至 {repo} {tag}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    commands.add_parser('sign', help='从本机向 Shortcuty 提交两份未绑定模板并打包')
    pack = commands.add_parser('pack', help='离线校验已有的两份签名文件并打包')
    pack.add_argument('directory', type=Path)
    publish = commands.add_parser('upload', help='追加到指定 GitHub Release，不覆盖已有附件')
    publish.add_argument('--repo', required=True)
    publish.add_argument('--tag', required=True)
    args = parser.parse_args()
    if not __debug__:
        parser.error('请启用 Python 断言')
    if not shutil.which('lzfse'):
        parser.error('请将 lzfse 命令加入 PATH')
    if args.command != 'upload' and OUTPUT.exists():
        parser.error(f'请先另存已有文件 {OUTPUT}')
    try:
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp)
            build(work)
            if args.command == 'upload':
                upload(work, args.repo, args.tag)
                return
            if args.command == 'sign':
                subprocess.run([sys.executable, 'shortcuts/shortcuty.py'], cwd=work, check=True)
                directory = work / 'dist/shortcuty'
            else:
                directory = args.directory
            data = package(work, lambda name: (directory / name).read_bytes())
            OUTPUT.parent.mkdir(exist_ok=True)
            with OUTPUT.open('xb') as target:
                target.write(data)
            print(f'{sha256(data).hexdigest()}  {ASSET}')
            print(OUTPUT)
    except (OSError, ValueError, KeyError, zipfile.BadZipFile, subprocess.CalledProcessError) as error:
        parser.error(str(error))


if __name__ == '__main__':
    main()
