"""Build from the reviewed deadline plist, or compare the signed workflow offline."""
import hashlib
import plistlib
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parents[1]
work = root / '.pilot-ops' / 'shortcuts'
title = '剪桥交换诊断版'
prefix = 'is.workflow.actions.'
source = (work / 'deadline.plist').read_bytes()
assert hashlib.sha256(source).hexdigest() == '8f71bbd256b38248521dd8bec580b1515f169d61dbc44cff00f21038129fbba6'
wf = plistlib.loads(source)
actions = wf['WFWorkflowActions']
wf['WFWorkflowName'] = title
exits = [5, 12, 20, 44, 50, 56, 63, 70, 75, 80, 89, 98]
assert [i for i,a in enumerate(actions) if a['WFWorkflowActionIdentifier']==prefix+'exit'] == exits
assert [i for i,a in enumerate(actions) if a['WFWorkflowActionIdentifier']==prefix+'showresult'] == [4,19,43]
assert actions[94]['WFWorkflowActionIdentifier']==prefix+'setclipboard'
assert actions[94]['WFWorkflowActionParameters']['WFLocalOnly']
assert 'WFFile' not in actions[0]['WFWorkflowActionParameters']

def output(code):
    return dict(WFWorkflowActionIdentifier=prefix+'output',
                WFWorkflowActionParameters=dict(WFOutput=f'D{code:02d}'))

updated = []
for i, action in enumerate(actions):
    if i in (4,19,43):
        continue
    updated.append(output(exits.index(i)+1) if i in exits else action)
    if i == 94:
        updated.append(output(13))
wf['WFWorkflowActions'] = updated
assert [a for a in updated if a['WFWorkflowActionIdentifier']!=prefix+'output'] == [
    a for a in actions if a['WFWorkflowActionIdentifier'] not in (prefix+'exit',prefix+'showresult')]
assert [a['WFWorkflowActionParameters']['WFOutput'] for a in updated
        if a['WFWorkflowActionIdentifier']==prefix+'output'] == [
            f'D{i:02d}' for i in [*range(1,12),13,12]]
raw = plistlib.dumps(wf,fmt=plistlib.FMT_BINARY)
path = work / 'diagnostic.plist'
if sys.argv[1:] == ['build']:
    path.write_bytes(raw)
    print('Fixed outputs verified, unchanged non-display actions,',len(updated),'actions')
elif sys.argv[1:] == ['verify']:
    assert path.read_bytes()==raw
    signed = (work / 'diagnostic.signed').read_bytes()
    headers = (work / 'diagnostic.headers').read_text().lower()
    for label,data in [('input',raw),('signed',signed)]:
        assert 'x-shortcut-'+label+'-sha256: '+hashlib.sha256(data).hexdigest() in headers
    assert signed.startswith(b'AEA1') and signed.endswith(b'bvx$')
    blob = subprocess.check_output(['lzfse','-decode'],input=signed[signed.index(b'bvx2'):])
    assert blob.startswith(b'AA01') and blob.count(b'Shortcut.wflow')==1
    actual = plistlib.loads(blob[blob.index(b'bplist00'):])
    for key in ('WFWorkflowName','WFWorkflowTriggers'):
        if key not in actual:
            wf.pop(key,None)
    assert actual==wf
    dest = root / (title+'.shortcut')
    dest.write_bytes(signed)
    print(len(signed),hashlib.sha256(dest.read_bytes()).hexdigest())
else:
    raise SystemExit('expected build or verify')
