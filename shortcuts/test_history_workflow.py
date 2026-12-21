"""Offline structure checks for the iPhone history shortcut."""
import copy
import unittest
from pathlib import Path

try:
    from .history_workflow import check_history, load
    from .v11_workflow import board, simulate
except ImportError:
    from history_workflow import check_history, load
    from v11_workflow import board, simulate

ROOT = Path(__file__).resolve().parent
TEMPLATE = ROOT / "dist" / "剪桥历史1.0-unsigned.shortcut"


class HistoryWorkflow(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.workflow = load(TEMPLATE)

    def test_current_v3_history_contract(self):
        self.assertEqual(self.workflow["WFWorkflowName"], "剪桥历史 1.0")
        self.assertEqual(self.workflow["WFWorkflowImportQuestions"][0]["ActionIndex"], 0)

    def run_history(self, boards, *, selection=1, version=7, text="回取内容"):
        origin = "https://example.org"
        calls = []

        def send(url, body, headers):
            self.assertEqual(headers, {"Content-Type": "application/json",
                                       "Authorization": "Bearer " + "b" * 64})
            calls.append((url, body))
            if len(calls) == 1:
                self.assertEqual((url, body), (origin + "/pilot/v3/history", {}))
                return {"labels": ["一", "二"], "versions": {"一": 3, "二": 7}}
            self.assertEqual((url, body), (origin + "/pilot/v3/recall", {"version": 7}))
            return {"version": version, "text": text}

        writes = simulate(self.workflow["WFWorkflowActions"], boards, send,
                          origin + "\n" + "b" * 64, selection=selection)
        return len(calls), writes

    def test_recall_only_writes_matching_version_to_unchanged_clipboard(self):
        long = "历史🌉" * 24000
        self.assertTrue(self.run_history([[], []], text=long) == (2, [long]))
        for original in ([], board("原文")):
            self.assertEqual(self.run_history([original, original]), (2, ["回取内容"]))
        for latest in ([], board("新复制"), board("原文", "图像")):
            self.assertEqual(self.run_history([board("原文"), latest]), (2, []))
        self.assertEqual(self.run_history([[]], version=8), (2, []))
        self.assertEqual(self.run_history([], selection=None), (1, []))
        self.assertEqual(self.run_history([board("图片", "图像")]), (1, []))
        self.assertEqual(self.run_history([board("一") + board("二")]), (1, []))

    def test_shortcut_refuses_writes_when_clipboard_recheck_is_removed(self):
        actions = copy.deepcopy(self.workflow["WFWorkflowActions"])
        writes = [a for a in actions if a["WFWorkflowActionIdentifier"].endswith("setclipboard")]
        self.assertEqual(len(writes), 1)
        actions.remove(next(a for a in actions if a["WFWorkflowActionIdentifier"].endswith("getclipboard")
                            and a["WFWorkflowActionParameters"].get("CustomOutputName") == "latest"))
        with self.assertRaises(AssertionError):
            check_history(actions)


if __name__ == "__main__":
    unittest.main()
