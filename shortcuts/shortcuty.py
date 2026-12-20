"""Sign the two tested, unbound workflows with Shortcuty and compare their contents."""
from email.parser import BytesParser
from hashlib import sha256
from pathlib import Path
import plistlib
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
NAMES = ('剪桥临传1.0', '剪桥历史1.0')
URL = 'https://sign.shortcuty.app/api/v1/sign'


def upload(data):
    # Send exactly the bytes we checked. No user curl configuration or redirects.
    with tempfile.TemporaryDirectory() as tmp:
        output = Path(tmp) / 'response'
        run = subprocess.run([
            'curl', '-q', '--proto', '=https', '--max-time', '90', '--silent', '--show-error',
            '--max-filesize', '1048576', '--dump-header', '-', '--output', str(output),
            '--form', 'file=@-;filename=workflow.shortcut;type=application/octet-stream', URL,
        ], input=data, stdout=subprocess.PIPE, check=True)
        # A proxy or HTTP 100 Continue may precede the final response.
        last = run.stdout.replace(b'\r\n', b'\n').strip().split(b'\n\n')[-1]
        status, _, fields = last.partition(b'\n')
        if status.split()[1:2] != [b'200']:
            raise ValueError('Shortcuty 未返回 HTTP 200，请检查服务状态或稍后再试')
        return BytesParser().parsebytes(fields), output.read_bytes()


def verify(original, headers, signed):
    if (headers.get_content_type() != 'application/octet-stream'
            or headers.get('X-Shortcut-Signed-Format') != 'AEA1'
            or headers.get('X-Shortcut-Signing-Mode') != 'anyone'
            or headers.get('X-Shortcut-Input-SHA256') != sha256(original).hexdigest()
            or headers.get('X-Shortcut-Signed-SHA256') != sha256(signed).hexdigest()):
        raise ValueError('Shortcuty 签名模式或文件摘要不一致')
    # Compare the workflow payload. Apple signature validation still requires iOS.
    if not signed.startswith(b'AEA1') or not signed.endswith(b'bvx$') or signed.count(b'bvx2') != 1:
        raise ValueError('不支持的签名容器')
    blob = subprocess.run(['lzfse', '-decode'], input=signed[signed.index(b'bvx2'):],
                          stdout=subprocess.PIPE, timeout=10, check=True).stdout
    if not blob.startswith(b'AA01') or blob.count(b'Shortcut.wflow') != 1 or blob.count(b'bplist00') != 1:
        raise ValueError('工作流归档格式异常')
    workflow = plistlib.loads(blob[blob.index(b'bplist00'):])
    expected = plistlib.loads(original)
    # The signer can omit the display name and an empty trigger list.
    if 'WFWorkflowName' not in workflow:
        expected.pop('WFWorkflowName', None)
    if 'WFWorkflowTriggers' not in workflow and expected.get('WFWorkflowTriggers') == []:
        del expected['WFWorkflowTriggers']
    if plistlib.dumps(workflow) != plistlib.dumps(expected):
        raise ValueError('签名后的工作流与模板不一致')


def main():
    if not __debug__:
        raise SystemExit('模板检查需要启用 Python 断言')
    from v11_workflow import check_v11
    from history_workflow import check_history

    target = ROOT / 'dist/shortcuty'
    if target.exists():
        raise SystemExit('请先保留已有签名产物并使用全新构建目录')
    templates = {}
    for name, check in zip(NAMES, (check_v11, check_history)):
        data = (ROOT / 'shortcuts/dist' / (name + '-unsigned.shortcut')).read_bytes()
        workflow = plistlib.loads(data)
        check(workflow['WFWorkflowActions'])
        question, = workflow['WFWorkflowImportQuestions']
        if question['ActionIndex'] != 0 or question['ParameterKey'] != 'WFFile':
            raise ValueError('导入问题不符合预期')
        templates[name] = data
    outputs = {}
    for name, original in templates.items():
        headers, signed = upload(original)
        verify(original, headers, signed)
        outputs[name] = signed
    target.mkdir(parents=True)
    for name, signed in outputs.items():
        (target / (name + '.shortcut')).write_bytes(signed)
        print(name, '工作流比对通过')


if __name__ == '__main__':
    main()
