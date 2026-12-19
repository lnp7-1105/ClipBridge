"""Offline, synthetic evaluation of the compiled text workflow. No iOS runtime or device APIs."""
import base64
import copy
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import secrets
import sys
import unittest

from text_workflow import BASE, SHORT, check_text

ROOT = Path(__file__).resolve().parent.parent
LITE = os.environ.get('CLIPBRIDGE_LITE') == '1'
TEMPLATE = ROOT / '.pilot-ops' / 'shortcuts' / ('lite.plist' if LITE else 'text.plist')


def compiled():
    workflow = plistlib.loads(TEMPLATE.read_bytes())
    actions = workflow['WFWorkflowActions']
    check_text(actions, lite=LITE)
    return actions


def simulate(actions, boards, send, identity=None):
    """Follow explicit references and skip false branches, including nested Ifs."""
    reads = iter(boards)
    outputs = {}
    writes = []

    def read(token):
        value = token['Value']
        if 'attachmentsByRange' in value:
            value, = value['attachmentsByRange'].values()
        return outputs[value['OutputUUID']]

    skip = None
    for action in actions:
        k = action['WFWorkflowActionIdentifier'].removeprefix('is.workflow.actions.')
        p = action.get('WFWorkflowActionParameters', {})
        if skip is not None:
            if p.get('GroupingIdentifier') == skip and p.get('WFControlFlowMode') == 2:
                skip = None
            continue
        if k == 'conditional':
            if p['WFControlFlowMode'] == 0:
                lhs = read(p['WFInput']['Variable'])
                rhs = read(p['WFConditionalActionString']) if 'WFConditionalActionString' in p else p.get('WFNumberValue')
                if not {101: not lhs, 100: bool(lhs), 4: lhs == rhs, 5: lhs != rhs}[p['WFCondition']]:
                    skip = p['GroupingIdentifier']
            continue
        if k == 'exit':
            return writes
        if k == 'nothing':
            continue
        if k == 'file':
            result = identity if identity is not None else secrets.token_hex(32)
        elif k == 'getclipboard':
            result = next(reads)
        elif k == 'count':
            result = len(read(p['Input']))
        elif k == 'getitemtype':
            result = read(p['WFInput'])[0][0]
        elif k == 'detect.text':
            item = read(p['WFInput'])
            result = item[0][1] if isinstance(item, list) else item
        elif k == 'text.match':
            pattern = p['WFMatchTextPattern'].replace(r'\z', r'\Z')
            result = re.fullmatch(pattern, read(p['text']) or '')
        elif k == 'hash':
            result = hashlib.new(p['WFHashType'].lower(), read(p['WFInput']).encode()).hexdigest()
        elif k == 'gettext':
            result = p['WFTextActionText']
        elif k == 'downloadurl':
            if p['WFHTTPBodyType'] == 'File':
                body = json.loads(read(p['WFRequestVariable']))
            else:
                fields = p['WFJSONValues']['Value']['WFDictionaryFieldValueItems']
                body = {field['WFKey']['Value']['string']: read(field['WFValue']) for field in fields}
            result = send(p['WFURL'].removeprefix(BASE), body)
        elif k == 'detect.dictionary':
            result = read(p['WFInput'])
        elif k == 'getvalueforkey':
            result = read(p['WFInput']).get(p['WFDictionaryKey'], '')
        elif k == 'setclipboard':
            writes.append(read(p['WFInput']))
            continue
        else:
            raise AssertionError(k)
        outputs[p['UUID']] = result
    return writes


def board(text, kind='文本'):
    return [(kind, text)]


