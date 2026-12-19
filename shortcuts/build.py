"""Build offline with Cherri 3.0.0. Never read an actual authorization file."""
from pathlib import Path
import plistlib
import subprocess
import re
import json
import sys
import uuid
from date_fields import date_fields
from text_workflow import check_text
from v11_workflow import prepare as prepare_v11

src = Path(__file__).resolve().parent
work = src.parent / '.pilot-ops' / 'shortcuts'
base = 'https://cb.381617.xyz:8443/pilot/'
specs = [
    ('history','剪桥历史','auth history before recall receive selected recheck write',['history','recall']),
    ('swap','剪桥交换','auth before swap receive expiry recheck write',['swap'])
]
if sys.argv[1:] == ['--silent-swap']:
    specs = [('silent','剪桥交换无感版','auth before swap receive recheck silent write',['swap'])]
elif sys.argv[1:] == ['--lite']:
    specs = [('lite','剪桥临传精简版','lite',['v2/ready','v2/swap'])]
elif sys.argv[1:] == ['--text']:
    specs = [('text','剪桥临传','text',['v2/ready','v2/swap'])]
elif sys.argv[1:] == ['--v11']:
    specs = [('v11','剪桥临传 1.1','v11',['v2/ready','v2/swap','v2/pull','v2/ack'])]
elif sys.argv[1:] == ['--deadline']:
    specs = [('deadline','剪桥交换限时版','auth before swap receive recheck deadline',['swap'])]
elif sys.argv[1:]:
    raise SystemExit('unknown build option')
for key, name, parts, paths in specs:
    source = '\n'.join((src / (part + '.cherri')).read_text(encoding='utf-8') for part in parts.split())
    (work / (key + '.cherri')).write_text(source, encoding='utf-8', newline='\n')
    compiler = work / ('cherri.exe' if sys.platform=='win32' else 'cherri')
    subprocess.run([compiler, key+'.cherri', '--no-toolkit', '--skip-sign', '--derive-uuids'], cwd=work,check=True)
    wf = plistlib.loads((work / (key + '_unsigned.shortcut')).read_bytes())
    if key == 'v11':
        wf = prepare_v11(wf)
        destination = src / 'dist' / '剪桥临传1.1-unsigned.shortcut'
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_bytes(plistlib.dumps(wf, fmt=plistlib.FMT_BINARY))
        print(name, len(wf['WFWorkflowActions']), 'actions, v2 ready/swap/pull/ack contract verified')
        continue
    wf['WFWorkflowName'] = name
    wf['WFWorkflowTypes'] = []
    wf['WFWorkflowClientVersion'] = '5037.0.17'
    wf['WFWorkflowIcon']['WFWorkflowIconStartColor'] = 1440408063 if key=='history' else 463140863
    actions = wf['WFWorkflowActions']
    if key == 'lite':
        # The template uses explicit references, never the implicit output of If.
        for a in actions:
            if a['WFWorkflowActionIdentifier'] == 'is.workflow.actions.nothing':
                assert not a.get('WFWorkflowActionParameters')
        actions[:] = [a for a in actions if a['WFWorkflowActionIdentifier'] != 'is.workflow.actions.nothing']
    dates = date_fields(actions, repair=True)
    assert dates == (['started','started','deadline'] if key=='deadline' else
                     [] if key in ('history','text','lite') else ['started','ended'])
    # Cherri's derived UUIDs collide for unnamed conditional blocks.
    # No template consumes a conditional's output. Reject future references.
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
    assert actions[0]['WFWorkflowActionIdentifier']=='is.workflow.actions.file.select'
    actions[0]['WFWorkflowActionIdentifier']='is.workflow.actions.file'
    wf['WFWorkflowImportQuestions'] = [dict(ActionIndex=0, Category='Parameter', ParameterKey='WFFile',
        Text='请选择「我的 iPhone」中最新下载的 iphone.access 文件。不要输入授权正文。')]
    urls, outputs, guards = [], set(), {}
    for a in actions:
        act=a['WFWorkflowActionIdentifier'].removeprefix('is.workflow.actions.')
        p=a.get('WFWorkflowActionParameters',{})
        if act=='text.match':
            regex=p['WFMatchTextPattern'].replace('\\\\','\\')
            p['WFMatchTextPattern']=regex
            guards[p['CustomOutputName']]=regex
        if act=='downloadurl':
            urls.append(p['WFURL'])
            assert p['WFHTTPMethod']=='POST'
            headers={v['WFKey']['Value']['string']:v['WFValue']['Value'] for v in p['WFHTTPHeaders']['Value']['WFDictionaryFieldValueItems']}
            assert headers['Content-Type']['string']=='application/json'
            auth=headers['Authorization']
            assert auth['string']=='Bearer \ufffc' and auth['attachmentsByRange']['{7, 1}']['OutputName']=='secret'
            if key=='lite' and p['WFURL']==base+'v2/ready':
                assert p['WFHTTPBodyType']=='JSON'
            elif p['WFURL'] in (base+'history',base+'v2/ready'):
                assert p['WFHTTPBodyType']=='File' and p['WFRequestVariable']['Value']['OutputName']=='emptyObject'
            elif key not in ('text','lite'):
                item,=p['WFJSONValues']['Value']['WFDictionaryFieldValueItems']
                value=item['WFValue']['Value']['attachmentsByRange']['{0, 1}']
                if key=='history':
                    assert item['WFKey']['Value']['string']=='version' and value['OutputName']=='version'
                    item['WFItemType']=3
                else:
                    assert item['WFKey']['Value']['string']=='sample' and value['VariableName']=='outbound'
        if act=='setclipboard':
            assert p['WFLocalOnly'] and p['WFInput']['Value']['OutputName']==('received' if key in ('text','lite') else 'sample')
        if act=='showresult': assert isinstance(p['Text'],str)
        if p.get('CustomOutputName')=='emptyObject': assert p['WFTextActionText']=='{}'
        for ref in re.findall(r'"OutputUUID": "([^"]+)"',json.dumps(p)):
            assert ref in outputs, ref
        if 'UUID' in p:
            assert p['UUID'] not in outputs
            outputs.add(p['UUID'])
    assert urls==[base+path for path in paths]
    assert guards['checked']==r'\A[a-f0-9]{64}\z'
    if key in ('text','lite'):
        check_text(actions, lite=key=='lite')
    else:
        assert guards['valid']==guards['allowed']==r'\ACB-[ABC]\z'
    raw=json.dumps(wf,ensure_ascii=False)
    assert not re.search('[0-9a-f]{64}',raw)
    assert raw.count('https://')==len(paths) and raw.count('is.workflow.actions.setclipboard')==1
    (work / (key+'.plist')).write_bytes(plistlib.dumps(wf,fmt=plistlib.FMT_BINARY))
    print(name,len(actions),'actions, verified variable references, local-only write, headers, guarded endpoints')
