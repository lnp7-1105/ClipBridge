"""Synthetic action simulation for the compiled v1.0 transfer Shortcut."""
import copy
import unittest
from pathlib import Path

try:
    from .v11_workflow import board, check_v11, load, simulate
except ImportError:
    from v11_workflow import board, check_v11, load, simulate

ROOT = Path(__file__).resolve().parent.parent
TEMPLATE = ROOT / "shortcuts" / "dist" / "剪桥临传1.0-unsigned.shortcut"
ORIGIN = "https://bridge.example:9443"
ACCESS = ORIGIN + "\n" + "a" * 64


class V11Workflow(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.actions = load(TEMPLATE)

    def run_flow(self, boards, responses):
        calls = []

        def send(url, body, headers):
            self.assertEqual(headers, {"Content-Type": "application/json",
                                       "Authorization": "Bearer " + "a" * 64})
            self.assertTrue(url.startswith(ORIGIN + "/pilot/v2/"))
            self.assertNotIn("a" * 64, repr(body))
            calls.append((url.removeprefix(ORIGIN + "/pilot/v2/"), body))
            return responses[len(calls) - 1]

        writes = simulate(self.actions, boards, send, ACCESS)
        return calls, writes

    def test_text_swap_rechecks_upload_and_write_then_ack(self):
        text = "中文\n🙂"
        calls, writes = self.run_flow(
            [board(text), board(text), board(text)],
            [{"session": "b" * 32}, {"text": "电脑文本"}, {"accepted": True}],
        )
        self.assertEqual(calls, [
            ("ready", {}),
            ("swap", {"session": "b" * 32, "text": text}),
            ("ack", {"session": "b" * 32}),
        ])
        self.assertEqual(writes, ["电脑文本"])

    def test_empty_clipboard_uses_pull_without_uploading_contents(self):
        calls, writes = self.run_flow(
            [[], []],
            [{"session": "c" * 32}, {"text": "手机文本"}, {"accepted": True}],
        )
        self.assertEqual(calls, [
            ("ready", {}),
            ("pull", {"session": "c" * 32}),
            ("ack", {"session": "c" * 32}),
        ])
        self.assertEqual(writes, ["手机文本"])

    def test_non_text_clipboard_uses_pull(self):
        image = board("opaque", "图像")
        calls, writes = self.run_flow(
            [image, image],
            [{"session": "d" * 32}, {"text": "手机文本"}, {"accepted": True}],
        )
        self.assertEqual([route for route, _ in calls], ["ready", "pull", "ack"])
        self.assertEqual(writes, ["手机文本"])

    def test_changed_clipboard_before_send_or_write_fails_closed(self):
        calls, writes = self.run_flow(
            [board("old"), board("new")],
            [{"session": "e" * 32}],
        )
        self.assertEqual([route for route, _ in calls], ["ready"])
        self.assertEqual(writes, [])

        calls, writes = self.run_flow(
            [[], board("new")],
            [{"session": "f" * 32}, {"text": "remote"}],
        )
        self.assertEqual([route for route, _ in calls], ["ready", "pull"])
        self.assertEqual(writes, [])

    def test_invalid_ready_and_reply_do_not_write(self):
        for boards, responses in [
            ([board("x")], [{"error": "rejected"}]),
            ([board("x"), board("x"), board("x")], [{"session": "a" * 32}, {}]),
            ([[], []], [{"session": "a" * 32}, {"text": ""}]),
        ]:
            calls, writes = self.run_flow(boards, responses)
            self.assertEqual(writes, [])
            self.assertIn(calls[0][0], {"ready"})

    def test_body_never_contains_credential(self):
        for item in ("a" * 64, ACCESS, "copy " + ACCESS, "prefix " + "a" * 64 + " suffix"):
            calls, writes = self.run_flow([board(item)], [{"session": "b" * 32}])
            self.assertEqual(calls, [("ready", {})])
            self.assertFalse(writes)
        for action in self.actions:
            if action["WFWorkflowActionIdentifier"].endswith("downloadurl"):
                body = str(action["WFWorkflowActionParameters"].get("WFJSONValues", {}))
                self.assertNotIn("secret", body)

    def test_manual_upload_ignores_content_patterns(self):
        for item in ("123456", "验证码", "password", "b" * 64, "云 " * 12, "文🌉" * 24000):
            with self.subTest(length=len(item)):
                calls, writes = self.run_flow([board(item)] * 2,
                                              [{"session": "b" * 32}, {"text": ""}])
                self.assertEqual([route for route, _ in calls], ["ready", "swap"])
                self.assertEqual(calls[1][1]["text"], item)
                self.assertFalse(writes)

    def test_invalid_text_still_only_pulls(self):
        for item in ("", "a\x00b"):
            calls, writes = self.run_flow([board(item)], [{"session": "b" * 32}, {"text": ""}])
            self.assertEqual([route for route, _ in calls], ["ready", "pull"])
            self.assertFalse(writes)

    def test_long_text_received_by_swap_or_pull(self):
        text = "电脑🌉" * 24000
        for original in ([], board("手机")):
            calls, writes = self.run_flow([original] * 3, [
                {"session": "b" * 32}, {"text": text}, {"accepted": True}])
            self.assertEqual(calls[-1][0], "ack")
            self.assertTrue(writes == [text])

    def test_contract_rejects_ack_before_local_write(self):
        actions = copy.deepcopy(self.actions)
        writes = [i for i, a in enumerate(actions)
                  if a["WFWorkflowActionIdentifier"].endswith("setclipboard")]
        actions[writes[0] + 1], actions[writes[0]] = actions[writes[0]], actions[writes[0] + 1]
        with self.assertRaises(AssertionError):
            check_v11(actions)


if __name__ == "__main__":
    unittest.main()
