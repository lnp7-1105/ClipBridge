"""Check the compiled, unconfigured iOS text template before and after signing."""

BASE = 'https://cb.381617.xyz:8443/pilot/v2/'
SHORT = r'\A[^\x00]{1,1000}\z'
TYPES = r'(?i)\A(?:text|plain text|rich text|url|文本|纯文本|富文本|文字|純文字|格式化文字|多格式文本|链接|連結)\z'


def check_text(actions, *, lite=False):
    names, ids, guards, urls, writes, guard_positions = {}, set(), [], [], [], []
    groups = []
    kinds = [a['WFWorkflowActionIdentifier'].removeprefix('is.workflow.actions.') for a in actions]
    params = [a.get('WFWorkflowActionParameters', {}) for a in actions]
    if lite:
        assert 'nothing' not in kinds and len(actions) <= 80
    assert kinds[0] == 'file' and 'WFFile' not in params[0] and kinds.count('file') == 1
    assert set(kinds) <= {'file', 'detect.text', 'text.match', 'conditional', 'exit', 'nothing',
                          'getclipboard', 'count', 'getitemtype', 'hash', 'gettext', 'downloadurl',
                          'detect.dictionary', 'getvalueforkey', 'setclipboard'}

    def reference(value, prefix=''):
        if value['WFSerializationType'] == 'WFTextTokenString':
            assert value['Value']['string'] == prefix + '\ufffc'
            refs = value['Value']['attachmentsByRange']
            ref, = refs.values()
            assert list(refs) == ['{%d, 1}' % len(prefix)]
        else:
            assert not prefix and value['WFSerializationType'] == 'WFTextTokenAttachment'
            ref = value['Value']
        name = ref['OutputName']
        assert ref['Type'] == 'ActionOutput' and name in names
        assert params[names[name]]['UUID'] == ref['OutputUUID']
        return name

    for i, (kind, p) in enumerate(zip(kinds, params)):
        if 'UUID' in p:
            assert p['UUID'] not in ids
            ids.add(p['UUID'])
        name = p.get('CustomOutputName')
        if name:
            assert name not in names
            names[name] = i
        if kind == 'conditional':
            if p['WFControlFlowMode'] == 0:
                left = reference(p['WFInput']['Variable'])
                right = reference(p['WFConditionalActionString']) if 'WFConditionalActionString' in p else p.get('WFNumberValue')
                positive = lite and left == 'initialHash' and p['WFCondition'] == 4
                if positive:
                    assert right == ('currentHash' if groups else 'preparedHash')
                    assert kinds[i+1] == ('setclipboard' if groups else 'downloadurl')
                else:
                    assert kinds[i+1] == 'exit'
                    if lite:
                        assert kinds[i+2] == 'conditional' and params[i+2]['WFControlFlowMode'] == 2
                groups.append((p['GroupingIdentifier'], right if positive else None))
                guards.append((left, p['WFCondition'], right))
                guard_positions.append(i)
            else:
                assert p['WFControlFlowMode'] == 2 and groups and groups.pop()[0] == p['GroupingIdentifier']
        if kind == 'downloadurl':
            assert [g[1] for g in groups] == (['preparedHash'] if lite and name == 'incoming' else [])
            assert p['WFHTTPMethod'] == 'POST'
            urls.append(p['WFURL'])
            fields = p['WFHTTPHeaders']['Value']['WFDictionaryFieldValueItems']
            headers = {entry['WFKey']['Value']['string']: entry['WFValue'] for entry in fields}
            assert len(fields) == 2 and headers['Content-Type']['Value'] == {'string': 'application/json'}
            assert reference(headers['Authorization'], 'Bearer ') == 'secret'
            if name == 'hello' and lite:
                assert p['WFHTTPBodyType'] == 'JSON' and 'WFRequestVariable' not in p
                assert p['WFJSONValues'] == {'Value': {'WFDictionaryFieldValueItems': []},
                                             'WFSerializationType': 'WFDictionaryFieldValue'}
            elif name == 'hello':
                assert p['WFHTTPBodyType'] == 'File' and reference(p['WFRequestVariable']) == 'emptyObject'
                assert params[names['emptyObject']]['WFTextActionText'] == '{}'
            else:
                assert name == 'incoming' and p['WFHTTPBodyType'] == 'JSON'
                items = p['WFJSONValues']['Value']['WFDictionaryFieldValueItems']
                assert len(items) == 2 and all(v['WFItemType'] == 0 for v in items)
                assert {v['WFKey']['Value']['string']: reference(v['WFValue']) for v in items} == {
                    'session': 'session', 'text': 'before'}
        if kind == 'setclipboard':
            assert [g[1] for g in groups] == (['preparedHash','currentHash'] if lite else [])
            assert p['WFLocalOnly'] is True and reference(p['WFInput']) == 'received'
            writes.append(i)
    assert not groups and writes == [len(actions)-(4 if lite else 2)] and kinds[-1] == 'exit'
    assert urls == [BASE+'ready', BASE+'swap']
    assert names['authfile'] == 0 and reference(params[names['secret']]['WFInput']) == 'authfile'
    assert [kinds[names[x]] for x in ('secret','received')] == ['detect.text']*2
    for name, source in [('ready','hello'), ('reply','incoming')]:
        assert kinds[names[name]] == 'detect.dictionary'
        assert reference(params[names[name]]['WFInput']) == source
    assert [p['CustomOutputName'] for k,p in zip(kinds,params) if k == 'getclipboard'] == ['original','prepared','latest']
    for stage, count, item, text, digest in [('original','n','kind','before','initialHash'),
                                              ('prepared','nPrepared','preparedKind','preparedText','preparedHash'),
                                              ('latest','nLatest','latestKind','current','currentHash')]:
        for name, action, key in [(count,'count','Input'), (item,'getitemtype','WFInput'), (text,'detect.text','WFInput')]:
            assert kinds[names[name]] == action and reference(params[names[name]][key]) == stage
        h = params[names[digest]]
        assert kinds[names[digest]] == 'hash' and h['WFHashType']=='SHA256' and reference(h['WFInput']) == text
    assert names['initialHash'] < names['hello'] < names['prepared'] < names['preparedHash'] < names['incoming']
    assert names['incoming'] < names['received'] < names['latest'] < names['currentHash'] < writes[0]
    for name, source, key in [('session','ready','session'),('error','reply','error'),('value','reply','text')]:
        p = params[names[name]]
        assert kinds[names[name]] == 'getvalueforkey' and p['WFGetDictionaryValueType'] == 'Value'
        assert p['WFDictionaryKey'] == key and reference(p['WFInput']) == source
    assert reference(params[names['received']]['WFInput']) == 'value'
    for name, source, pattern in [('checked','secret',r'\A[a-f0-9]{64}\z'), ('isText','kind',TYPES), ('valid','before',SHORT),
                                  ('supported','session',r'\A[a-f0-9]{32}\z'), ('allowed','received',SHORT)]:
        p = params[names[name]]
        assert kinds[names[name]] == 'text.match' and p['WFMatchTextCaseSensitive'] is True
        assert p['WFMatchTextPattern'] == pattern and reference(p['text']) == source
    expected = [
        ('checked',101,None), ('n',5,1), ('isText',101,None), ('before',4,'secret'),
        ('valid',101,None), ('initialHash',101,None), ('supported',101,None),
        ('nPrepared',5,1), ('preparedKind',5,'kind'), ('preparedHash',101,None), ('preparedHash',5,'initialHash'),
        ('error',100,None), ('allowed',101,None), ('nLatest',5,1), ('latestKind',5,'kind'),
        ('currentHash',101,None), ('currentHash',5,'initialHash')]
    if lite:
        expected[15:] = [('initialHash',4,'currentHash')]
        expected[9:11] = [('initialHash',4,'preparedHash')]
    assert guards == expected
    # Even correct guards are unsafe if moved after the operation they protect.
    assert guard_positions[0] < names['original'] and guard_positions[2] < names['before']
    assert guard_positions[5] < names['hello'] and guard_positions[6] < names['prepared']
    assert guard_positions[8] < names['preparedText'] and guard_positions[9 if lite else 10] < names['incoming']
    assert guard_positions[11 if lite else 12] < names['latest']
    assert guard_positions[13 if lite else 14] < names['current']
    assert guard_positions[-1] < writes[0] and kinds.count('exit') == len(guards) + (-1 if lite else 1)