class TextWorkflow(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.actions = compiled()

    def setUp(self):
        self.scope = secrets.token_hex(16)
        self.probe = {'session': self.scope}
        self.answer = {'text': '电脑 👩🏽‍💻', 'published': True}
        self.requests = []

    def send(self, route, body):
        self.requests.append((route, body))
        return self.probe if route == 'ready' else self.answer

    def test_exact_text_and_one_write(self):
        for text in ['0', '  \n', '中文 "a"\\\r\n🙂 e\u0301', '🌉'*1000, 'https://example.invalid/?q=%22']:
            self.requests.clear()
            kind = 'URL' if text.startswith('https:') else '文本'
            self.assertEqual(simulate(self.actions, [board(text, kind)]*3, self.send), [self.answer['text']])
            self.assertTrue(self.requests == [('ready', {}), ('swap', {'session': self.scope, 'text': text})])

    def test_no_request_for_invalid_input(self):
        identity = secrets.token_hex(32)
        for item in [[], board(''), board('a\0b'), board('🌉'*1001), board('a')*2, board(identity),
                     board('image', '图像'), board('file', '文件'), board('not text', 'Unknown')]:
            self.assertEqual(simulate(self.actions, [item], self.send, identity), [])
        self.assertEqual(simulate(self.actions, [], self.send, 'invalid'), [])
        self.assertFalse(self.requests)

    def test_no_upload_to_other_modes(self):
        for self.probe in [{}, {'error': 'rejected'}, {'session': 'old'}]:
            self.requests.clear()
            self.assertEqual(simulate(self.actions, [board('a')], self.send), [])
            self.assertEqual(self.requests, [('ready', {})])

    def test_change_before_upload_or_write(self):
        first = board('é')
        for changed in [board('e\u0301'), board('é', '文件'), [], first*2, board('other')]:
            self.requests.clear()
            self.assertEqual(simulate(self.actions, [first, changed], self.send), [])
            self.assertEqual(self.requests, [('ready', {})])
            self.requests.clear()
            self.assertEqual(simulate(self.actions, [first, first, changed], self.send), [])
            self.assertEqual(len(self.requests), 2)

    def test_no_write_on_empty_invalid_or_error_reply(self):
        for self.answer in [{}, {'text': ''}, {'text': 'a\0b'}, {'text': 'a'*1001},
                            {'text': 'ignore', 'error': 'rejected'}]:
            self.assertEqual(simulate(self.actions, [board('sample')]*2, self.send), [])

    def test_mutated_template_fails_closed(self):
        for label in ('guard', 'field', 'remote', 'write'):
            actions = copy.deepcopy(self.actions)
            params = [a.get('WFWorkflowActionParameters', {}) for a in actions]
            names = {p.get('CustomOutputName'): p for p in params}
            if label == 'guard':
                next(p for p in params if p.get('WFCondition') == 5)['WFCondition'] = 4
            if label == 'field':
                names['incoming']['WFJSONValues']['Value']['WFDictionaryFieldValueItems'][0]['WFValue'] = names['secret']['WFInput']
            if label == 'remote':
                names['hello']['WFURL'] = 'https://example.invalid/'
            if label == 'write':
                params[-4 if LITE else -2]['WFLocalOnly'] = False
            with self.assertRaises(AssertionError):
                check_text(actions, lite=LITE)

    def test_compact_gates_and_empty_preflight(self):
        if not LITE:
            return
        self.assertEqual(len(self.actions), 75)
        for field in ('preparedHash', 'currentHash', 'hello'):
            actions = copy.deepcopy(self.actions)
            for action in actions:
                p = action.get('WFWorkflowActionParameters', {})
                if field == 'hello' and p.get('CustomOutputName') == field:
                    p['WFJSONValues']['Value']['WFDictionaryFieldValueItems'].append({})
                elif p.get('WFCondition') == 4 and field in str(p['WFConditionalActionString']):
                    p['WFCondition'] = 5
            with self.assertRaises(AssertionError):
                check_text(actions, lite=True)

    @unittest.skipUnless(sys.platform == 'win32', 'uses system ICU on Windows')
    def test_icu_scalar_boundaries(self):
        import ctypes as c
        icu = c.WinDLL('icu.dll')
        status = c.c_int32(0)
        icu.uregex_open.restype = c.c_void_p
        icu.uregex_matches.restype = c.c_int8  # ICU UBool
        icu.uregex_setText.restype = icu.uregex_close.restype = None
        regex = c.c_void_p(icu.uregex_open(SHORT, -1, 0, None, c.byref(status)))
        self.assertTrue(regex and status.value <= 0)
        try:
            for text, expected in [('🌉'*1000, True), ('🌉'*1001, False), ('a\0b', False), ('\t\r\n', True)]:
                buf = c.create_unicode_buffer(text)
                icu.uregex_setText(regex, buf, len(text.encode('utf-16le'))//2, c.byref(status))
                self.assertEqual(icu.uregex_matches(regex, 0, c.byref(status)), int(expected))
                self.assertLessEqual(status.value, 0)
        finally:
            icu.uregex_close(regex)


def contract():
    # Only synthetic bodies on private child pipes. The Node test owns loopback TLS.
    def receive():
        return base64.b64decode(input()).decode()

    def send(route, body):
        print(route, base64.b64encode(json.dumps(body).encode()).decode(), flush=True)
        return json.loads(receive())

    before, expected = receive(), receive()
    if simulate(compiled(), [board(before)]*3, send) != [expected]:
        raise AssertionError('unexpected simulated clipboard result')
    print('ok')


if __name__ == '__main__':
    if sys.argv[1:] == ['--contract']:
        contract()
    else:
        unittest.main()
