"""Offline comparison of Shortcuty AEA1 workflow payloads against local action lists."""
import hashlib
import plistlib
import subprocess
import sys
from date_fields import date_fields
from text_workflow import check_text
from pathlib import Path

root=Path(__file__).resolve().parent.parent
work=root/'.pilot-ops'/'shortcuts'
targets=[('history','剪桥历史'),('swap','剪桥交换')]
if sys.argv[1:] == ['--silent-swap']:
    targets=[('silent','剪桥交换无感版')]
elif sys.argv[1:] == ['--lite']:
    targets=[('lite','剪桥临传精简版')]
elif sys.argv[1:] == ['--text']:
    targets=[('text','剪桥临传')]
elif sys.argv[1:] == ['--deadline']:
    targets=[('deadline','剪桥交换限时版')]
elif sys.argv[1:]:
    raise SystemExit('unknown verification option')
for key,title in targets:
    raw=(work/(key+'.plist')).read_bytes()
    signed=(work/(key+'.signed')).read_bytes()
    headers=(work/(key+'.headers')).read_text().lower()
    for label,content in [('input',raw),('signed',signed)]:
        assert 'x-shortcut-'+label+'-sha256: '+hashlib.sha256(content).hexdigest() in headers
    assert signed.startswith(b'AEA1') and signed.endswith(b'bvx$')
    compressed=signed[signed.index(b'bvx2'):]
    if sys.platform=='win32':
        import lzfse
        blob=lzfse.decompress(compressed)
    else:
        blob=subprocess.check_output(['lzfse','-decode'],input=compressed)
    assert blob.startswith(b'AA01') and blob.count(b'Shortcut.wflow')==1
    wf=plistlib.loads(blob[blob.index(b'bplist00'):])
    original=plistlib.loads(raw)
    for k in ['WFWorkflowName','WFWorkflowTriggers']:
        if k not in wf: original.pop(k,None)
    assert original==wf
    actions=wf['WFWorkflowActions']
    assert date_fields(actions)==(['started','started','deadline'] if key=='deadline' else
                                  [] if key in ('history','text','lite') else ['started','ended'])
    if key in ('text','lite'):
        check_text(actions, lite=key=='lite')
    if key in ('silent','deadline'):
        params=[a.get('WFWorkflowActionParameters',{}) for a in actions]
        ids=[p['UUID'] for p in params if 'UUID' in p]
        assert len(ids)==len(set(ids))
        groups={}
        for p in params:
            if 'GroupingIdentifier' in p:
                groups.setdefault(p['GroupingIdentifier'],[]).append(p['WFControlFlowMode'])
        assert len(groups)==(15 if key=='silent' else 14) and all(modes==[0,2] for modes in groups.values())
        names=[p.get('CustomOutputName') for p in params]
        if key=='silent':
            assert names.index('latest') < names.index('ended') < names.index('budget')
            check=names.index('seconds')+1
            assert params[check]['WFCondition']==101
            assert params[check]['WFInput']['Variable']['Value']['OutputName']=='seconds'
            assert actions[check+1]['WFWorkflowActionIdentifier']=='is.workflow.actions.exit'
        else:
            assert names.index('started') < names.index('incoming') < names.index('latest') < names.index('deadline') < names.index('ended')
            deadline=params[names.index('deadline')]
            assert deadline['WFDuration']['Value']['Unit']=='sec'
            assert deadline['WFDuration']['Value']['Magnitude']['OutputName']=='whole'
            assert params[names.index('whole')]['WFRoundMode']=='Always Round Down'
            assert params[-6]['WFCondition']==0 and 'WFDate' in params[-6]
            assert params[-6]['WFInput']['Variable']['Value']['OutputName']=='ended'
    assert wf['WFWorkflowImportQuestions'][0]['ParameterKey']=='WFFile'
    assert actions[0]['WFWorkflowActionIdentifier']=='is.workflow.actions.file'
    write,=[a for a in actions if a['WFWorkflowActionIdentifier']=='is.workflow.actions.setclipboard']
    assert write==actions[-5 if key=='deadline' else -4 if key=='lite' else -2]
    assert write['WFWorkflowActionParameters']['WFLocalOnly']
    (root/(title+'.shortcut')).write_bytes(signed)
    print(title,len(actions),'actions and import questions verified')
