from email import policy
from email.message import Message
from hashlib import sha256
from pathlib import Path
import plistlib
import subprocess
import unittest
from unittest.mock import patch

if __package__:
    from . import shortcuty
else:
    import shortcuty


class Signing(unittest.TestCase):
    def setUp(self):
        self.raw = plistlib.dumps({'WFWorkflowName': 'test', 'WFWorkflowTriggers': [],
                                   'WFWorkflowActions': [{'test': True}]}, fmt=plistlib.FMT_BINARY)
        self.signed = b'AEA1bvx2samplebvx$'
        self.headers = Message()
        self.headers['Content-Type'] = 'application/octet-stream'
        self.headers['X-Shortcut-Signed-Format'] = 'AEA1'
        self.headers['X-Shortcut-Signing-Mode'] = 'anyone'
        self.headers['X-Shortcut-Input-SHA256'] = sha256(self.raw).hexdigest()
        self.headers['X-Shortcut-Signed-SHA256'] = sha256(self.signed).hexdigest()

    def test_compare_actions_and_import_question(self):
        expected = plistlib.loads(self.raw)
        del expected['WFWorkflowName'], expected['WFWorkflowTriggers']
        with patch.object(subprocess, 'run') as decode:
            for changes in [{}, {'WFWorkflowActions': [{'test': 1}]}, {'WFWorkflowImportQuestions': [{}]}]:
                data = plistlib.dumps(expected | changes, fmt=plistlib.FMT_BINARY)
                decode.return_value.stdout = b'AA01Shortcut.wflow' + data
                if changes:
                    with self.assertRaises(ValueError):
                        shortcuty.verify(self.raw, self.headers, self.signed)
                else:
                    shortcuty.verify(self.raw, self.headers, self.signed)

    def test_missing_or_incorrect_metadata_stops_before_decode(self):
        with patch.object(subprocess, 'run') as decode:
            for name in self.headers.keys():
                value = self.headers[name]
                self.headers.replace_header(name, 'bad')
                with self.assertRaises(ValueError):
                    shortcuty.verify(self.raw, self.headers, self.signed)
                self.headers.replace_header(name, value)
            decode.assert_not_called()

    def test_no_redirects_or_error_responses(self):
        with patch.object(subprocess, 'run') as run:
            run.return_value.returncode = 0
            for code in (302, 403, 422, 429, 502, 503, 504):
                run.return_value.stdout = f'HTTP/2 {code}\r\nContent-Type: text/plain\r\n\r\n'.encode()
                with self.assertRaisesRegex(ValueError, f'HTTP {code}'):
                    shortcuty.upload(self.raw)
            self.assertEqual(run.call_count, 7)

    def test_transfer_failure_has_no_response_details(self):
        with patch.object(subprocess, 'run') as run:
            run.return_value = subprocess.CompletedProcess([], 28, b'PRIVATE', b'PRIVATE')
            with self.assertRaisesRegex(ValueError, 'curl 退出码 28') as caught:
                shortcuty.upload(self.raw)
            self.assertNotIn('PRIVATE', str(caught.exception))
            self.assertEqual(run.call_args.kwargs['stderr'], subprocess.DEVNULL)

    def failed_upload(self, response, body):
        def fake(args, **kwargs):
            Path(args[args.index('--output') + 1]).write_bytes(body)
            return subprocess.CompletedProcess(args, 0, response)

        with patch.object(subprocess, 'run', fake), self.assertRaises(ValueError) as caught:
            shortcuty.upload(self.raw)
        return str(caught.exception)

    def test_reports_only_known_error_code_and_retry_seconds_from_final_response(self):
        message = self.failed_upload(
            b'HTTP/1.1 100 Continue\r\nRetry-After: 99\r\n\r\nHTTP/2 503\r\n'
            b'Content-Type: application/json; charset=utf-8\r\nRetry-After: 60\r\n\r\n',
            b'{"error":{"code":"signing_queue_full","message":"PRIVATE"}}')
        self.assertIn('HTTP 503', message)
        self.assertIn('signing_queue_full', message)
        self.assertIn('60 秒', message)
        self.assertNotIn('99', message)
        self.assertNotIn('PRIVATE', message)

    def test_does_not_echo_untrusted_errors(self):
        for mime, body in [(b'text/html', b'<html>PRIVATE</html>'),
                           (b'application/json', b'{"error":{"code":"PRIVATE"}}'),
                           (b'application/json', b'{"error":{"code":[]}}'),
                           (b'application/json', b'PRIVATE')]:
            message = self.failed_upload(
                b'HTTP/2 429 PRIVATE\r\nContent-Type: ' + mime +
                b'\r\nRetry-After: PRIVATE\r\nSet-Cookie: PRIVATE\r\n\r\n', body)
            self.assertIn('HTTP 429', message)
            self.assertNotIn('PRIVATE', message)

    def test_non_ascii_retry_header_keeps_status(self):
        message = self.failed_upload(b'HTTP/2 503\r\nRetry-After: \xff\r\n\r\n', b'')
        self.assertIn('HTTP 503', message)
        self.assertNotIn('秒', message)

    def test_malformed_status_is_not_echoed(self):
        message = self.failed_upload(b'HTTP/2 PRIVATE\r\n\r\n', b'')
        self.assertNotIn('PRIVATE', message)
        self.assertIn('状态', message)

    def test_upload_exact_bytes_and_use_final_headers(self):
        def fake(args, **kwargs):
            self.assertEqual(kwargs['input'], self.raw)
            self.assertEqual(args[-1], 'https://sign.shortcuty.app/api/v1/sign')
            self.assertNotIn('--location', args)
            self.assertNotIn('-L', args)
            Path(args[args.index('--output') + 1]).write_bytes(self.signed)
            # HTTP keeps each digest on one line, unlike the default email policy.
            return subprocess.CompletedProcess(args, 0, b'HTTP/1.1 100 Continue\r\n\r\nHTTP/2 200\r\n' +
                                               self.headers.as_bytes(policy=policy.HTTP))

        with patch.object(subprocess, 'run', fake):
            headers, result = shortcuty.upload(self.raw)
        self.assertEqual(result, self.signed)
        self.assertEqual(headers.items(), self.headers.items())


if __name__ == '__main__':
    unittest.main()
