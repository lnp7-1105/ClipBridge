"""Build the current iPhone template and optional v2 compatibility fixtures offline."""
from pathlib import Path
import json
import plistlib
import re
import subprocess
import sys
import uuid

from tempfile import TemporaryDirectory

src = Path(__file__).resolve().parent
work = src.parent / '.pilot-ops' / 'shortcuts'
options = {
    '--v11': ('v11', '剪桥临传1.0'),
    '--history': ('history', '剪桥历史1.0'),
    '--text': ('text', '剪桥临传'),
    '--lite': ('lite', '剪桥临传精简版'),
}
args = sys.argv[1:] or ['--v11']
if len(args) != 1 or args[0] not in options:
    raise SystemExit('expected --v11 (default), --history, --text or --lite')
key, name = options[args[0]]
compiler = work / ('cherri.exe' if sys.platform == 'win32' else 'cherri')
if not compiler.is_file():
    raise SystemExit('Cherri 3.0.0 is required at ' + str(compiler))
current = key in ('v11', 'history')
with TemporaryDirectory(dir=src) as tmp:
    directory = Path(tmp)
    source = key + '.cherri'
    (directory / source).write_bytes((src / source).read_bytes())
    if current:
        (directory / 'access.cherri').write_bytes((src / 'access.cherri').read_bytes())
    subprocess.run([compiler, source, '--no-toolkit', '--skip-sign', '--derive-uuids'],
                   cwd=directory, check=True)
    wf = plistlib.loads((directory / (key + '_unsigned.shortcut')).read_bytes())

if current:
    if key == 'v11':
        from v11_workflow import prepare
    else:
        from history_workflow import prepare
    wf = prepare(wf)
    destination = src / 'dist' / (name + '-unsigned.shortcut')
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_bytes(plistlib.dumps(wf, fmt=plistlib.FMT_BINARY))
    print(name, len(wf['WFWorkflowActions']), 'actions, universal access contract verified')
    raise SystemExit(0)

# These two fixtures remain for existing legacy-client interoperability tests.
from date_fields import date_fields
from text_workflow import BASE, check_text

base = BASE.removesuffix('v2/')
wf['WFWorkflowName'] = name
wf['WFWorkflowTypes'] = []
wf['WFWorkflowClientVersion'] = '5037.0.17'
wf['WFWorkflowIcon']['WFWorkflowIconStartColor'] = 463140863
actions = wf['WFWorkflowActions']
if key == 'lite':
    for action in actions:
        if action['WFWorkflowActionIdentifier'] == 'is.workflow.actions.nothing':
            assert not action.get('WFWorkflowActionParameters')
    actions[:] = [a for a in actions if a['WFWorkflowActionIdentifier'] != 'is.workflow.actions.nothing']
assert date_fields(actions, repair=True) == []
groups = []
for index, action in enumerate(actions):
    params = action.get('WFWorkflowActionParameters', {})
    if 'GroupingIdentifier' not in params:
        continue
    assert action['WFWorkflowActionIdentifier'] == 'is.workflow.actions.conditional'
    mode = params['WFControlFlowMode']
    assert mode in (0, 1, 2)
    if mode == 0:
        groups.append(str(uuid.uuid5(uuid.NAMESPACE_URL, f'{base}{key}/group/{index}')))
    params['GroupingIdentifier'] = groups[-1]
    if mode == 2:
        groups.pop()
        params['UUID'] = str(uuid.uuid5(uuid.NAMESPACE_URL, f'{base}{key}/end/{index}'))
assert not groups
assert actions[0]['WFWorkflowActionIdentifier'] == 'is.workflow.actions.file.select'
actions[0]['WFWorkflowActionIdentifier'] = 'is.workflow.actions.file'
wf['WFWorkflowImportQuestions'] = [dict(
    ActionIndex=0, Category='Parameter', ParameterKey='WFFile',
    Text='请选择「我的 iPhone」中最新下载的 iphone.access 文件。不要输入授权正文。',
)]
urls, outputs, guards = [], set(), {}
for action in actions:
    act = action['WFWorkflowActionIdentifier'].removeprefix('is.workflow.actions.')
    params = action.get('WFWorkflowActionParameters', {})
    if act == 'text.match':
        regex = params['WFMatchTextPattern'].replace('\\\\', '\\')
        params['WFMatchTextPattern'] = regex
        guards[params['CustomOutputName']] = regex
    if act == 'downloadurl':
        urls.append(params['WFURL'])
        assert params['WFHTTPMethod'] == 'POST'
        headers = {v['WFKey']['Value']['string']: v['WFValue']['Value']
                   for v in params['WFHTTPHeaders']['Value']['WFDictionaryFieldValueItems']}
        assert headers['Content-Type']['string'] == 'application/json'
        auth = headers['Authorization']
        assert auth['string'] == 'Bearer \ufffc'
        assert auth['attachmentsByRange']['{7, 1}']['OutputName'] == 'secret'
        if params['WFURL'] == base + 'v2/ready':
            if key == 'lite':
                assert params['WFHTTPBodyType'] == 'JSON'
            else:
                assert params['WFHTTPBodyType'] == 'File'
                assert params['WFRequestVariable']['Value']['OutputName'] == 'emptyObject'
    if act == 'setclipboard':
        assert params['WFLocalOnly'] and params['WFInput']['Value']['OutputName'] == 'received'
    if act == 'showresult':
        assert isinstance(params['Text'], str)
    if params.get('CustomOutputName') == 'emptyObject':
        assert params['WFTextActionText'] == '{}'
    for ref in re.findall(r'"OutputUUID": "([^"]+)"', json.dumps(params)):
        assert ref in outputs, ref
    if 'UUID' in params:
        assert params['UUID'] not in outputs
        outputs.add(params['UUID'])
assert urls == [base + 'v2/ready', base + 'v2/swap']
assert guards['checked'] == r'\A[a-f0-9]{64}\z'
check_text(actions, lite=key == 'lite')
raw = json.dumps(wf, ensure_ascii=False)
assert not re.search('[0-9a-f]{64}', raw)
assert raw.count('https://') == 2 and raw.count('is.workflow.actions.setclipboard') == 1
(work / (key + '.plist')).write_bytes(plistlib.dumps(wf, fmt=plistlib.FMT_BINARY))
print(name, len(actions), 'actions, compatibility contract verified')
